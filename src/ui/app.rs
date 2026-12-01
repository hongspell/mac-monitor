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
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSApplicationDidChangeScreenParametersNotification,
    NSAttributedStringNSStringDrawing, NSBackingStoreType, NSButton, NSControlStateValueOff, NSControlStateValueOn,
    NSEvent, NSEventMask, NSEventModifierFlags, NSEventType, NSFont, NSFontAttributeName, NSFontWeightRegular, NSMenu,
    NSMenuItem, NSPanel, NSPopUpMenuWindowLevel, NSScreen, NSStatusBar, NSStatusItem, NSWindow,
    NSWindowCollectionBehavior, NSWindowDidChangeOcclusionStateNotification, NSWindowOcclusionState,
    NSWindowStyleMask, NSWorkspace, NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidSleepNotification,
    NSWorkspaceScreensDidWakeNotification, NSWorkspaceSessionDidBecomeActiveNotification,
    NSWorkspaceSessionDidResignActiveNotification, NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSAttributedStringKey, NSDictionary, NSDistributedNotificationCenter,
    NSNotification, NSNotificationCenter, NSNotificationName, NSObject, NSObjectProtocol, NSPoint, NSProcessInfo,
    NSProcessInfoThermalStateDidChangeNotification, NSRect, NSSize, NSString, NSUserDefaults, ns_string,
};

use super::desktop::{self, DesktopView};
use super::panel::{self, PanelView};
use crate::engine::{UiUpdate, pause};
use crate::format;
use crate::geometry::{self, Rect};
use crate::runtime::Runtime;
use crate::sampler::temperature::ThermalLevel;

const KEY_DESKTOP_X: &str = "DesktopWindowX";
const KEY_DESKTOP_Y: &str = "DesktopWindowY";

const SCREEN_LOCKED: &str = "com.apple.screenIsLocked";
const SCREEN_UNLOCKED: &str = "com.apple.screenIsUnlocked";

pub struct Ivars {
    runtime: Runtime,
    item: OnceCell<Retained<NSStatusItem>>,
    window: OnceCell<Retained<NSPanel>>,
    /// 面板打开期间的全局鼠标监视器（点面板外面就关闭）。
    monitor: RefCell<Option<Retained<AnyObject>>>,
    /// 面板打开时菜单栏项在屏幕上的位置；点它本身不算“点外面”。
    anchor: Cell<NSRect>,
    panel: OnceCell<Retained<PanelView>>,
    menu: OnceCell<Retained<NSMenu>>,
    options: OnceCell<Retained<NSButton>>,
    title: RefCell<String>,
    desktop_window: OnceCell<Retained<NSWindow>>,
    desktop_view: OnceCell<Retained<DesktopView>>,
    desktop_visible: Cell<bool>,
    edit_item: OnceCell<Retained<NSMenuItem>>,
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
            let secondary = ev.is_some_and(|e| {
                e.r#type() == NSEventType::RightMouseUp
                    || e.modifierFlags().contains(NSEventModifierFlags::Control)
            });
            if secondary { self.show_menu_from_item() } else { self.toggle_panel() }
        }

        #[unsafe(method(optionsClicked:))]
        fn options_clicked(&self, sender: Option<&AnyObject>) {
            let (Some(menu), Some(btn)) = (self.ivars().menu.get(), sender.and_then(|s| s.downcast_ref::<NSButton>()))
            else {
                return;
            };
            let b = btn.bounds();
            menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, b.size.height + 4.0), Some(btn));
        }

        #[unsafe(method(systemEvent:))]
        fn system_event(&self, n: &NSNotification) {
            self.on_system_event(&n.name().to_string());
        }

        #[unsafe(method(toggleEditPosition:))]
        fn toggle_edit_position(&self, _sender: Option<&AnyObject>) {
            self.set_editing(!self.ivars().editing.get());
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
    static MEASURE: Cell<bool> = const { Cell::new(false) };
}

fn menu_font() -> Retained<NSFont> {
    let size = NSFont::menuBarFontOfSize(0.0).pointSize();
    // SAFETY: 读取 AppKit 导出的字重常量。
    NSFont::monospacedDigitSystemFontOfSize_weight(size, unsafe { NSFontWeightRegular })
}

fn menu_title(s: &str) -> Retained<NSAttributedString> {
    // SAFETY: 读取 AppKit 导出的属性键常量。
    let k: &NSAttributedStringKey = unsafe { NSFontAttributeName };
    let font = menu_font();
    let attrs: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> =
        NSDictionary::from_slices(&[k], &[font.as_ref() as &AnyObject]);
    // SAFETY: 属性值类型是 NSFont，与键匹配。
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(s), &attrs) }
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
            menu: OnceCell::new(),
            options: OnceCell::new(),
            title: RefCell::new(String::new()),
            desktop_window: OnceCell::new(),
            desktop_view: OnceCell::new(),
            desktop_visible: Cell::new(false),
            edit_item: OnceCell::new(),
            editing: Cell::new(false),
            thermal_observer: OnceCell::new(),
        });
        // SAFETY: NSObject 的 init 签名正确。
        unsafe { msg_send![super(this), init] }
    }

    fn setup(&self) {
        let mtm = self.mtm();

        // 菜单：编辑桌面窗口位置、退出（其余设置第 3 期加）。
        let menu = NSMenu::new(mtm);
        // SAFETY: 动作方法已在上面定义；目标由 APP 单例保活。
        let edit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                ns_string!("编辑桌面窗口位置"),
                Some(sel!(toggleEditPosition:)),
                ns_string!(""),
            )
        };
        // SAFETY: 目标由 APP 单例保活到进程结束。
        unsafe { edit.setTarget(Some(self)) };
        menu.addItem(&edit);
        menu.addItem(&NSMenuItem::separatorItem(mtm));
        let _ = self.ivars().edit_item.set(edit);
        // SAFETY: terminate: 由 NSApplication 实现，目标为 nil 时沿响应链找到它。
        let quit = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                ns_string!("退出 mac-monitor"),
                Some(sel!(terminate:)),
                ns_string!("q"),
            )
        };
        menu.addItem(&quit);
        let _ = self.ivars().menu.set(menu);

        // 菜单栏项：宽度按最宽文本固定，之后不再改变。
        let width = (menu_title(format::MENU_TITLE_WIDEST).size().width + 12.0).ceil();
        let item = NSStatusBar::systemStatusBar().statusItemWithLength(width);
        if let Some(button) = item.button(mtm) {
            let initial = format::menu_title(None, None);
            button.setAttributedTitle(&menu_title(&initial));
            *self.ivars().title.borrow_mut() = initial;
            // SAFETY: 目标是 self（由 APP 单例保活），动作方法已在上面定义。
            unsafe {
                button.setTarget(Some(self));
                button.setAction(Some(sel!(statusItemClicked:)));
            }
            button.sendActionOn(NSEventMask::LeftMouseUp | NSEventMask::RightMouseUp);
        }
        let _ = self.ivars().item.set(item);

        // 详情面板。
        let view = PanelView::new(mtm);
        // SAFETY: 动作方法已定义；目标由 APP 单例保活。
        let options = unsafe {
            NSButton::buttonWithTitle_target_action(ns_string!("选项…"), Some(self), Some(sel!(optionsClicked:)), mtm)
        };
        options.setBordered(false);
        options.sizeToFit();
        view.addSubview(&options);
        self.place_options_button(&options, view.bounds().size.height);
        let _ = self.ivars().options.set(options);
        let window = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(mtm),
            view.bounds(),
            NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel,
            NSBackingStoreType::Buffered,
            true,
        );
        // SAFETY: 我们自己持有窗口，关闭时不能让 AppKit 再释放一次。
        unsafe { window.setReleasedWhenClosed(false) };
        window.setOpaque(false);
        window.setBackgroundColor(Some(&objc2_app_kit::NSColor::clearColor()));
        window.setHasShadow(true);
        // 8 位色深的后备缓冲：默认在本机是 16 位浮点，面板每块缓冲约 6.7 MB，重绘时两块交替，峰值超 30 MB（D-026）。
        window.setDepthLimit(objc2_app_kit::NSWindowDepth::TwentyfourBitRGB);
        window.setLevel(NSPopUpMenuWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::MoveToActiveSpace
                | NSWindowCollectionBehavior::Transient
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
        window.setContentView(Some(&view));
        let _ = self.ivars().window.set(window);
        let _ = self.ivars().panel.set(view);

        // 桌面窗口。
        let (dw, dv) = desktop::create(mtm);
        let _ = self.ivars().desktop_window.set(dw);
        let _ = self.ivars().desktop_view.set(dv);
        self.place_desktop(saved_origin());
        if let Some(w) = self.ivars().desktop_window.get() {
            w.orderFrontRegardless();
        }

        self.observe_system_events();
        self.update_desktop_visibility();
        // 启动时已经锁屏：锁屏通知早就发过了，这里补一次暂停。
        // 测量模式（--ui-open-panel / --ui-desktop-visible / --ui-all）不做这个检查，锁屏时也能测出“正常运行”的开销。
        if !MEASURE.with(|m| m.get()) && crate::ffi::session::screen_locked() {
            crate::log::trace("launched while screen locked");
            self.ivars().runtime.set_paused(pause::LOCKED, true);
        }
    }

    /// 桌面窗口位置：给了 `origin` 就用它，否则保持当前位置；最后拉回屏幕可见区内。
    fn place_desktop(&self, origin: Option<(f64, f64)>) {
        let mtm = self.mtm();
        let Some(w) = self.ivars().desktop_window.get() else { return };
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
    }

    fn set_editing(&self, on: bool) {
        let (Some(w), Some(v)) = (self.ivars().desktop_window.get(), self.ivars().desktop_view.get()) else { return };
        self.ivars().editing.set(on);
        desktop::set_editing(w, v, on);
        if let Some(item) = self.ivars().edit_item.get() {
            item.setState(if on { NSControlStateValueOn } else { NSControlStateValueOff });
        }
        if !on {
            self.place_desktop(None);
            let o = w.frame().origin;
            save_origin(o.x, o.y);
        }
    }

    /// 遮挡状态变化：通知引擎启停桌面窗口专用的采集；重新可见时补画一次。
    fn update_desktop_visibility(&self) {
        let Some(w) = self.ivars().desktop_window.get() else { return };
        let visible = FORCE_DESKTOP_VISIBLE.with(|f| f.get())
            || (w.isVisible() && w.occlusionState().contains(NSWindowOcclusionState::Visible));
        if visible == self.ivars().desktop_visible.get() {
            return;
        }
        self.ivars().desktop_visible.set(visible);
        crate::log::trace(&format!("desktop visible = {visible}"));
        if visible && let Some(v) = self.ivars().desktop_view.get() {
            v.setNeedsDisplay(true);
        }
        self.ivars().runtime.set_desktop_visible(visible);
    }

    fn place_options_button(&self, b: &NSButton, panel_h: f64) {
        let size = b.frame().size;
        b.setFrame(NSRect::new(
            NSPoint::new(panel::WIDTH - 14.0 - size.width, panel_h - 8.0 - size.height),
            size,
        ));
    }

    fn observe_system_events(&self) {
        let ws = NSWorkspace::sharedWorkspace().notificationCenter();
        // SAFETY: 读取 AppKit 导出的通知名常量。
        let names: [&NSNotificationName; 6] = unsafe {
            [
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
        if self.panel_shown() { self.close_panel() } else { self.open_panel() }
    }

    /// 菜单栏项在屏幕上的矩形；取不到时退回鼠标位置。
    fn anchor_rect(&self) -> NSRect {
        let mtm = self.mtm();
        let from_button = self.ivars().item.get().and_then(|i| i.button(mtm)).and_then(|b| {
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
        let (Some(w), Some(view)) = (self.ivars().window.get(), self.ivars().panel.get()) else { return };
        let a = self.ivars().anchor.get();
        let size = view.bounds().size;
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
            x = x.clamp(v.origin.x + 4.0, (v.origin.x + v.size.width - size.width - 4.0).max(v.origin.x));
            top = top.min(v.origin.y + v.size.height);
        }
        w.setFrame_display(NSRect::new(NSPoint::new(x, top - size.height), size), true);
    }

    fn open_panel(&self) {
        let Some(w) = self.ivars().window.get() else { return };
        self.ivars().runtime.set_panel_open(true);
        self.ivars().anchor.set(self.anchor_rect());
        self.position_panel();
        w.orderFrontRegardless();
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
        self.remove_monitor();
        if let Some(w) = self.ivars().window.get()
            && w.isVisible()
        {
            w.orderOut(None);
            self.ivars().runtime.set_panel_open(false);
        }
    }

    fn show_menu_from_item(&self) {
        let mtm = self.mtm();
        let (Some(item), Some(menu)) = (self.ivars().item.get(), self.ivars().menu.get()) else { return };
        self.close_panel();
        // 临时挂上菜单并模拟点击，系统负责定位；关闭后摘掉，左键仍然打开面板。
        item.setMenu(Some(menu));
        if let Some(button) = item.button(mtm) {
            // SAFETY: 标准 NSControl 方法。
            unsafe { button.performClick(None) };
        }
        item.setMenu(None);
    }

    fn apply(&self, up: UiUpdate) {
        let mtm = self.mtm();
        if let Some(t) = up.menu
            && *self.ivars().title.borrow() != t
            && let Some(button) = self.ivars().item.get().and_then(|i| i.button(mtm))
        {
            button.setAttributedTitle(&menu_title(&t));
            *self.ivars().title.borrow_mut() = t;
        }
        if let (Some(d), Some(v)) = (up.desktop, self.ivars().desktop_view.get()) {
            v.set_model(d, self.ivars().desktop_visible.get());
        }
        if let (Some(m), Some(view)) = (up.panel, self.ivars().panel.get())
            && let Some(h) = view.set_model(m) {
                // 选项按钮固定在右下角；高度变了，窗口重新定位（顶边不动）。
                if let Some(b) = self.ivars().options.get() {
                    self.place_options_button(b, h);
                }
                if self.panel_shown() {
                    self.position_panel();
                }
            }
    }
}

fn saved_origin() -> Option<(f64, f64)> {
    let d = NSUserDefaults::standardUserDefaults();
    let (kx, ky) = (NSString::from_str(KEY_DESKTOP_X), NSString::from_str(KEY_DESKTOP_Y));
    if d.objectForKey(&kx).is_none() || d.objectForKey(&ky).is_none() {
        return None;
    }
    let (x, y) = (d.doubleForKey(&kx), d.doubleForKey(&ky));
    (x.is_finite() && y.is_finite()).then_some((x, y))
}

fn save_origin(x: f64, y: f64) {
    let d = NSUserDefaults::standardUserDefaults();
    d.setDouble_forKey(x, &NSString::from_str(KEY_DESKTOP_X));
    d.setDouble_forKey(y, &NSString::from_str(KEY_DESKTOP_Y));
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
pub fn run(runtime_factory: impl FnOnce() -> Runtime, open_panel: bool, force_desktop: bool) {
    FORCE_DESKTOP_VISIBLE.with(|f| f.set(force_desktop));
    MEASURE.with(|m| m.set(open_panel || force_desktop));
    let Some(mtm) = MainThreadMarker::new() else {
        eprintln!("界面必须在主线程启动");
        return;
    };
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
    let delegate = AppDelegate::new(mtm, runtime_factory());
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    APP.with(|a| {
        let _ = a.set(delegate);
    });
    if open_panel {
        // MACMON_PANEL_DELAY（秒）：测量时让启动阶段先过去再打开面板，默认 1 秒。
        let delay = std::env::var("MACMON_PANEL_DELAY").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(1);
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(delay));
        let _ = dispatch2::DispatchQueue::main().after(when.unwrap_or(dispatch2::DispatchTime::NOW), || {
            APP.with(|a| {
                if let Some(d) = a.get() {
                    d.toggle_panel();
                }
            });
        });
    }
    app.run();
}
