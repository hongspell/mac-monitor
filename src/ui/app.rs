//! NSApplication（Accessory 策略）、菜单栏项、详情面板、菜单、系统事件。
//!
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
    NSApplication, NSApplicationActivationPolicy, NSApplicationDelegate, NSAttributedStringNSStringDrawing,
    NSButton, NSEventMask, NSEventModifierFlags, NSEventType, NSFont, NSFontAttributeName,
    NSBackingStoreType, NSEvent, NSFontWeightRegular, NSMenu, NSMenuItem, NSPanel, NSPopUpMenuWindowLevel, NSScreen,
    NSStatusBar, NSStatusItem, NSWindowCollectionBehavior, NSWindowStyleMask, NSWorkspace, NSWorkspaceDidWakeNotification,
    NSWorkspaceScreensDidSleepNotification, NSWorkspaceScreensDidWakeNotification,
    NSWorkspaceSessionDidBecomeActiveNotification, NSWorkspaceSessionDidResignActiveNotification,
    NSWorkspaceWillSleepNotification,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSAttributedStringKey, NSDictionary, NSDistributedNotificationCenter,
    NSNotification, NSNotificationName, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, ns_string,
};

use super::panel::{self, PanelView};
use crate::engine::{UiUpdate, pause};
use crate::format;
use crate::runtime::Runtime;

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
    }
);

// 主线程上的单例，供 `apply` 找到界面对象。
thread_local! {
    static APP: OnceCell<Retained<AppDelegate>> = const { OnceCell::new() };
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
        });
        // SAFETY: NSObject 的 init 签名正确。
        unsafe { msg_send![super(this), init] }
    }

    fn setup(&self) {
        let mtm = self.mtm();

        // 菜单：第 1 期只有“退出”。
        let menu = NSMenu::new(mtm);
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
            let initial = format::menu_title(None);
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

        self.observe_system_events();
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

/// 进入界面模式；不返回。`open_panel` 只供资源测量：启动后自动打开详情面板。
pub fn run(runtime_factory: impl FnOnce() -> Runtime, open_panel: bool) {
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
        let when = dispatch2::DispatchTime::try_from(std::time::Duration::from_secs(1));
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
