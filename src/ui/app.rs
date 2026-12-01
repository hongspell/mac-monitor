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
    NSApplicationDidChangeScreenParametersNotification, NSAttributedStringNSStringDrawing,
    NSBackingStoreType, NSControlStateValueOff, NSControlStateValueOn, NSEvent, NSEventMask,
    NSEventModifierFlags, NSEventType, NSFont, NSFontAttributeName, NSMenu, NSMenuItem, NSPanel,
    NSPopUpMenuWindowLevel, NSScreen, NSStatusBar, NSStatusItem, NSWindow,
    NSWindowCollectionBehavior, NSWindowDidChangeOcclusionStateNotification,
    NSWindowOcclusionState, NSWindowStyleMask, NSWorkspace, NSWorkspaceDidWakeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSAttributedStringKey, NSDictionary,
    NSDistributedNotificationCenter, NSNotification, NSNotificationCenter, NSNotificationName,
    NSObject, NSObjectProtocol, NSPoint, NSProcessInfo,
    NSProcessInfoThermalStateDidChangeNotification, NSRect, NSSize, NSString, ns_string,
};

use super::desktop::{self, DesktopView};
use super::panel::PanelView;
use super::theme::{self, Style};
use crate::engine::{UiUpdate, pause};
use crate::format;
use crate::geometry::{self, Rect};
use crate::i18n::{Key, Lang, LangPref, t, tf};
use crate::runtime::Runtime;
use crate::sampler::temperature::ThermalLevel;
use crate::view::MenuVals;
use objc2_app_kit::{NSAppearanceCustomization, NSVisualEffectView};

use crate::config::{self, Settings};
use crate::view::Alert;

const SCREEN_LOCKED: &str = "com.apple.screenIsLocked";
const SCREEN_UNLOCKED: &str = "com.apple.screenIsUnlocked";

/// 设置菜单里需要改勾选状态的项。
struct MenuRefs {
    styles: Vec<(u8, Retained<NSMenuItem>)>,
    langs: Vec<(u8, Retained<NSMenuItem>)>,
    looks: Vec<(u8, Retained<NSMenuItem>)>,
    cpu: Retained<NSMenuItem>,
    temp: Retained<NSMenuItem>,
    desktop: Retained<NSMenuItem>,
    edit: Retained<NSMenuItem>,
    refresh: Vec<(u8, Retained<NSMenuItem>)>,
    login: Retained<NSMenuItem>,
}

pub struct Ivars {
    runtime: Runtime,
    item: OnceCell<Retained<NSStatusItem>>,
    window: OnceCell<Retained<NSPanel>>,
    /// 面板打开期间的全局鼠标监视器（点面板外面就关闭）。
    monitor: RefCell<Option<Retained<AnyObject>>>,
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
    desktop_visible: Cell<bool>,
    editing: Cell<bool>,
    /// 热状态通知的观察者令牌，保活到进程结束。
    thermal_observer: OnceCell<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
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

        #[unsafe(method(toggleEditPosition:))]
        fn toggle_edit_position(&self, _sender: Option<&AnyObject>) {
            self.set_editing(!self.ivars().editing.get());
        }

        #[unsafe(method(toggleMenuCPU:))]
        fn toggle_menu_cpu(&self, _sender: Option<&AnyObject>) {
            let mut s = self.ivars().settings.get();
            s.menu.cpu = !s.menu.cpu;
            self.change_settings(s);
        }

        #[unsafe(method(toggleMenuTemp:))]
        fn toggle_menu_temp(&self, _sender: Option<&AnyObject>) {
            let mut s = self.ivars().settings.get();
            s.menu.temp = !s.menu.temp;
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

        #[unsafe(method(desktopOcclusionChanged:))]
        fn desktop_occlusion_changed(&self, _n: &NSNotification) {
            self.update_desktop_visibility();
        }

        #[unsafe(method(screensChanged:))]
        fn screens_changed(&self, _n: &NSNotification) {
            self.place_desktop(None);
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

/// 菜单栏文字：按当前风格分段设置字体和颜色（纯文字、固定宽度、不做动画）。告警时数字变琥珀/砖红，不发通知。
fn menu_title(
    style: Style,
    v: &MenuVals,
    alert: Alert,
    p: &theme::Palette,
) -> Retained<NSAttributedString> {
    use objc2_app_kit::NSForegroundColorAttributeName;
    use objc2_foundation::NSMutableAttributedString;
    let size = NSFont::menuBarFontOfSize(0.0).pointSize();
    // SAFETY: 读取 AppKit 导出的属性键常量。
    let (kf, kc): (&NSAttributedStringKey, &NSAttributedStringKey) =
        unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
    let lv = match alert {
        Alert::Normal => crate::insight::Level::Calm,
        Alert::Warn => crate::insight::Level::Warn,
        Alert::Critical => crate::insight::Level::Crit,
    };
    let out = NSMutableAttributedString::new();
    for seg in theme::menu_segments(style, v, lv, p) {
        let f = seg
            .named
            .and_then(|n| NSFont::fontWithName_size(&NSString::from_str(n), size + seg.size_delta))
            .unwrap_or_else(|| theme::font(seg.face, size + seg.size_delta, seg.weight));
        let attrs: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> = match seg.color {
            Some(t) => {
                let c = t.color();
                NSDictionary::from_slices(
                    &[kf, kc],
                    &[f.as_ref() as &AnyObject, c.as_ref() as &AnyObject],
                )
            }
            None => NSDictionary::from_slices(&[kf], &[f.as_ref() as &AnyObject]),
        };
        // SAFETY: 属性值类型与键匹配（NSFont、NSColor）。
        let part = unsafe {
            NSAttributedString::new_with_attributes(&NSString::from_str(&seg.text), &attrs)
        };
        out.appendAttributedString(&part);
    }
    Retained::into_super(out)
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
            anchor: Cell::new(NSRect::ZERO),
            panel: OnceCell::new(),
            menu: RefCell::new(None),
            title: RefCell::new((MenuVals::default(), Alert::Normal)),
            settings: Cell::new(config::load()),
            items: RefCell::new(None),
            desktop_window: OnceCell::new(),
            desktop_view: OnceCell::new(),
            desktop_effect: OnceCell::new(),
            desktop_visible: Cell::new(false),
            editing: Cell::new(false),
            thermal_observer: OnceCell::new(),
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
        menu.addItem(&style_head);
        menu.addItem(&lang_head);
        menu.addItem(&look_head);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let show = menu_item(mtm, t(l, Key::MenuShow), None, None);
        let sub = NSMenu::new(mtm);
        let cpu = menu_item(
            mtm,
            t(l, Key::MenuCpu),
            Some(sel!(toggleMenuCPU:)),
            Some(target),
        );
        let temp = menu_item(
            mtm,
            t(l, Key::MenuTemp),
            Some(sel!(toggleMenuTemp:)),
            Some(target),
        );
        sub.addItem(&cpu);
        sub.addItem(&temp);
        show.setSubmenu(Some(&sub));
        menu.addItem(&show);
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
        let opts: Vec<(u8, String)> = crate::scheduler::REFRESH_CHOICES
            .iter()
            .map(|s| (*s, tf(l, Key::SecondsFmt, &[&s.to_string()])))
            .collect();
        let (rf, refresh) = sub_choices(t(l, Key::Refresh), sel!(setRefresh:), &opts);
        menu.addItem(&rf);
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
            cpu,
            temp,
            desktop: desk,
            edit,
            refresh,
            login,
        });
        self.refresh_menu_state();
    }

    /// 菜单栏文字（按风格）和固定宽度。
    fn refresh_title(&self) {
        let mtm = self.mtm();
        let Some(item) = self.ivars().item.get() else {
            return;
        };
        let st = self.ivars().settings.get();
        item.setLength(menu_width(self.style(), st.menu));
        if let Some(button) = item.button(mtm) {
            let (v, a) = *self.ivars().title.borrow();
            let p = theme::palette_for(&button.effectiveAppearance());
            button.setAttributedTitle(&menu_title(
                self.style(),
                &MenuVals {
                    items: st.menu,
                    ..v
                },
                a,
                p,
            ));
        }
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
        let item =
            NSStatusBar::systemStatusBar().statusItemWithLength(menu_width(self.style(), st.menu));
        if let Some(button) = item.button(mtm) {
            // SAFETY: 目标是 self（由 APP 单例保活），动作方法已在上面定义。
            unsafe {
                button.setTarget(Some(self));
                button.setAction(Some(sel!(statusItemClicked:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        let _ = self.ivars().item.set(item);
        *self.ivars().title.borrow_mut() = (
            MenuVals {
                items: st.menu,
                ..MenuVals::default()
            },
            Alert::Normal,
        );
        self.refresh_title();
        self.ivars().runtime.set_menu_items(st.menu);
        self.ivars().runtime.set_refresh(st.refresh);
        crate::log::trace(&format!("settings loaded: {st:?}"));

        // 详情面板：毛玻璃底（跟随系统透明度）+ 当前风格的渲染视图。
        let view = PanelView::new(mtm, self.style());
        let effect = super::vibrant(mtm, view.bounds(), 16.0);
        effect.addSubview(&view);
        view.attach_underlay(&effect);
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
        window.setContentView(Some(&effect));
        let _ = self.ivars().window.set(window);
        let _ = self.ivars().panel.set(view);

        // 桌面窗口。
        let (dw, dv, de) = desktop::create(mtm, self.style());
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
        fn tick(n: u64, panel: bool, lang: Lang, items: format::MenuItems) {
            let s = crate::dash::jitter_snapshot(n);
            let up = UiUpdate {
                menu: Some((crate::view::menu_vals(&s, items), Alert::Normal)),
                panel: panel.then(|| Box::new(crate::dash::dash(&s, lang))),
                desktop: (!panel).then(|| crate::dash::desk(&s, lang)),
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
                    tick(n + 1, panel, lang, items)
                });
        }
        tick(0, panel, lang, items);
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
        if old.appearance != new.appearance {
            self.apply_appearance();
        }
        if old.lang != new.lang {
            rt.set_lang(self.lang());
            self.build_menu();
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
            if let (Some(w), Some(e), Some(v)) = (
                self.ivars().desktop_window.get(),
                self.ivars().desktop_effect.get(),
                self.ivars().desktop_view.get(),
            ) && let Some(size) = v.set_style(s)
            {
                desktop::resize(w, e, v, size);
                self.place_desktop(None);
            }
        }
        self.refresh_title();
        if old.refresh != new.refresh {
            rt.set_refresh(new.refresh);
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
        m.cpu.setState(on_off(s.menu.cpu));
        m.temp.setState(on_off(s.menu.temp));
        // 只剩一项时不能再关掉它。
        m.cpu.setEnabled(!(s.menu.cpu && !s.menu.temp));
        m.temp.setEnabled(!(s.menu.temp && !s.menu.cpu));
        m.desktop.setState(on_off(s.desktop));
        m.edit.setState(on_off(self.ivars().editing.get()));
        m.edit.setEnabled(s.desktop);
        for (secs, it) in &m.refresh {
            it.setState(on_off(*secs == s.refresh));
        }
        let login = crate::login::current();
        m.login.setState(on_off(login.is_some()));
        let l = self.lang();
        m.login.setTitle(&NSString::from_str(match login {
            Some(crate::login::Method::SmAppServicePending) => t(l, Key::LaunchPending),
            _ => t(l, Key::LaunchAtLogin),
        }));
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
            // 换了桌面空间：壁纸可能不同（材质方案 D）。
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
            self.close_panel()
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
                a.origin.x >= f.origin.x && a.origin.x < f.origin.x + f.size.width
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
    }

    fn remove_monitor(&self) {
        if let Some(m) = self.ivars().monitor.borrow_mut().take() {
            // SAFETY: m 是 addGlobalMonitor 返回的对象，只移除一次。
            unsafe { NSEvent::removeMonitor(&m) };
        }
    }

    fn close_panel(&self) {
        crate::log::trace("panel close requested");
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
        self.close_panel();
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

fn menu_width(style: Style, items: format::MenuItems) -> f64 {
    (menu_title(
        style,
        &theme::menu_widest(items),
        Alert::Normal,
        &theme::DARK,
    )
    .size()
    .width
        + 12.0)
        .ceil()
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

/// 进程条右端的“⋯”：弹出设置菜单。
pub(super) fn show_options_from_panel(view: &objc2_app_kit::NSView, at: NSPoint) {
    APP.with(|a| {
        if let Some(d) = a.get()
            && let Some(menu) = d.ivars().menu.borrow().clone()
        {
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
