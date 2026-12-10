//! NSApplication（Accessory 策略）、菜单栏项、详情面板、菜单、系统事件。
//!
//! 桌面窗口见 desktop.rs；菜单里的“编辑桌面窗口位置”切换编辑状态，关闭时保存位置（NSUserDefaults）。
//! 详情面板用无边框、不激活应用的 NSPanel，按菜单栏项位置（取不到时按点击位置）定位。
//! 没用 NSPopover：实测在 macOS 27.2.1 上每次弹出时进程内存峰值从 16 MB 涨到 100 MB 左右，
//! 回落后仍常驻约 30 MB，超出资源预算（见 decisions.md D-011）。

use std::cell::{Cell, OnceCell, RefCell};
use std::ptr::NonNull;

use block2::RcBlock;

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate,
    NSApplicationDidChangeScreenParametersNotification, NSBackingStoreType, NSControlStateValueOff,
    NSControlStateValueOn, NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSMenu,
    NSMenuItem, NSPanel, NSPopUpMenuWindowLevel, NSScreen, NSStatusBar, NSStatusItem, NSWindow,
    NSWindowCollectionBehavior, NSWindowDidChangeOcclusionStateNotification,
    NSWindowOcclusionState, NSWindowStyleMask, NSWorkspace, NSWorkspaceDidWakeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSDistributedNotificationCenter, NSNotification, NSNotificationCenter,
    NSNotificationName, NSObject, NSObjectProtocol, NSPoint, NSProcessInfo,
    NSProcessInfoThermalStateDidChangeNotification, NSRect, NSSize, NSString, ns_string,
};

use super::desktop::{self, DesktopView};
use super::panel::PanelView;
use super::theme::menubar::{self, MenuStyle};
use super::theme::widget::Layout;
use super::theme::{self, Style};
use crate::engine::{UiUpdate, pause};
use crate::geometry::{self, Rect};
use crate::i18n::{Key, Lang, LangPref, t, tf};
use crate::modules::{Mods, Module};
use crate::runtime::Runtime;
use crate::sampler::temperature::ThermalLevel;
use crate::view::MenuVals;
use objc2_app_kit::NSVisualEffectView;

use crate::config::{self, Settings};
use crate::view::Alert;

const SCREEN_LOCKED: &str = "com.apple.screenIsLocked";
const SCREEN_UNLOCKED: &str = "com.apple.screenIsUnlocked";

/// 设置菜单里需要改勾选状态的项。
struct MenuRefs {
    styles: Vec<(u8, Retained<NSMenuItem>)>,
    langs: Vec<(u8, Retained<NSMenuItem>)>,
    looks: Vec<(u8, Retained<NSMenuItem>)>,
    menu_mods: Vec<(u8, Retained<NSMenuItem>)>,
    menu_star: Retained<NSMenuItem>,
    summary: Retained<NSMenuItem>,
    menu_styles: Vec<(u8, Retained<NSMenuItem>)>,
    layouts: Vec<(u8, Retained<NSMenuItem>)>,
    desk_mods: Vec<(u8, Retained<NSMenuItem>)>,
    /// “菜单栏显示”子菜单底部的提示：项目多到刘海屏上可能放不下时才显示。
    crowded: Retained<NSMenuItem>,
    panel_slider: Retained<super::slider::MenuSlider>,
    desk_slider: Retained<super::slider::MenuSlider>,
    desktop: Retained<NSMenuItem>,
    edit: Retained<NSMenuItem>,
    refresh: Vec<(u8, Retained<NSMenuItem>)>,
    temp_warn: Vec<(u8, Retained<NSMenuItem>)>,
    login: Retained<NSMenuItem>,
    /// “已开机 …”那一行（不可点），每次弹出菜单前更新。
    uptime: Retained<NSMenuItem>,
    awake_head: Retained<NSMenuItem>,
    low_power: Retained<NSMenuItem>,
    awake: Vec<(u8, Retained<NSMenuItem>)>,
}

/// “系统工具”子菜单里的应用（按标签）：系统自带，但平时藏在“其他”文件夹里不好找。
/// 切换低电量模式用的快捷指令的名字（用户自己建，里面只有“设定低电量模式 → 切换”一个动作）。
/// 低电量模式是持久的系统设置，改它的公开办法要 root；系统的快捷指令不用（D-062）。
const LOW_POWER_SHORTCUT: &str = "MacMonitor Low Power";
const SHORTCUTS_CLI: &str = "/usr/bin/shortcuts";

/// 运行那个快捷指令（在后台线程调用，会等它跑完）。`Ok(false)` = 还没有这个快捷指令。
fn run_low_power_shortcut() -> Result<bool, String> {
    use std::process::{Command, Stdio};
    let list = Command::new(SHORTCUTS_CLI)
        .arg("list")
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    let found = String::from_utf8_lossy(&list.stdout)
        .lines()
        .any(|l| l.trim() == LOW_POWER_SHORTCUT);
    if !found {
        return Ok(false);
    }
    let run = Command::new(SHORTCUTS_CLI)
        .args(["run", LOW_POWER_SHORTCUT])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| e.to_string())?;
    if run.status.success() {
        Ok(true)
    } else {
        Err(String::from_utf8_lossy(&run.stderr).trim().to_string())
    }
}

const TOOLS: [(Key, &str); 4] = [
    (Key::ToolActivity, "com.apple.ActivityMonitor"),
    (Key::ToolDisk, "com.apple.DiskUtility"),
    (Key::ToolInfo, "com.apple.SystemProfiler"),
    // 不是应用：系统设置的“电池”页（充电上限、低电量模式都在那里改，本应用只读）。
    (
        Key::ToolBattery,
        "x-apple.systempreferences:com.apple.Battery-Settings.extension",
    ),
];

pub struct Ivars {
    runtime: Runtime,
    item: OnceCell<Retained<NSStatusItem>>,
    window: OnceCell<Retained<NSPanel>>,
    /// 面板打开期间的全局鼠标监视器（点面板外面就关闭）。
    monitor: RefCell<Option<Retained<AnyObject>>>,
    /// 面板打开期间的本地按键监视器（Esc 关闭）。
    key_monitor: RefCell<Option<Retained<AnyObject>>>,
    /// 打开面板时在前台的应用：用 Esc 或再点一次菜单栏项关闭时把焦点还给它。
    prev_app: RefCell<Option<Retained<objc2_app_kit::NSRunningApplication>>>,
    /// 上一次设给菜单栏项的无障碍标签（没变就不再设）。
    spoken: RefCell<String>,
    /// 面板打开时菜单栏项在屏幕上的位置；点它本身不算“点外面”。
    anchor: Cell<NSRect>,
    panel: OnceCell<Retained<PanelView>>,
    menu: RefCell<Option<Retained<NSMenu>>>,
    title: RefCell<(MenuVals, Alert)>,
    settings: Cell<Settings>,
    items: RefCell<Option<MenuRefs>>,
    desktop_window: OnceCell<Retained<NSWindow>>,
    desktop_view: OnceCell<Retained<DesktopView>>,
    desktop_effect: OnceCell<Retained<NSVisualEffectView>>,
    panel_effect: OnceCell<Retained<NSVisualEffectView>>,
    desktop_visible: Cell<bool>,
    editing: Cell<bool>,
    /// 拖滑块时只在停下 0.4 秒后写一次设置（去抖）。
    save_gen: Cell<u64>,
    /// 热状态通知的观察者令牌，保活到进程结束。
    thermal_observer: OnceCell<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    /// “保持亮屏”持有的电源断言；None = 没开。不存盘，每次启动都是关的（D-058）。
    awake: RefCell<Option<crate::ffi::power::DisplayAwake>>,
    /// 当前选的“保持亮屏”选项（view::AWAKE_CHOICES 的标签）。
    awake_choice: Cell<u8>,
    /// 每次改选项加一：到时自动关闭的定时回调只在代数没变时生效。
    awake_gen: Cell<u64>,
    /// 切换低电量模式的快捷指令正在跑（防连点）。
    low_power_busy: Cell<bool>,
    /// “清洁屏幕”盖在每块屏上的黑窗口；空 = 没在清洁。
    clean: RefCell<Vec<Retained<NSWindow>>>,
    clean_monitor: RefCell<Option<Retained<AnyObject>>>,
}

define_class!(
    // SAFETY: NSObject 没有子类化要求；AppDelegate 不实现 Drop。
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MMAppDelegate"]
    #[ivars = Ivars]
    pub struct AppDelegate;

    unsafe impl NSObjectProtocol for AppDelegate {}

    unsafe impl NSApplicationDelegate for AppDelegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn did_finish_launching(&self, _n: &NSNotification) {
            self.setup();
        }

        /// 正在编辑桌面窗口位置时退出：先退出编辑，把位置存下来。
        #[unsafe(method(applicationWillTerminate:))]
        fn will_terminate(&self, _n: &NSNotification) {
            if self.ivars().editing.get() {
                self.set_editing(false);
            }
        }
    }

    impl AppDelegate {
        #[unsafe(method(statusItemClicked:))]
        fn status_item_clicked(&self, _sender: Option<&AnyObject>) {
            let mtm = self.mtm();
            let ev = NSApplication::sharedApplication(mtm).currentEvent();
            let secondary = ev.as_ref().is_some_and(|e| {
                e.r#type() == NSEventType::RightMouseUp
                    || e.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            crate::log::trace(&format!(
                "status item clicked: event={:?} secondary={secondary}",
                ev.as_ref().map(|e| e.r#type())
            ));
            if secondary { self.show_menu_from_item() } else { self.toggle_panel() }
        }

        #[unsafe(method(systemEvent:))]
        fn system_event(&self, n: &NSNotification) {
            self.on_system_event(&n.name().to_string());
        }

        /// 别的应用到了前台（Cmd-Tab、点 Dock、Spotlight 打开应用……）：面板不该继续浮在它上面。
        /// 测量模式下不关（要让面板一直开着）。
        #[unsafe(method(appActivated:))]
        fn app_activated(&self, n: &NSNotification) {
            if MEASURE.with(|m| m.get()) || !self.panel_shown() {
                return;
            }
            // 被激活的是谁要从通知里取：本应用刚切到前台的那一刻，frontmostApplication 还是上一个应用。
            // SAFETY: 读取 AppKit 导出的 userInfo 键常量。
            let key = unsafe { objc2_app_kit::NSWorkspaceApplicationKey };
            let activated = n
                .userInfo()
                .and_then(|u| u.objectForKey(key))
                .and_then(|o| o.downcast::<objc2_app_kit::NSRunningApplication>().ok());
            if activated.is_some_and(|a| !is_me(&a)) {
                crate::log::trace("panel close: another app activated");
                self.close_panel();
            }
        }

        #[unsafe(method(toggleEditPosition:))]
        fn toggle_edit_position(&self, _sender: Option<&AnyObject>) {
            self.set_editing(!self.ivars().editing.get());
        }

        #[unsafe(method(toggleMenuModule:))]
        fn toggle_menu_module(&self, sender: Option<&AnyObject>) {
            let Some(m) = sender
                .and_then(|s| s.downcast_ref::<NSMenuItem>())
                .and_then(|i| Module::from_index(usize::try_from(i.tag()).unwrap_or(99)))
            else {
                return;
            };
            let mut s = self.ivars().settings.get();
            s.menu = s.menu.toggled(m);
            self.change_settings(s);
        }

        #[unsafe(method(toggleWidgetModule:))]
        fn toggle_widget_module(&self, sender: Option<&AnyObject>) {
            let Some(m) = sender
                .and_then(|s| s.downcast_ref::<NSMenuItem>())
                .and_then(|i| Module::from_index(usize::try_from(i.tag()).unwrap_or(99)))
            else {
                return;
            };
            let mut s = self.ivars().settings.get();
            let next = s.desk_mods.toggled(m);
            // 桌面窗口至少留一个模块（菜单里最后一个也不可点）。
            if next.is_empty() {
                return;
            }
            s.desk_mods = next;
            self.change_settings(s);
        }

        #[unsafe(method(toggleMenuStar:))]
        fn toggle_menu_star(&self, _sender: Option<&AnyObject>) {
            let mut s = self.ivars().settings.get();
            s.menu_star = !s.menu_star;
            self.change_settings(s);
        }

        #[unsafe(method(toggleSummary:))]
        fn toggle_summary(&self, _sender: Option<&AnyObject>) {
            let mut s = self.ivars().settings.get();
            s.summary = !s.summary;
            self.change_settings(s);
        }

        #[unsafe(method(setMenuStyle:))]
        fn set_menu_style(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let mut s = self.ivars().settings.get();
            s.menu_style = u8::try_from(item.tag()).unwrap_or(0);
            self.change_settings(s);
        }

        #[unsafe(method(setWidgetLayout:))]
        fn set_widget_layout(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let mut s = self.ivars().settings.get();
            s.desk_layout = u8::try_from(item.tag()).unwrap_or(0);
            self.change_settings(s);
        }

        #[unsafe(method(toggleDesktop:))]
        fn toggle_desktop(&self, _sender: Option<&AnyObject>) {
            let mut s = self.ivars().settings.get();
            s.desktop = !s.desktop;
            self.change_settings(s);
        }

        #[unsafe(method(setRefresh:))]
        fn set_refresh(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let mut s = self.ivars().settings.get();
            s.refresh = u8::try_from(item.tag()).unwrap_or(0);
            self.change_settings(s);
        }

        #[unsafe(method(setTempWarn:))]
        fn set_temp_warn(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let mut s = self.ivars().settings.get();
            s.temp_warn = u8::try_from(item.tag()).unwrap_or(0);
            self.change_settings(s);
        }

        #[unsafe(method(setStyle:))]
        fn set_style_action(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let mut s = self.ivars().settings.get();
            s.style = u8::try_from(item.tag()).unwrap_or(0);
            self.change_settings(s);
        }

        #[unsafe(method(setLanguage:))]
        fn set_language_action(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let mut s = self.ivars().settings.get();
            s.lang = u8::try_from(item.tag()).unwrap_or(0);
            self.change_settings(s);
        }

        #[unsafe(method(setAppearance:))]
        fn set_appearance_action(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            let mut s = self.ivars().settings.get();
            s.appearance = u8::try_from(item.tag()).unwrap_or(0);
            self.change_settings(s);
        }

        #[unsafe(method(toggleLogin:))]
        fn toggle_login(&self, _sender: Option<&AnyObject>) {
            let r = if crate::login::current().is_some() {
                crate::login::disable().map(|_| None)
            } else {
                crate::login::enable().map(Some)
            };
            if let Err(e) = r {
                crate::log::error("login", &e);
            }
            self.refresh_menu_state();
        }

        #[unsafe(method(setKeepAwake:))]
        fn set_keep_awake(&self, sender: Option<&AnyObject>) {
            let Some(item) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) else { return };
            self.set_awake(u8::try_from(item.tag()).unwrap_or(0));
        }

        #[unsafe(method(cleanScreen:))]
        fn clean_screen(&self, _sender: Option<&AnyObject>) {
            self.start_clean();
        }

        #[unsafe(method(toggleLowPower:))]
        fn toggle_low_power_action(&self, _sender: Option<&AnyObject>) {
            self.toggle_low_power();
        }

        #[unsafe(method(openTool:))]
        fn open_tool(&self, sender: Option<&AnyObject>) {
            if let Some(i) = sender.and_then(|s| s.downcast_ref::<NSMenuItem>()) {
                open_tool_at(usize::try_from(i.tag()).unwrap_or(99));
            }
        }

        #[unsafe(method(desktopOcclusionChanged:))]
        fn desktop_occlusion_changed(&self, _n: &NSNotification) {
            self.update_desktop_visibility();
        }

        #[unsafe(method(screensChanged:))]
        fn screens_changed(&self, _n: &NSNotification) {
            // 从保存的位置重新摆：外接屏拔掉时被拉回内屏的窗口，接回去后能回到原处（D-048）。
            // 正在编辑位置时不动它。
            self.end_clean();
            let saved = if self.ivars().editing.get() { None } else { config::desktop_origin() };
            self.place_desktop(saved);
        }
    }
);

// 主线程上的单例，供 `apply` 找到界面对象。
thread_local! {
    static APP: OnceCell<Retained<AppDelegate>> = const { OnceCell::new() };
    /// 资源测量用：把桌面窗口当作一直可见（采集和重绘都照常进行），得到最坏情况。
    static FORCE_DESKTOP_VISIBLE: Cell<bool> = const { Cell::new(false) };
    /// --bench-material：(面板为真/桌面窗口为假, 秒数)。
    static BENCH: Cell<Option<(bool, u64)>> = const { Cell::new(None) };
    static MEASURE: Cell<bool> = const { Cell::new(false) };
}

fn menu_item(
    mtm: MainThreadMarker,
    title: &str,
    action: Option<Sel>,
    target: Option<&AnyObject>,
) -> Retained<NSMenuItem> {
    // SAFETY: 动作方法都在 AppDelegate 里定义；目标由 APP 单例保活到进程结束。
    unsafe {
        let it = NSMenuItem::initWithTitle_action_keyEquivalent(
            NSMenuItem::alloc(mtm),
            &NSString::from_str(title),
            action,
            ns_string!(""),
        );
        it.setTarget(target);
        it
    }
}

/// 打开 `TOOLS` 里第 `i` 个应用：按 bundle id 找，不写死路径。
fn open_tool_at(i: usize) {
    let Some((_, id)) = TOOLS.get(i) else { return };
    let ws = NSWorkspace::sharedWorkspace();
    // 带冒号的是网址（系统设置的某一页），其余是应用的 bundle id。
    let url = if id.contains(':') {
        objc2_foundation::NSURL::URLWithString(&NSString::from_str(id))
    } else {
        ws.URLForApplicationWithBundleIdentifier(&NSString::from_str(id))
    };
    let opened = url.is_some_and(|url| ws.openURL(&url));
    if !opened {
        crate::log::error("tools", &format!("打不开 {id}"));
    }
}

/// 是不是本进程。
fn is_me(app: &objc2_app_kit::NSRunningApplication) -> bool {
    // SAFETY: NSRunningApplication 的公开属性，返回 pid_t。
    let pid: i32 = unsafe { msg_send![app, processIdentifier] };
    u32::try_from(pid).ok() == Some(std::process::id())
}

fn on_off(b: bool) -> isize {
    if b {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    }
}

impl AppDelegate {
    fn new(mtm: MainThreadMarker, runtime: Runtime) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(Ivars {
            runtime,
            item: OnceCell::new(),
            window: OnceCell::new(),
            monitor: RefCell::new(None),
            key_monitor: RefCell::new(None),
            prev_app: RefCell::new(None),
            spoken: RefCell::new(String::new()),
            anchor: Cell::new(NSRect::ZERO),
            panel: OnceCell::new(),
            menu: RefCell::new(None),
            title: RefCell::new((MenuVals::default(), Alert::Normal)),
            settings: Cell::new(config::load()),
            items: RefCell::new(None),
            desktop_window: OnceCell::new(),
            desktop_view: OnceCell::new(),
            desktop_effect: OnceCell::new(),
            panel_effect: OnceCell::new(),
            desktop_visible: Cell::new(false),
            editing: Cell::new(false),
            save_gen: Cell::new(0),
            thermal_observer: OnceCell::new(),
            awake: RefCell::new(None),
            awake_choice: Cell::new(0),
            awake_gen: Cell::new(0),
            low_power_busy: Cell::new(false),
            clean: RefCell::new(Vec::new()),
            clean_monitor: RefCell::new(None),
        });
        // SAFETY: NSObject 的 init 签名正确。
        unsafe { msg_send![super(this), init] }
    }

    fn style(&self) -> Style {
        Style::from_u8(self.ivars().settings.get().style)
    }

    fn lang(&self) -> Lang {
        LangPref::from_u8(self.ivars().settings.get().lang)
            .resolve(crate::i18n::system_language().as_deref())
    }

    /// 设置菜单（右键菜单栏项，或点面板里的“⋯”）：按当前语言整份重建。
    fn build_menu(&self) {
        let mtm = self.mtm();
        let l = self.lang();
        let target: &AnyObject = self.as_ref();
        let menu = NSMenu::new(mtm);
        let sub_choices = |title: &str,
                           sel: Sel,
                           opts: &[(u8, String)]|
         -> (Retained<NSMenuItem>, Vec<(u8, Retained<NSMenuItem>)>) {
            let head = menu_item(mtm, title, None, None);
            let sub = NSMenu::new(mtm);
            let mut v = vec![];
            for (tag, name) in opts {
                let it = menu_item(mtm, name, Some(sel), Some(target));
                it.setTag(isize::from(*tag));
                sub.addItem(&it);
                v.push((*tag, it));
            }
            head.setSubmenu(Some(&sub));
            (head, v)
        };
        let style_opts: Vec<(u8, String)> = Style::ALL
            .iter()
            .map(|s| (s.to_u8(), t(l, s.key()).to_string()))
            .collect();
        let (style_head, styles) = sub_choices(t(l, Key::Style), sel!(setStyle:), &style_opts);
        let (lang_head, langs) = sub_choices(
            t(l, Key::Language),
            sel!(setLanguage:),
            &[
                (0, t(l, Key::FollowSystem).to_string()),
                (1, t(l, Key::LangZh).to_string()),
                (2, t(l, Key::LangEn).to_string()),
            ],
        );
        let (look_head, looks) = sub_choices(
            t(l, Key::Appearance),
            sel!(setAppearance:),
            &[
                (0, t(l, Key::FollowSystem).to_string()),
                (1, t(l, Key::Light).to_string()),
                (2, t(l, Key::Dark).to_string()),
            ],
        );
        // 最上面一组是“动作”，下面才是设置：开机时长、保持亮屏、清洁屏幕、系统工具。
        let uptime = menu_item(mtm, t(l, Key::Uptime), None, None);
        uptime.setEnabled(false);
        menu.addItem(&uptime);
        let awake_opts: Vec<(u8, String)> = crate::view::AWAKE_CHOICES
            .iter()
            .map(|(tag, mins)| {
                let name = match *mins {
                    0 => t(l, Key::AwakeOff).to_string(),
                    u32::MAX => t(l, Key::AwakeForever).to_string(),
                    m if m % 60 == 0 => tf(l, Key::HoursShortFmt, &[&(m / 60).to_string()]),
                    m => tf(l, Key::MinsShortFmt, &[&m.to_string()]),
                };
                (*tag, name)
            })
            .collect();
        let (awake_head, awake) =
            sub_choices(t(l, Key::KeepAwake), sel!(setKeepAwake:), &awake_opts);
        menu.addItem(&awake_head);
        menu.addItem(&menu_item(
            mtm,
            t(l, Key::CleanScreen),
            Some(sel!(cleanScreen:)),
            Some(target),
        ));
        let low_power = menu_item(
            mtm,
            t(l, Key::LowPower),
            Some(sel!(toggleLowPower:)),
            Some(target),
        );
        menu.addItem(&low_power);
        let tool_opts: Vec<(u8, String)> = TOOLS
            .iter()
            .zip(0u8..)
            .map(|((k, _), i)| (i, t(l, *k).to_string()))
            .collect();
        let (tools_head, _) = sub_choices(t(l, Key::Tools), sel!(openTool:), &tool_opts);
        menu.addItem(&tools_head);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        menu.addItem(&style_head);
        menu.addItem(&lang_head);
        menu.addItem(&look_head);
        let summary = menu_item(
            mtm,
            t(l, Key::PanelSummary),
            Some(sel!(toggleSummary:)),
            Some(target),
        );
        menu.addItem(&summary);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let mod_checks =
            |title: &str, sel: Sel| -> (Retained<NSMenuItem>, Vec<(u8, Retained<NSMenuItem>)>) {
                let head = menu_item(mtm, title, None, None);
                let sub = NSMenu::new(mtm);
                let mut v = vec![];
                for (i, m) in Module::ALL.iter().enumerate() {
                    let it = menu_item(mtm, t(l, m.key()), Some(sel), Some(target));
                    let tag = u8::try_from(i).unwrap_or(0);
                    it.setTag(isize::from(tag));
                    sub.addItem(&it);
                    v.push((tag, it));
                }
                head.setSubmenu(Some(&sub));
                (head, v)
            };
        let (show, menu_mods) = mod_checks(t(l, Key::MenuShow), sel!(toggleMenuModule:));
        menu.addItem(&show);
        let crowded = menu_item(mtm, t(l, Key::MenuCrowded), None, None);
        crowded.setEnabled(false);
        crowded.setHidden(true);
        let menu_star = menu_item(
            mtm,
            t(l, Key::MenuMark),
            Some(sel!(toggleMenuStar:)),
            Some(target),
        );
        if let Some(sub) = show.submenu() {
            sub.addItem(&NSMenuItem::separatorItem(mtm));
            sub.addItem(&menu_star);
            sub.addItem(&crowded);
        }
        let ms_opts: Vec<(u8, String)> = MenuStyle::ALL
            .iter()
            .map(|m| (m.to_u8(), t(l, m.key()).to_string()))
            .collect();
        let (ms_head, menu_styles) =
            sub_choices(t(l, Key::MenuBarStyle), sel!(setMenuStyle:), &ms_opts);
        menu.addItem(&ms_head);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let desk = menu_item(
            mtm,
            t(l, Key::ShowDesktop),
            Some(sel!(toggleDesktop:)),
            Some(target),
        );
        menu.addItem(&desk);
        let edit = menu_item(
            mtm,
            t(l, Key::EditDesktop),
            Some(sel!(toggleEditPosition:)),
            Some(target),
        );
        menu.addItem(&edit);
        let lay_opts: Vec<(u8, String)> = Layout::ALL
            .iter()
            .map(|x| (x.to_u8(), t(l, x.key()).to_string()))
            .collect();
        let (lay_head, layouts) =
            sub_choices(t(l, Key::WidgetLayout), sel!(setWidgetLayout:), &lay_opts);
        menu.addItem(&lay_head);
        let (wshow, desk_mods) = mod_checks(t(l, Key::WidgetShows), sel!(toggleWidgetModule:));
        menu.addItem(&wshow);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let panel_slider = self.slider_item(&menu, t(l, Key::PanelOpacity), 0);
        let desk_slider = self.slider_item(&menu, t(l, Key::WidgetOpacity), 1);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let opts: Vec<(u8, String)> = crate::scheduler::REFRESH_CHOICES
            .iter()
            .map(|s| (*s, tf(l, Key::SecondsFmt, &[&s.to_string()])))
            .collect();
        let (rf, refresh) = sub_choices(t(l, Key::Refresh), sel!(setRefresh:), &opts);
        menu.addItem(&rf);
        let tw_opts: Vec<(u8, String)> = crate::store::TEMP_WARN_CHOICES
            .iter()
            .map(|c| {
                let d = if *c == crate::store::TEMP_WARN_DEFAULT {
                    format!(" · {}", t(l, Key::OpacityDefault))
                } else {
                    String::new()
                };
                (*c, format!("{c} °C{d}"))
            })
            .collect();
        let (tw, temp_warn) = sub_choices(t(l, Key::TempWarn), sel!(setTempWarn:), &tw_opts);
        menu.addItem(&tw);
        let login = menu_item(
            mtm,
            t(l, Key::LaunchAtLogin),
            Some(sel!(toggleLogin:)),
            Some(target),
        );
        menu.addItem(&login);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        // SAFETY: terminate: 由 NSApplication 实现，目标为 nil 时沿响应链找到它。
        let quit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(t(l, Key::Quit)),
                Some(sel!(terminate:)),
                ns_string!("q"),
            )
        };
        menu.addItem(&quit);
        *self.ivars().menu.borrow_mut() = Some(menu);
        *self.ivars().items.borrow_mut() = Some(MenuRefs {
            styles,
            langs,
            looks,
            menu_mods,
            crowded,
            menu_star,
            summary,
            menu_styles,
            layouts,
            desk_mods,
            panel_slider,
            desk_slider,
            desktop: desk,
            edit,
            refresh,
            temp_warn,
            login,
            uptime,
            awake_head,
            awake,
            low_power,
        });
        self.refresh_menu_state();
    }

    /// 内建屏刘海右边可用的宽度；没有刘海（或没有内建屏）时是 None。
    fn right_of_notch(&self) -> Option<f64> {
        NSScreen::screens(self.mtm()).iter().find_map(|s| {
            // SAFETY: NSScreen 的公开属性（macOS 12+），返回 NSEdgeInsets / NSRect。
            let (top, right): (f64, NSRect) = unsafe {
                let i: objc2_foundation::NSEdgeInsets = msg_send![&*s, safeAreaInsets];
                (i.top, msg_send![&*s, auxiliaryTopRightArea])
            };
            (top > 0.0 && right.size.width > 0.0).then_some(right.size.width)
        })
    }

    /// 菜单栏项的悬停提示（跟语言走）。
    fn refresh_tooltip(&self) {
        if let Some(b) = self.ivars().item.get().and_then(|i| i.button(self.mtm())) {
            let tip = format!(
                "{} · {}",
                t(self.lang(), Key::AppName),
                t(self.lang(), Key::ItemTip)
            );
            b.setToolTip(Some(&NSString::from_str(&tip)));
        }
    }

    fn menu_style(&self) -> MenuStyle {
        MenuStyle::from_u8(self.ivars().settings.get().menu_style)
    }

    /// 菜单栏项：按模块和样式画成一张图；宽度按最宽值固定，只在模块或样式变化时改。
    fn refresh_title(&self) {
        let mtm = self.mtm();
        let Some(item) = self.ivars().item.get() else {
            return;
        };
        crate::log::trace("menu bar image");
        let st = self.ivars().settings.get();
        let style = self.menu_style();
        let vals = {
            let (v, _) = &*self.ivars().title.borrow();
            MenuVals {
                mods: st.menu,
                hide_star: !st.menu_star,
                ..v.clone()
            }
        };
        // ✻ 关掉后只在告警时出现，那时项会宽出一个记号的位置。
        let w = menubar::width(style, st.menu, menubar::star_shown(&vals)).ceil();
        if (item.length() - w).abs() > 0.1 {
            item.setLength(w);
        }
        if let Some(button) = item.button(mtm) {
            let (v, _) = &*self.ivars().title.borrow();
            let h = NSStatusBar::systemStatusBar().thickness().max(18.0);
            let img = menubar::image(style, &vals, w, h);
            img.setTemplate(false);
            button.setImage(Some(&img));
            // 图里的字旁白读不到：把同样的内容设成无障碍标签。
            let spoken = crate::view::menu_spoken(
                &MenuVals {
                    mods: st.menu,
                    ..v.clone()
                },
                self.lang(),
            );
            if *self.ivars().spoken.borrow() != spoken {
                // SAFETY: NSAccessibility 的标准 setter，参数是 NSString。
                unsafe {
                    let _: () =
                        msg_send![&*button, setAccessibilityLabel: &*NSString::from_str(&spoken)];
                }
                *self.ivars().spoken.borrow_mut() = spoken;
            }
        }
    }

    /// 透明度滑块所在的菜单项：一行标题 + 一行滑块（自定义视图）。`tag` 0 面板、1 桌面窗口。
    fn slider_item(
        &self,
        menu: &NSMenu,
        title: &str,
        which: isize,
    ) -> Retained<super::slider::MenuSlider> {
        let mtm = self.mtm();
        let head = menu_item(mtm, title, None, None);
        head.setEnabled(false);
        menu.addItem(&head);
        let slider = super::slider::MenuSlider::new(mtm, which);
        let it = menu_item(mtm, "", None, None);
        it.setView(Some(&slider));
        menu.addItem(&it);
        slider
    }

    /// 滑块的值变了（拖动中每次变化都来）：实时生效，停下 0.4 秒后才写设置。
    fn opacity_changed(&self, which: isize, v: u8) {
        let mut s = self.ivars().settings.get();
        if which == 0 {
            s.panel_opacity = v;
        } else {
            s.desk_opacity = v;
        }
        self.change_settings_volatile(s);
        self.save_later();
    }

    /// 停下 0.4 秒后保存（拖滑块时去抖）。
    fn save_later(&self) {
        let g = self.ivars().save_gen.get().wrapping_add(1);
        self.ivars().save_gen.set(g);
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(400));
        let _ = dispatch2::DispatchQueue::main().after(
            when.unwrap_or(dispatch2::DispatchTime::NOW),
            move || {
                APP.with(|a| {
                    if let Some(d) = a.get()
                        && d.ivars().save_gen.get() == g
                    {
                        config::save(&d.ivars().settings.get());
                    }
                });
            },
        );
    }

    /// 见 MACMON_SLIDER_CHECK。
    fn slider_check(&self, png: &std::path::Path) {
        use super::slider::{HEIGHT, MenuSlider, WIDTH, knob_x};
        let mtm = self.mtm();
        let slider = MenuSlider::new(mtm, 0);
        let win = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            NSRect::new(NSPoint::new(100.0, 100.0), NSSize::new(WIDTH, HEIGHT)),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: 窗口由本函数持有到结束。
        unsafe { win.setReleasedWhenClosed(false) };
        win.setContentView(Some(&slider));
        slider.setWantsLayer(true);
        let ev = |ty: NSEventType, x: f64| {
            NSEvent::mouseEventWithType_location_modifierFlags_timestamp_windowNumber_context_eventNumber_clickCount_pressure(
                ty,
                slider.convertPoint_toView(NSPoint::new(x, HEIGHT / 2.0), None),
                NSEventModifierFlags::empty(),
                0.0,
                win.windowNumber(),
                None,
                0,
                1,
                1.0,
            )
        };
        let step = |what: &str, ty: NSEventType, x: f64| {
            if let Some(e) = ev(ty, x) {
                // SAFETY: NSResponder 的标准鼠标方法，参数是 NSEvent。
                unsafe {
                    match ty {
                        NSEventType::LeftMouseDown => {
                            let _: () = msg_send![&*slider, mouseDown: &*e];
                        }
                        NSEventType::LeftMouseDragged => {
                            let _: () = msg_send![&*slider, mouseDragged: &*e];
                        }
                        _ => {
                            let _: () = msg_send![&*slider, mouseUp: &*e];
                        }
                    }
                }
            }
            crate::log::trace(&format!(
                "SLIDERCHECK {what}: slider={} setting={}",
                slider.value(),
                self.ivars().settings.get().panel_opacity
            ));
        };
        step("press at 60%", NSEventType::LeftMouseDown, knob_x(60));
        step(
            "drag far past the left edge",
            NSEventType::LeftMouseDragged,
            -300.0,
        );
        // 这里故意不发抬起事件：模拟拖出菜单再松手。
        step(
            "press again at 40% (no mouse-up before)",
            NSEventType::LeftMouseDown,
            knob_x(40),
        );
        step(
            "drag far past the right edge",
            NSEventType::LeftMouseDragged,
            900.0,
        );
        step(
            "press again at 25% (no mouse-up before)",
            NSEventType::LeftMouseDown,
            knob_x(25),
        );
        step("release at 25%", NSEventType::LeftMouseUp, knob_x(25));
        let r = super::preview::snapshot_layer(&slider, png);
        crate::log::trace(&format!("SLIDERCHECK png: {r:?}"));
        win.orderOut(None);
    }

    fn apply_appearance(&self) {
        let mtm = self.mtm();
        let app = NSApplication::sharedApplication(mtm);
        // SAFETY: 读取 AppKit 导出的外观名常量。
        let name = unsafe {
            match self.ivars().settings.get().appearance {
                1 => Some(objc2_app_kit::NSAppearanceNameAqua),
                2 => Some(objc2_app_kit::NSAppearanceNameDarkAqua),
                _ => None,
            }
        };
        let ap = name.and_then(objc2_app_kit::NSAppearance::appearanceNamed);
        if std::env::var("MACMON_APPEARANCE").is_err() {
            objc2_app_kit::NSAppearanceCustomization::setAppearance(&*app, ap.as_deref());
        }
    }

    fn setup(&self) {
        let mtm = self.mtm();
        let st = self.ivars().settings.get();
        self.apply_appearance();
        self.build_menu();
        self.ivars().runtime.set_lang(self.lang());

        // 菜单栏项：宽度按当前风格和显示项的最宽文本固定，只在设置改变时重算。
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(
            menubar::width(
                self.menu_style(),
                st.menu,
                st.menu_star || st.menu.is_empty(),
            )
            .ceil(),
        );
        if let Some(button) = item.button(mtm) {
            // SAFETY: 目标是 self（由 APP 单例保活），动作方法已在上面定义。
            unsafe {
                button.setTarget(Some(self));
                button.setAction(Some(sel!(statusItemClicked:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
            button.setImagePosition(objc2_app_kit::NSCellImagePosition::ImageOnly);
            button.setTitle(ns_string!(""));
        }
        let _ = self.ivars().item.set(item);
        *self.ivars().title.borrow_mut() = (
            MenuVals {
                mods: st.menu,
                ..MenuVals::default()
            },
            Alert::Normal,
        );
        self.refresh_title();
        self.refresh_tooltip();
        self.ivars().runtime.set_menu_items(st.menu);
        self.ivars().runtime.set_refresh(st.refresh);
        self.ivars().runtime.set_temp_warn(st.temp_warn);
        crate::log::trace(&format!("settings loaded: {st:?}"));
        crate::log::trace(&format!("right of notch: {:?}", self.right_of_notch()));

        // 详情面板：毛玻璃底（跟随系统透明度）+ 当前风格的渲染视图。
        let view = PanelView::new(mtm, self.style());
        view.set_summary(st.summary);
        view.set_opacity(st.panel_opacity);
        let (content, effect) = super::backdrop(mtm, view.bounds(), 16.0);
        content.addSubview(&view);
        view.attach_underlay(&content);
        super::set_backdrop_strength(&effect, st.panel_opacity);
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            view.bounds(),
            // 不用 NonactivatingPanel：显示器亮着时，带这个样式的面板每次重绘都让本进程临时多占约 55 MB 的
            // GPU 内存（footprint 的 “Owned physical footprint (unmapped) (graphics)”），去掉后没有（D-034）。
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            true,
        );
        // SAFETY: 我们自己持有窗口，关闭时不能让 AppKit 再释放一次。
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
        window.setHasShadow(true);
        // 8 位色深的后备缓冲（D-026）。
        window.setDepthLimit(objc2_app_kit::NSWindowDepth::TwentyfourBitRGB);
        window.setLevel(NSPopUpMenuWindowLevel);
        // NSPanel 默认 hidesOnDeactivate = YES；本程序是 accessory，从不激活，去掉 NonactivatingPanel 后（D-034）
        // 面板 orderFront 后 isVisible 为真但窗口服务器不显示，点菜单栏项“没反应”（D-042）。
        window.setHidesOnDeactivate(false);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::MoveToActiveSpace
                | NSWindowCollectionBehavior::Transient
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        window.setAcceptsMouseMovedEvents(true);
        // 不透明度拖到 0 时窗口几乎全透明：系统默认让透明像素上的点击穿到后面的窗口，
        // 于是卡片和“⋯”点不中，还会被当成“点了外面”把面板关掉。显式设一次 NO 就关掉这个自动穿透（D-052）。
        window.setIgnoresMouseEvents(false);
        window.setContentView(Some(&content));
        let _ = self.ivars().panel_effect.set(effect);
        let _ = self.ivars().window.set(window);
        let _ = self.ivars().panel.set(view);

        // 桌面窗口。
        let (dw, dv, de) = desktop::create(
            mtm,
            self.style(),
            Layout::from_u8(st.desk_layout),
            st.desk_mods,
        );
        dv.set_opacity(st.desk_opacity);
        super::set_backdrop_strength(&de, st.desk_opacity);
        self.ivars().runtime.set_desk_mods(st.desk_mods);
        let _ = self.ivars().desktop_window.set(dw);
        let _ = self.ivars().desktop_view.set(dv);
        let _ = self.ivars().desktop_effect.set(de);
        self.place_desktop(config::desktop_origin());
        if let Some(w) = self.ivars().desktop_window.get()
            && st.desktop
        {
            w.orderFrontRegardless();
        }

        self.observe_system_events();
        self.update_desktop_visibility();
        self.refresh_menu_state();
        // 启动时已经锁屏：锁屏通知早就发过了，这里补一次暂停。
        // 测量模式（--ui-open-panel / --ui-desktop-visible / --ui-all）不做这个检查，锁屏时也能测出“正常运行”的开销。
        if !MEASURE.with(|m| m.get()) && crate::ffi::session::screen_locked() {
            crate::log::trace("launched while screen locked");
            self.ivars().runtime.set_paused(pause::LOCKED, true);
        }
        style_cycle_if_requested();
        if let Some((panel, secs)) = BENCH.with(|b| b.get()) {
            self.start_bench(panel, secs);
        }
    }

    /// 材质测量：停掉采集，按真实节奏（面板 2 秒、桌面窗口 3 秒）喂典型快照的小幅变化，触发真实动效；到时间退出。
    fn start_bench(&self, panel: bool, secs: u64) {
        self.ivars().runtime.set_paused(pause::LOCKED, true);
        if panel && let Some(w) = self.ivars().desktop_window.get() {
            w.orderOut(None);
        }
        let lang = self.lang();
        let items = self.ivars().settings.get().menu;
        let dmods = self.ivars().settings.get().desk_mods;
        fn tick(n: u64, panel: bool, lang: Lang, items: Mods, dmods: Mods) {
            let s = crate::dash::jitter_snapshot(n);
            let up = UiUpdate {
                menu: Some((crate::view::menu_vals(&s, items), Alert::Normal)),
                panel: panel.then(|| Box::new(crate::dash::dash(&s, lang))),
                desktop: (!panel).then(|| crate::dash::desk(&s, lang, dmods)),
            };
            APP.with(|a| {
                if let Some(d) = a.get() {
                    d.apply(up);
                }
            });
            let period = if panel { 2 } else { 3 };
            let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(period));
            let _ = dispatch2::DispatchQueue::main()
                .after(when.unwrap_or(dispatch2::DispatchTime::NOW), move || {
                    tick(n + 1, panel, lang, items, dmods)
                });
        }
        tick(0, panel, lang, items, dmods);
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(secs + 2));
        let _ = dispatch2::DispatchQueue::main()
            .after(when.unwrap_or(dispatch2::DispatchTime::NOW), || {
                std::process::exit(0)
            });
    }

    /// 桌面窗口位置：给了 `origin` 就用它，否则保持当前位置；最后拉回屏幕可见区内。
    fn place_desktop(&self, origin: Option<(f64, f64)>) {
        let mtm = self.mtm();
        let Some(w) = self.ivars().desktop_window.get() else {
            return;
        };
        let screens: Vec<Rect> = NSScreen::screens(mtm)
            .iter()
            .map(|s| {
                let v = s.visibleFrame();
                Rect::new(v.origin.x, v.origin.y, v.size.width, v.size.height)
            })
            .collect();
        let size = w.frame().size;
        let (x, y) = match origin {
            Some(o) => o,
            None if w.isVisible() => (w.frame().origin.x, w.frame().origin.y),
            None => match screens.first() {
                Some(main) => geometry::default_origin(*main, size.width, size.height),
                None => (0.0, 0.0),
            },
        };
        let (x, y) = geometry::keep_on_screen(Rect::new(x, y, size.width, size.height), &screens);
        w.setFrameOrigin(NSPoint::new(x, y));
        self.refresh_desk_material();
    }

    /// 桌面窗口的材质（方案 D 要按位置重新裁壁纸）。
    fn refresh_desk_material(&self) {
        if let (Some(v), Some(e)) = (
            self.ivars().desktop_view.get(),
            self.ivars().desktop_effect.get(),
        ) {
            v.refresh_material(e);
        }
    }

    fn set_editing(&self, on: bool) {
        let (Some(w), Some(v)) = (
            self.ivars().desktop_window.get(),
            self.ivars().desktop_view.get(),
        ) else {
            return;
        };
        if on && !self.ivars().settings.get().desktop {
            return;
        }
        let was = self.ivars().editing.replace(on);
        desktop::set_editing(w, v, on);
        if was && !on {
            self.place_desktop(None);
            let o = w.frame().origin;
            config::save_desktop_origin(o.x, o.y);
        }
        self.refresh_menu_state();
    }

    /// 应用新设置但不保存（测量用的风格循环）。
    fn change_settings_volatile(&self, new: Settings) {
        self.change_settings_inner(new, false);
    }

    /// 应用并保存新设置。
    fn change_settings(&self, new: Settings) {
        self.change_settings_inner(new, true);
    }

    fn change_settings_inner(&self, new: Settings, persist: bool) {
        let new = new.sanitized();
        let old = self.ivars().settings.replace(new);
        if persist {
            config::save(&new);
        }
        crate::log::trace(&format!("settings saved: {new:?}"));
        let rt = &self.ivars().runtime;
        if old.menu != new.menu {
            rt.set_menu_items(new.menu);
        }
        if old.desk_mods != new.desk_mods {
            rt.set_desk_mods(new.desk_mods);
        }
        if old.panel_opacity != new.panel_opacity
            && let Some(v) = self.ivars().panel.get()
        {
            v.set_opacity(new.panel_opacity);
        }
        if old.panel_opacity != new.panel_opacity
            && let Some(e) = self.ivars().panel_effect.get()
        {
            super::set_backdrop_strength(e, new.panel_opacity);
        }
        if old.desk_opacity != new.desk_opacity
            && let Some(e) = self.ivars().desktop_effect.get()
        {
            super::set_backdrop_strength(e, new.desk_opacity);
        }
        if old.desk_opacity != new.desk_opacity
            && let Some(v) = self.ivars().desktop_view.get()
        {
            v.set_opacity(new.desk_opacity);
        }
        // 只动了不透明度（拖滑块，每个鼠标事件来一次）：到此为止。后面的 refresh_menu_state 会把滑块的值写回去
        // （拖动中改它的值会和拖动打架），还会查一次登录项状态。
        let only_opacity = Settings {
            panel_opacity: old.panel_opacity,
            desk_opacity: old.desk_opacity,
            ..new
        } == old;
        if only_opacity {
            return;
        }
        if old.appearance != new.appearance {
            self.apply_appearance();
        }
        if old.lang != new.lang {
            rt.set_lang(self.lang());
            self.build_menu();
            self.refresh_tooltip();
            self.refresh_title();
        }
        if old.style != new.style {
            let s = self.style();
            if let Some(v) = self.ivars().panel.get() {
                v.set_style(s);
                if self.panel_shown() {
                    self.position_panel();
                    v.did_open();
                }
            }
        }
        if (old.style, old.desk_layout, old.desk_mods)
            != (new.style, new.desk_layout, new.desk_mods)
            && let (Some(w), Some(e), Some(v)) = (
                self.ivars().desktop_window.get(),
                self.ivars().desktop_effect.get(),
                self.ivars().desktop_view.get(),
            )
            && let Some(size) = v.configure(
                self.style(),
                Layout::from_u8(new.desk_layout),
                new.desk_mods,
            )
        {
            // 左上角不动，再拉回屏幕可见区；已保存的位置跟着更新（编辑位置时由退出编辑保存）。
            desktop::resize(w, e, v, size);
            self.place_desktop(None);
            if !self.ivars().editing.get() && config::desktop_origin().is_some() {
                let o = w.frame().origin;
                config::save_desktop_origin(o.x, o.y);
            }
            v.refresh_all();
        }
        if (old.menu, old.menu_style, old.menu_star) != (new.menu, new.menu_style, new.menu_star) {
            self.refresh_title();
        }
        if old.summary != new.summary
            && let Some(v) = self.ivars().panel.get()
        {
            v.set_summary(new.summary);
        }
        if old.refresh != new.refresh {
            rt.set_refresh(new.refresh);
        }
        if old.temp_warn != new.temp_warn {
            rt.set_temp_warn(new.temp_warn);
        }
        if old.desktop != new.desktop
            && let Some(w) = self.ivars().desktop_window.get()
        {
            if new.desktop {
                self.place_desktop(None);
                w.orderFrontRegardless();
            } else {
                self.set_editing(false);
                w.orderOut(None);
            }
            self.update_desktop_visibility();
        }
        self.refresh_menu_state();
    }

    /// 菜单勾选状态与当前设置一致。
    fn refresh_menu_state(&self) {
        let items = self.ivars().items.borrow();
        let Some(m) = items.as_ref() else { return };
        let s = self.ivars().settings.get();
        for (tag, it) in &m.styles {
            it.setState(on_off(*tag == s.style));
        }
        for (tag, it) in &m.langs {
            it.setState(on_off(*tag == s.lang));
        }
        for (tag, it) in &m.looks {
            it.setState(on_off(*tag == s.appearance));
        }
        for (i, it) in &m.menu_mods {
            if let Some(md) = Module::from_index(usize::from(*i)) {
                it.setState(on_off(s.menu.has(md)));
            }
        }
        for (tag, it) in &m.menu_styles {
            it.setState(on_off(*tag == s.menu_style));
        }
        for (tag, it) in &m.layouts {
            it.setState(on_off(*tag == s.desk_layout));
            it.setEnabled(s.desktop);
        }
        for (i, it) in &m.desk_mods {
            if let Some(md) = Module::from_index(usize::from(*i)) {
                let on = s.desk_mods.has(md);
                it.setState(on_off(on));
                // 只剩一个模块时不能再关掉它。
                it.setEnabled(s.desktop && !(on && s.desk_mods.len() == 1));
            }
        }
        m.crowded.setHidden(!crate::view::menu_crowded(
            menubar::width(self.menu_style(), s.menu, s.menu_star || s.menu.is_empty()),
            self.right_of_notch(),
        ));
        m.menu_star.setState(on_off(s.menu_star));
        m.summary.setState(on_off(s.summary));
        m.panel_slider.set_value(s.panel_opacity);
        m.desk_slider.set_value(s.desk_opacity);
        m.panel_slider.set_enabled(true);
        m.desk_slider.set_enabled(s.desktop);
        m.desktop.setState(on_off(s.desktop));
        m.edit.setState(on_off(self.ivars().editing.get()));
        m.edit.setEnabled(s.desktop);
        for (secs, it) in &m.refresh {
            it.setState(on_off(*secs == s.refresh));
        }
        for (c, it) in &m.temp_warn {
            it.setState(on_off(*c == s.temp_warn));
        }
        let choice = self.ivars().awake_choice.get();
        m.awake_head.setState(on_off(choice != 0));
        for (tag, it) in &m.awake {
            it.setState(on_off(*tag == choice));
        }
        let login = crate::login::current();
        m.login.setState(on_off(login.is_some()));
        let l = self.lang();
        m.login.setTitle(&NSString::from_str(match login {
            Some(crate::login::Method::SmAppServicePending) => t(l, Key::LaunchPending),
            _ => t(l, Key::LaunchAtLogin),
        }));
    }

    /// 菜单最上面的“已开机 …”：弹出菜单前调用。
    fn refresh_uptime(&self) {
        let items = self.ivars().items.borrow();
        let Some(m) = items.as_ref() else { return };
        let l = self.lang();
        let text = crate::ffi::sysctl::uptime_secs().map_or_else(
            || crate::format::DASH.to_string(),
            |s| crate::view::uptime_text(s, l),
        );
        m.uptime
            .setTitle(&NSString::from_str(&tf(l, Key::UptimeMenuFmt, &[&text])));
        // 低电量模式可能在别处被改（系统设置、控制中心），每次弹菜单前读一次。
        m.low_power
            .setState(on_off(NSProcessInfo::processInfo().isLowPowerModeEnabled()));
    }

    /// 切换低电量模式：在后台线程跑用户建的那个快捷指令；没有就说明怎么建，失败就说明原因。
    /// 结果不用回写：菜单每次弹出前读系统的状态，电池卡片跟着下一次采样变。
    fn toggle_low_power(&self) {
        if self.ivars().low_power_busy.replace(true) {
            return;
        }
        std::thread::spawn(|| {
            let r = run_low_power_shortcut();
            dispatch2::DispatchQueue::main().exec_async(move || {
                APP.with(|a| {
                    if let Some(d) = a.get() {
                        d.ivars().low_power_busy.set(false);
                        match r {
                            Ok(true) => crate::log::trace("low power mode toggled"),
                            Ok(false) => d.low_power_alert(true, ""),
                            Err(e) => d.low_power_alert(false, &e),
                        }
                    }
                });
            });
        });
    }

    /// `setup`：还没有快捷指令，说明怎么建；否则是运行失败。两种都给一个“打开快捷指令”的按钮。
    fn low_power_alert(&self, setup: bool, err: &str) {
        let mtm = self.mtm();
        let l = self.lang();
        if !err.is_empty() {
            crate::log::error("low power", err);
        }
        let (title, body) = if setup {
            (Key::LowPowerSetupTitle, Key::LowPowerSetupBody)
        } else {
            (Key::LowPowerFailTitle, Key::LowPowerFailBody)
        };
        let alert = objc2_app_kit::NSAlert::new(mtm);
        alert.setMessageText(&NSString::from_str(t(l, title)));
        alert.setInformativeText(&NSString::from_str(&tf(l, body, &[LOW_POWER_SHORTCUT])));
        alert.addButtonWithTitle(&NSString::from_str(t(l, Key::OpenShortcuts)));
        alert.addButtonWithTitle(&NSString::from_str(t(l, Key::Cancel)));
        // 菜单栏应用平时不在前台，不激活的话提示框会被别的窗口盖住。
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        if alert.runModal() == objc2_app_kit::NSAlertFirstButtonReturn {
            let ws = NSWorkspace::sharedWorkspace();
            if let Some(url) =
                ws.URLForApplicationWithBundleIdentifier(ns_string!("com.apple.shortcuts"))
            {
                ws.openURL(&url);
            }
        }
    }

    /// 保持亮屏：按 `tag`（view::AWAKE_CHOICES）开、关或换时长。有时限的到点自动关。
    fn set_awake(&self, tag: u8) {
        let iv = self.ivars();
        let generation = iv.awake_gen.get() + 1;
        iv.awake_gen.set(generation);
        let mins = crate::view::awake_minutes(tag);
        if mins == 0 {
            iv.awake.borrow_mut().take();
            iv.awake_choice.set(0);
        } else {
            let mut held = iv.awake.borrow_mut();
            if held.is_none() {
                *held = crate::ffi::power::DisplayAwake::hold("mac-monitor: keep screen on");
            }
            if held.is_some() {
                iv.awake_choice.set(tag);
            } else {
                crate::log::error("awake", "IOPMAssertionCreateWithName 失败");
                iv.awake_choice.set(0);
            }
        }
        if iv.awake_choice.get() != 0 && mins != u32::MAX {
            let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(
                u64::from(mins) * 60,
            ));
            let _ = dispatch2::DispatchQueue::main().after(
                when.unwrap_or(dispatch2::DispatchTime::NOW),
                move || {
                    APP.with(|a| {
                        if let Some(d) = a.get()
                            && d.ivars().awake_gen.get() == generation
                        {
                            d.set_awake(0);
                        }
                    });
                },
            );
        }
        crate::log::trace(&format!("keep awake = {}", iv.awake_choice.get()));
        if let Some(v) = iv.panel.get() {
            v.set_awake(iv.awake_choice.get() != 0);
        }
        self.refresh_menu_state();
    }

    /// 清洁屏幕：每块屏盖一个纯黑窗口（方便看清灰尘和指纹），按任意键或点一下退出。
    /// 窗口只有背景色，没有内容视图，不走任何绘图路径。
    fn start_clean(&self) {
        let mtm = self.mtm();
        if !self.ivars().clean.borrow().is_empty() {
            return;
        }
        self.close_panel();
        let mut wins = Vec::new();
        for s in NSScreen::screens(mtm).iter() {
            // SAFETY: 标准的 NSWindow 初始化。
            let w = unsafe {
                NSWindow::initWithContentRect_styleMask_backing_defer(
                    NSWindow::alloc(mtm),
                    s.frame(),
                    NSWindowStyleMask::Borderless,
                    NSBackingStoreType::Buffered,
                    false,
                )
            };
            // SAFETY: 我们自己持有窗口，关闭时不能让 AppKit 再释放一次。
            unsafe { w.setReleasedWhenClosed(false) };
            w.setBackgroundColor(Some(&objc2_app_kit::NSColor::blackColor()));
            w.setLevel(objc2_app_kit::NSScreenSaverWindowLevel);
            w.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::Stationary
                    | NSWindowCollectionBehavior::IgnoresCycle
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
            w.setFrame_display(s.frame(), true);
            w.orderFrontRegardless();
            wins.push(w);
        }
        if wins.is_empty() {
            return;
        }
        *self.ivars().clean.borrow_mut() = wins;
        // 切到前台才收得到按键（和面板的 Esc 同理，D-051）。
        #[allow(deprecated)]
        NSApplication::sharedApplication(mtm).activateIgnoringOtherApps(true);
        objc2_app_kit::NSCursor::hide();
        let block = RcBlock::new(|_e: NonNull<NSEvent>| -> *mut NSEvent {
            APP.with(|a| {
                if let Some(d) = a.get() {
                    d.end_clean();
                }
            });
            // 这次按键/点击只用来退出，不再往下传。
            std::ptr::null_mut()
        });
        // SAFETY: 处理块返回 nil（吞掉事件），符合接口约定。
        let m = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(
                NSEventMask::KeyDown
                    | NSEventMask::LeftMouseDown
                    | NSEventMask::RightMouseDown
                    | NSEventMask::OtherMouseDown,
                &block,
            )
        };
        *self.ivars().clean_monitor.borrow_mut() = m;
        crate::log::trace("clean screen: on");
    }

    fn end_clean(&self) {
        let wins = std::mem::take(&mut *self.ivars().clean.borrow_mut());
        if wins.is_empty() {
            return;
        }
        for w in &wins {
            w.orderOut(None);
        }
        if let Some(m) = self.ivars().clean_monitor.borrow_mut().take() {
            // SAFETY: m 是 addLocalMonitor 返回的对象，只移除一次。
            unsafe { NSEvent::removeMonitor(&m) };
        }
        objc2_app_kit::NSCursor::unhide();
        crate::log::trace("clean screen: off");
    }

    /// 遮挡状态变化：通知引擎启停桌面窗口专用的采集；重新可见时补画一次。
    fn update_desktop_visibility(&self) {
        let Some(w) = self.ivars().desktop_window.get() else {
            return;
        };
        let visible = FORCE_DESKTOP_VISIBLE.with(|f| f.get())
            || (w.isVisible() && w.occlusionState().contains(NSWindowOcclusionState::Visible));
        if visible == self.ivars().desktop_visible.get() {
            return;
        }
        self.ivars().desktop_visible.set(visible);
        crate::log::trace(&format!("desktop visible = {visible}"));
        if visible && let Some(v) = self.ivars().desktop_view.get() {
            v.refresh_all();
        }
        self.ivars().runtime.set_desktop_visible(visible);
    }

    fn observe_system_events(&self) {
        let ws = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: 读取 AppKit 导出的通知名常量。
        let names: [&NSNotificationName; 7] = unsafe {
            [
                objc2_app_kit::NSWorkspaceActiveSpaceDidChangeNotification,
                NSWorkspaceWillSleepNotification,
                NSWorkspaceDidWakeNotification,
                NSWorkspaceScreensDidSleepNotification,
                NSWorkspaceScreensDidWakeNotification,
                NSWorkspaceSessionDidResignActiveNotification,
                NSWorkspaceSessionDidBecomeActiveNotification,
            ]
        };
        let sel: Sel = sel!(systemEvent:);
        for n in names {
            // SAFETY: self 由 APP 单例保活到进程结束；选择子签名是 (NSNotification)。
            unsafe { ws.addObserver_selector_name_object(self, sel, Some(n), None) };
        }
        // SAFETY: 同上；读取 AppKit 导出的通知名常量。
        unsafe {
            ws.addObserver_selector_name_object(
                self,
                sel!(appActivated:),
                Some(objc2_app_kit::NSWorkspaceDidActivateApplicationNotification),
                None,
            )
        };
        let dc = NSDistributedNotificationCenter::defaultCenter();
        for n in [SCREEN_LOCKED, SCREEN_UNLOCKED] {
            let name = NSString::from_str(n);
            // SAFETY: 同上。
            unsafe { dc.addObserver_selector_name_object(self, sel, Some(&name), None) };
        }

        let nc = NSNotificationCenter::defaultCenter();
        if let Some(w) = self.ivars().desktop_window.get() {
            // SAFETY: self 由 APP 单例保活；只观察桌面窗口自己的通知。
            unsafe {
                nc.addObserver_selector_name_object(
                    self,
                    sel!(desktopOcclusionChanged:),
                    Some(NSWindowDidChangeOcclusionStateNotification),
                    Some(w),
                )
            };
        }
        // SAFETY: 同上；显示器插拔、分辨率变化时把桌面窗口拉回屏幕内。
        unsafe {
            nc.addObserver_selector_name_object(
                self,
                sel!(screensChanged:),
                Some(NSApplicationDidChangeScreenParametersNotification),
                None,
            )
        };

        // 热状态：订阅变化通知，不轮询。通知可能在任意线程发出，块里只用线程安全的 Runtime。
        let rt = self.ivars().runtime.clone();
        let block = RcBlock::new(move |_n: NonNull<NSNotification>| {
            let raw = NSProcessInfo::processInfo().thermalState().0;
            rt.set_thermal_state(ThermalLevel::from_raw(raw));
        });
        // SAFETY: 读取 Foundation 导出的通知名常量；块被通知中心复制保存。
        let token = unsafe {
            nc.addObserverForName_object_queue_usingBlock(
                Some(NSProcessInfoThermalStateDidChangeNotification),
                None,
                None,
                &block,
            )
        };
        let _ = self.ivars().thermal_observer.set(token);
    }

    fn on_system_event(&self, name: &str) {
        let rt = &self.ivars().runtime;
        if name == "NSWorkspaceActiveSpaceDidChangeNotification" {
            // 换了桌面空间：面板收起；壁纸可能不同（材质方案 D）。
            self.close_panel();
            self.refresh_desk_material();
            return;
        }
        let (reason, on) = match name {
            "NSWorkspaceWillSleepNotification" => (pause::SYSTEM_SLEEP, true),
            "NSWorkspaceDidWakeNotification" => (pause::SYSTEM_SLEEP, false),
            "NSWorkspaceScreensDidSleepNotification" => (pause::SCREEN_SLEEP, true),
            "NSWorkspaceScreensDidWakeNotification" => (pause::SCREEN_SLEEP, false),
            "NSWorkspaceSessionDidResignActiveNotification" => (pause::SESSION_INACTIVE, true),
            "NSWorkspaceSessionDidBecomeActiveNotification" => (pause::SESSION_INACTIVE, false),
            SCREEN_LOCKED => (pause::LOCKED, true),
            SCREEN_UNLOCKED => (pause::LOCKED, false),
            _ => return,
        };
        crate::log::trace(&format!(
            "system event {name}: pause reason {reason} = {on}"
        ));
        if on {
            self.close_panel();
            self.end_clean();
            // 锁屏、睡眠、换用户之后没人在看屏幕：保持亮屏自动关掉，免得忘了关一直耗电（D-058）。
            // 显示器自己熄灭不算（开着保持亮屏时它本来就不会因闲置熄灭）。
            if reason != pause::SCREEN_SLEEP && self.ivars().awake_choice.get() != 0 {
                self.set_awake(0);
            }
        }
        rt.set_paused(reason, on);
        if !on {
            // 唤醒后显示器配置可能变了。
            self.place_desktop(None);
        }
    }

    fn panel_shown(&self) -> bool {
        self.ivars().window.get().is_some_and(|w| w.isVisible())
    }

    fn toggle_panel(&self) {
        if self.panel_shown() {
            self.close_panel_restoring()
        } else {
            self.open_panel()
        }
    }

    /// 菜单栏项在屏幕上的矩形；取不到时退回鼠标位置。
    fn anchor_rect(&self) -> NSRect {
        let mtm = self.mtm();
        let from_button = self
            .ivars()
            .item
            .get()
            .and_then(|i| i.button(mtm))
            .and_then(|b| {
                let w = b.window()?;
                Some(w.convertRectToScreen(b.convertRect_toView(b.bounds(), None)))
            });
        from_button.unwrap_or_else(|| {
            let p = NSEvent::mouseLocation();
            NSRect::new(NSPoint::new(p.x - 1.0, p.y - 1.0), NSSize::new(2.0, 2.0))
        })
    }

    /// 面板顶边贴在菜单栏项下方，水平居中，限制在屏幕可见区域内。
    fn position_panel(&self) {
        let mtm = self.mtm();
        let (Some(w), Some(view)) = (self.ivars().window.get(), self.ivars().panel.get()) else {
            return;
        };
        let a = self.ivars().anchor.get();
        let size = NSSize::new(view.width(), view.height());
        let screen = NSScreen::screens(mtm)
            .iter()
            .find(|s| {
                let f = s.frame();
                geometry::Rect::new(f.origin.x, f.origin.y, f.size.width, f.size.height)
                    .contains_point(
                        a.origin.x + a.size.width / 2.0,
                        a.origin.y + a.size.height / 2.0,
                    )
            })
            .or_else(|| NSScreen::mainScreen(mtm));
        let mut x = a.origin.x + a.size.width / 2.0 - size.width / 2.0;
        let mut top = a.origin.y - 4.0;
        if let Some(sc) = screen {
            let v = sc.visibleFrame();
            x = x.clamp(
                v.origin.x + 4.0,
                (v.origin.x + v.size.width - size.width - 4.0).max(v.origin.x),
            );
            top = top.min(v.origin.y + v.size.height);
        }
        w.setFrame_display(NSRect::new(NSPoint::new(x, top - size.height), size), true);
    }

    fn open_panel(&self) {
        let Some(w) = self.ivars().window.get() else {
            return;
        };
        // 把本应用切到前台：面板不是 key window（D-034），不在前台就收不到按键，Esc 没法用（D-051）。
        // 记下原来的前台应用，关闭时还给它。测量模式不切（会打断正在用的应用）。
        if !MEASURE.with(|m| m.get()) {
            let front = NSWorkspace::sharedWorkspace().frontmostApplication();
            *self.ivars().prev_app.borrow_mut() = front.filter(|f| !is_me(f));
            #[allow(deprecated)]
            NSApplication::sharedApplication(self.mtm()).activateIgnoringOtherApps(true);
        }
        self.ivars().runtime.set_panel_open(true);
        self.ivars().anchor.set(self.anchor_rect());
        self.position_panel();
        if let Some(v) = self.ivars().panel.get() {
            v.did_open();
        }
        w.orderFrontRegardless();
        crate::log::trace(&format!(
            "panel open: anchor={:?} frame={:?} visible={}",
            self.ivars().anchor.get(),
            w.frame(),
            w.isVisible()
        ));
        // 只在开 trace 时：0.4 秒后记一下本应用是不是真的到了前台（按键能不能收到取决于它）。
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(400));
        let _ = dispatch2::DispatchQueue::main().after(
            when.unwrap_or(dispatch2::DispatchTime::NOW),
            || {
                if std::env::var_os("MACMON_TRACE").is_some()
                    && let Some(mtm) = MainThreadMarker::new()
                {
                    let front = NSWorkspace::sharedWorkspace().frontmostApplication();
                    crate::log::trace(&format!(
                        "panel open +0.4s: app active={} frontmost is us={}",
                        NSApplication::sharedApplication(mtm).isActive(),
                        front.is_some_and(|f| is_me(&f)),
                    ));
                }
            },
        );
        snapshot_if_requested();
        // 点其他应用（包括桌面和菜单栏）时关闭；点菜单栏项本身由它的动作处理。
        let block = RcBlock::new(|_e: NonNull<NSEvent>| {
            APP.with(|a| {
                if let Some(d) = a.get() {
                    let p = NSEvent::mouseLocation();
                    let r = d.ivars().anchor.get();
                    let inside = p.x >= r.origin.x
                        && p.x <= r.origin.x + r.size.width
                        && p.y >= r.origin.y
                        && p.y <= r.origin.y + r.size.height;
                    if !inside {
                        crate::log::trace(&format!("panel close: outside click at {p:?}"));
                        d.close_panel();
                    }
                }
            });
        });
        let m = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown | NSEventMask::OtherMouseDown,
            &block,
        );
        self.remove_monitor();
        *self.ivars().monitor.borrow_mut() = m;
        // Esc 关闭。面板不是 key window（D-034），按键靠本地监视器接：本应用在前台时（打开面板时已切到前台）才收得到。
        let key_block = RcBlock::new(|e: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: 处理块被调用期间事件对象有效。
            let ev = unsafe { e.as_ref() };
            if ev.keyCode() == 53 {
                APP.with(|a| {
                    if let Some(d) = a.get() {
                        crate::log::trace("panel close: esc");
                        d.close_panel_restoring();
                    }
                });
                return std::ptr::null_mut();
            }
            e.as_ptr()
        });
        // SAFETY: 处理块返回传入的事件或 nil，符合接口约定。
        let km = unsafe {
            NSEvent::addLocalMonitorForEventsMatchingMask_handler(NSEventMask::KeyDown, &key_block)
        };
        *self.ivars().key_monitor.borrow_mut() = km;
    }

    fn remove_monitor(&self) {
        if let Some(m) = self.ivars().monitor.borrow_mut().take() {
            // SAFETY: m 是 addGlobalMonitor 返回的对象，只移除一次。
            unsafe { NSEvent::removeMonitor(&m) };
        }
        if let Some(m) = self.ivars().key_monitor.borrow_mut().take() {
            // SAFETY: m 是 addLocalMonitor 返回的对象，只移除一次。
            unsafe { NSEvent::removeMonitor(&m) };
        }
    }

    /// 用户主动收起（Esc、再点一次菜单栏项）：关闭后把焦点还给打开面板前的应用。
    /// 其他关闭原因（点了别处、切了应用、锁屏……）不还：那时前台已经是用户要去的地方。
    fn close_panel_restoring(&self) {
        let prev = self.ivars().prev_app.borrow_mut().take();
        self.close_panel();
        if let Some(p) = prev
            && NSApplication::sharedApplication(self.mtm()).isActive()
        {
            p.activateWithOptions(objc2_app_kit::NSApplicationActivationOptions::empty());
        }
    }

    fn close_panel(&self) {
        crate::log::trace("panel close requested");
        self.ivars().prev_app.borrow_mut().take();
        self.remove_monitor();
        if let Some(w) = self.ivars().window.get()
            && w.isVisible()
        {
            w.orderOut(None);
            if let Some(v) = self.ivars().panel.get() {
                v.did_close();
            }
            self.ivars().runtime.set_panel_open(false);
        }
    }

    fn show_menu_from_item(&self) {
        let mtm = self.mtm();
        let menu = self.ivars().menu.borrow().clone();
        let (Some(item), Some(menu)) = (self.ivars().item.get(), menu) else {
            return;
        };
        self.refresh_uptime();
        // 面板开着就让它留着：拖“面板不透明度”时要能看到效果（D-051）。菜单在自己的应用里，不会触发“点外面关闭”。
        // 临时挂上菜单并模拟点击，系统负责定位；关闭后摘掉，左键仍然打开面板。
        item.setMenu(Some(&menu));
        if let Some(button) = item.button(mtm) {
            // SAFETY: 标准 NSControl 方法。
            unsafe { button.performClick(None) };
        }
        item.setMenu(None);
    }

    fn apply(&self, up: UiUpdate) {
        if let Some(t) = up.menu
            && *self.ivars().title.borrow() != t
        {
            *self.ivars().title.borrow_mut() = t;
            self.refresh_title();
        }
        if let (Some(d), Some(v)) = (up.desktop, self.ivars().desktop_view.get()) {
            v.set_model(d, self.ivars().desktop_visible.get());
        }
        if let (Some(m), Some(view)) = (up.panel, self.ivars().panel.get())
            && view.set_model(*m).is_some()
            && self.panel_shown()
        {
            // 高度变了，窗口重新定位（顶边不动）。
            self.position_panel();
        }
    }
}

/// 设置菜单里的滑块（ui::slider）值变了。`which`：0 面板、1 桌面窗口。
pub(super) fn opacity_slider_changed(which: isize, v: u8) {
    APP.with(|a| {
        if let Some(d) = a.get() {
            d.opacity_changed(which, v);
        }
    });
}

/// 面板内容高度变了（展开/收起卡片）：窗口重新定位，顶边不动。
pub(super) fn panel_resized() {
    APP.with(|a| {
        if let Some(d) = a.get()
            && d.panel_shown()
        {
            d.position_panel();
        }
    });
}

/// 面板底部动作条的按钮被点了。保持亮屏在这里只有开/关（开 = 直到手动关闭；要定时的去菜单里选）。
pub(super) fn panel_action(a: super::theme::Action) {
    use super::theme::Action;
    APP.with(|app| {
        let Some(d) = app.get() else { return };
        match a {
            Action::Awake => {
                let on = d.ivars().awake_choice.get() != 0;
                d.set_awake(if on { 0 } else { 4 });
            }
            Action::CleanScreen => d.start_clean(),
            Action::Tool(i) => open_tool_at(usize::from(i)),
        }
    });
}

/// 进程条右端的“⋯”：弹出设置菜单。
pub(super) fn show_options_from_panel(view: &objc2_app_kit::NSView, at: NSPoint) {
    APP.with(|a| {
        if let Some(d) = a.get()
            && let Some(menu) = d.ivars().menu.borrow().clone()
        {
            d.refresh_uptime();
            menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(view));
        }
    });
}

/// 测量用：MACMON_STYLE_CYCLE=N 时每 2 秒切换一次风格，共 N 次（检查切换后图层是否释放、内存是否增长）。
fn style_cycle_if_requested() {
    let Some(n) = std::env::var("MACMON_STYLE_CYCLE")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
    else {
        return;
    };
    fn step(left: u32) {
        if left == 0 {
            crate::log::trace("style cycle done");
            return;
        }
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(2));
        let _ = dispatch2::DispatchQueue::main().after(
            when.unwrap_or(dispatch2::DispatchTime::NOW),
            move || {
                APP.with(|a| {
                    if let Some(d) = a.get() {
                        let mut s = d.ivars().settings.get();
                        s.style = (s.style + 1) % 3;
                        d.change_settings_volatile(s);
                    }
                });
                step(left - 1);
            },
        );
    }
    step(n);
}

/// 开发用：设了 MACMON_SNAPSHOT=<文件> 时，面板打开 1.5 秒后把它的图层树（含动画图层的最终状态）存成 PNG。
fn snapshot_if_requested() {
    let Ok(path) = std::env::var("MACMON_SNAPSHOT") else {
        return;
    };
    let ms = std::env::var("MACMON_SNAPSHOT_DELAY_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1500);
    let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(ms));
    let _ = dispatch2::DispatchQueue::main().after(
        when.unwrap_or(dispatch2::DispatchTime::NOW),
        move || {
            APP.with(|a| {
                if let Some(d) = a.get()
                    && let Some(w) = d.ivars().window.get()
                    && w.isVisible()
                    && let Some(v) = d.ivars().panel.get()
                {
                    let r = super::preview::snapshot_layer(v, std::path::Path::new(&path));
                    crate::log::trace(&format!("snapshot {path}: {r:?}"));
                }
            });
        },
    );
}

/// 从任意线程调用：把更新投递到主线程。
pub fn post_update(up: UiUpdate) {
    dispatch2::DispatchQueue::main().exec_async(move || {
        APP.with(|a| {
            if let Some(d) = a.get() {
                d.apply(up);
            }
        });
    });
}

/// 进入界面模式；不返回。`open_panel`、`force_desktop` 只供资源测量：
/// 启动后自动打开详情面板；把桌面窗口当作一直可见。
/// `--bench-material <方案> <panel|desktop> <秒数>`。
pub fn bench(
    runtime_factory: impl FnOnce() -> Runtime,
    scheme: &str,
    surface: &str,
    secs: u64,
) -> Result<(), String> {
    let mat =
        theme::Material::parse(scheme).ok_or_else(|| format!("未知方案：{scheme}（A|B|C|D）"))?;
    let panel = match surface {
        "panel" => true,
        "desktop" => false,
        _ => return Err(format!("未知的面：{surface}（panel|desktop）")),
    };
    let _ = theme::BENCH_MATERIAL.set(mat);
    BENCH.with(|b| b.set(Some((panel, secs))));
    run(runtime_factory, panel, !panel);
    Ok(())
}

pub fn run(runtime_factory: impl FnOnce() -> Runtime, open_panel: bool, force_desktop: bool) {
    FORCE_DESKTOP_VISIBLE.with(|f| f.set(force_desktop));
    MEASURE.with(|m| m.set(open_panel || force_desktop));
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("界面必须在主线程启动");
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    // 开发用：MACMON_APPEARANCE=light|dark 强制外观（检查浅色/深色）。
    if let Ok(a) = std::env::var("MACMON_APPEARANCE") {
        // SAFETY: 读取 AppKit 导出的外观名常量。
        let name = unsafe {
            if a == "light" {
                objc2_app_kit::NSAppearanceNameAqua
            } else {
                objc2_app_kit::NSAppearanceNameDarkAqua
            }
        };
        if let Some(ap) = objc2_app_kit::NSAppearance::appearanceNamed(name) {
            objc2_app_kit::NSAppearanceCustomization::setAppearance(&*app, Some(&ap));
        }
    }
    let delegate = AppDelegate::new(mtm, runtime_factory());
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    APP.with(|a| {
        let _ = a.set(delegate);
    });
    // 开发用：MACMON_OPEN_PANEL=1 在正常模式（不是测量模式）下启动后自动打开面板，用来脚本化地检查关闭逻辑。
    let open_panel = open_panel || std::env::var("MACMON_OPEN_PANEL").is_ok_and(|v| v == "1");
    // 开发用：MACMON_SLIDER_CHECK=<png 路径> 启动 1.5 秒后在一个离屏窗口里直接调滑块的鼠标处理方法，
    // 走一遍“拖到最左、不给抬起事件、再按下去”的顺序，把每一步的值记进 trace，最后把滑块画成 PNG。
    if let Ok(png) = std::env::var("MACMON_SLIDER_CHECK") {
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(1500));
        let _ = dispatch2::DispatchQueue::main().after(
            when.unwrap_or(dispatch2::DispatchTime::NOW),
            move || {
                APP.with(|a| {
                    if let Some(d) = a.get() {
                        d.slider_check(std::path::Path::new(&png));
                    }
                });
            },
        );
    }
    // 开发用：MACMON_KEEP_AWAKE=<标签> 启动 1.5 秒后打开“保持亮屏”（标签见 view::AWAKE_CHOICES），
    // MACMON_CLEAN_SCREEN=<秒> 启动 2 秒后进入“清洁屏幕”、过这么多秒自动退出。发不了合成的鼠标键盘事件，靠它们脚本化验证。
    {
        fn later(ms: u64, f: impl FnOnce(&AppDelegate) + Send + 'static) {
            let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(ms));
            let _ = dispatch2::DispatchQueue::main().after(
                when.unwrap_or(dispatch2::DispatchTime::NOW),
                move || {
                    APP.with(|a| {
                        if let Some(d) = a.get() {
                            f(d);
                        }
                    });
                },
            );
        }
        let num = |k: &str| std::env::var(k).ok().and_then(|v| v.parse::<u64>().ok());
        if let Some(tag) = num("MACMON_KEEP_AWAKE") {
            later(1500, move |d| d.set_awake(u8::try_from(tag).unwrap_or(0)));
        }
        if num("MACMON_LOW_POWER").is_some() {
            later(1500, |d| d.toggle_low_power());
        }
        if let Some(secs) = num("MACMON_CLEAN_SCREEN") {
            later(2000, |d| d.start_clean());
            later(2000 + secs * 1000, |d| d.end_clean());
        }
    }
    // 开发用：MACMON_OPEN_MENU=N 启动 3 秒后弹出设置菜单，共 N 次（每次 1.5 秒后自动收起、再过 1 秒重开），
    // 用来截图检查菜单里的控件在第一次和之后各次打开时的状态。
    if let Some(n) = std::env::var("MACMON_OPEN_MENU")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
    {
        fn after(ms: u64, f: impl FnOnce() + Send + 'static) {
            let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_millis(ms));
            let _ = dispatch2::DispatchQueue::main()
                .after(when.unwrap_or(dispatch2::DispatchTime::NOW), f);
        }
        for i in 0..n {
            let t0 = 3000 + u64::from(i) * 2500;
            // 最后一次不自动收起。
            if i + 1 < n {
                after(t0 + 1500, || {
                    APP.with(|a| {
                        if let Some(d) = a.get()
                            && let Some(m) = d.ivars().menu.borrow().as_ref()
                        {
                            m.cancelTracking();
                        }
                    });
                });
            }
            after(t0, || {
                APP.with(|a| {
                    if let Some(d) = a.get() {
                        d.show_menu_from_item();
                    }
                });
            });
        }
    }
    if open_panel {
        // MACMON_PANEL_DELAY（秒）：测量时让启动阶段先过去再打开面板，默认 1 秒。
        let delay = std::env::var("MACMON_PANEL_DELAY")
            .ok()
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(1);
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(delay));
        let _ = dispatch2::DispatchQueue::main().after(
            when.unwrap_or(dispatch2::DispatchTime::NOW),
            || {
                APP.with(|a| {
                    if let Some(d) = a.get() {
                        d.toggle_panel();
                    }
                });
            },
        );
    }
    app.run();
}
