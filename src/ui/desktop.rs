//! 桌面窗口：无边框、透明背景、在壁纸之上桌面图标之下，所有桌面空间可见，默认不响应鼠标。
//! 新版（docs/design/spec.md）：CPU 主数值 + 曲线，下面 4 格；半透明纯色圆角背景 + 静态渐变细描边；没有毛玻璃。
//! 只在数值更新时做一次 250 ms 淡化过渡（spec B1），没有循环动画；被遮挡时不重绘，见 app.rs 的遮挡通知处理。

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSBackingStoreType, NSColor, NSEvent, NSNormalWindowLevel, NSView, NSWindow, NSWindowCollectionBehavior,
    NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

use super::ca;
use super::live::Spark;
use super::dash_draw;
use super::theme::{self, Palette, size::*};
use crate::dash::{DeskModel, desk_dirty};

pub const WIDTH: f64 = DESK_W;
pub const HEIGHT: f64 = DESK_H;
/// 上半（CPU 和曲线）与下半（4 格）的分界。
const SPLIT: f64 = 72.0;
pub const VALUE_FADE_SECS: f64 = 0.25;

/// CGWindowLevelKey 里 kCGDesktopIconWindowLevelKey 的值。
const DESKTOP_ICON_LEVEL_KEY: i32 = 18;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGWindowLevelForKey(key: i32) -> i32;
}

/// 桌面图标层级减 1：在壁纸之上、桌面图标之下。
pub fn desktop_level() -> NSWindowLevel {
    // SAFETY: 纯查询函数，参数是有效的枚举值。
    let icons = unsafe { CGWindowLevelForKey(DESKTOP_ICON_LEVEL_KEY) };
    icons as NSWindowLevel - 1
}

pub struct Ivars {
    model: RefCell<DeskModel>,
    editing: Cell<bool>,
    palette: Cell<&'static Palette>,
    /// CPU 曲线（图层画，数据变了只换路径，不重绘内容视图）。
    spark: std::cell::OnceCell<Option<Spark>>,
}

define_class!(
    // SAFETY: NSView 没有额外的子类化要求；DesktopView 不实现 Drop。
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MMDesktopView"]
    #[ivars = Ivars]
    pub struct DesktopView;

    impl DesktopView {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            crate::log::trace("desktop draw");
            let f = theme::fonts();
            dash_draw::draw_desk(&self.ivars().model.borrow(), self.ivars().palette.get(), f, self.ivars().editing.get(), true);
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            let p = theme::palette_for(&self.effectiveAppearance());
            self.ivars().palette.set(p);
            if let Some(sp) = self.spark() {
                sp.set_colors(p);
            }
            self.setNeedsDisplay(true);
        }

        /// 编辑位置时，窗口不会成为前台（应用不激活），第一次点击也要能拖。
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            if self.ivars().editing.get()
                && let Some(w) = self.window()
            {
                w.performWindowDragWithEvent(e);
            }
        }
    }
);

impl DesktopView {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT));
        let this = Self::alloc(mtm).set_ivars(Ivars {
            model: RefCell::new(DeskModel::default()),
            editing: Cell::new(false),
            palette: Cell::new(&theme::DARK),
            spark: std::cell::OnceCell::new(),
        });
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
        let root: Option<Retained<AnyObject>> = unsafe { msg_send![&*v, layer] };
        if let Some(root) = root {
            super::ca::set_rgba8(&root);
        }
        v.ivars().palette.set(theme::palette_for(&v.effectiveAppearance()));
        v
    }

    /// 换模型；只把内容变了的半块标记为需要重绘。`visible` 为 false（被遮挡）时只存不画，
    /// 变为可见时由调用方整体重绘。
    fn spark(&self) -> Option<&Spark> {
        self.ivars()
            .spark
            .get_or_init(|| {
                // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
                let root: Option<Retained<AnyObject>> = unsafe { msg_send![self, layer] };
                let scale = self.window().map_or(2.0, |w| w.backingScaleFactor());
                let o = super::live::overlay(&root?, self.bounds(), scale)?;
                let sp = Spark::new(&o, scale, false)?;
                sp.set_colors(self.ivars().palette.get());
                // overlay 由 root 持有；Spark 持有它自己的图层。
                Some(sp)
            })
            .as_ref()
    }

    /// 换模型：曲线只换图层路径；数值和 4 格只重绘变了的那半块。`visible` 为 false（被遮挡）时只存不画，
    /// 变为可见时由调用方整体重绘（`refresh_all`）。
    pub fn set_model(&self, m: DeskModel, visible: bool) {
        let (top, hist, bottom) = desk_dirty(&self.ivars().model.borrow(), &m);
        *self.ivars().model.borrow_mut() = m;
        if !visible {
            return;
        }
        if hist && let Some(sp) = self.spark() {
            sp.set(dash_draw::DESK_SPARK, &self.ivars().model.borrow().history);
        }
        if !(top || bottom) {
            return;
        }
        if super::panel::motion::desk_fade() && !super::panel::reduce_motion() {
            // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
            let root: Option<Retained<AnyObject>> = unsafe { msg_send![self, layer] };
            if let Some(root) = root {
                ca::fade(&root, VALUE_FADE_SECS);
            }
        }
        if top {
            self.setNeedsDisplayInRect(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, SPLIT)));
        }
        if bottom {
            self.setNeedsDisplayInRect(NSRect::new(NSPoint::new(0.0, SPLIT), NSSize::new(WIDTH, HEIGHT - SPLIT)));
        }
    }

    /// 重新可见时：整体重绘 + 曲线跟上最新数据。
    pub fn refresh_all(&self) {
        if let Some(sp) = self.spark() {
            sp.set(dash_draw::DESK_SPARK, &self.ivars().model.borrow().history);
        }
        self.setNeedsDisplay(true);
    }

    pub fn set_editing(&self, on: bool) {
        self.ivars().editing.set(on);
        self.setNeedsDisplay(true);
    }
}

/// 建窗口（尚未显示）。
pub fn create(mtm: MainThreadMarker) -> (Retained<NSWindow>, Retained<DesktopView>) {
    let view = DesktopView::new(mtm);
    // SAFETY: 标准的 NSWindow 初始化。
    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            view.bounds(),
            NSWindowStyleMask::Borderless,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    // SAFETY: 我们自己持有窗口，关闭时不能让 AppKit 再释放一次。
    unsafe { window.setReleasedWhenClosed(false) };
    window.setOpaque(false);
    window.setBackgroundColor(Some(&NSColor::clearColor()));
    window.setHasShadow(false);
    window.setDepthLimit(objc2_app_kit::NSWindowDepth::TwentyfourBitRGB);
    window.setExcludedFromWindowsMenu(true);
    window.setCollectionBehavior(
        NSWindowCollectionBehavior::CanJoinAllSpaces
            | NSWindowCollectionBehavior::Stationary
            | NSWindowCollectionBehavior::IgnoresCycle,
    );
    window.setContentView(Some(&view));
    set_editing(&window, &view, false);
    (window, view)
}

/// 编辑位置：升到普通层级、接收鼠标、可拖动；关闭后钉回桌面层、不响应鼠标。
pub fn set_editing(window: &NSWindow, view: &DesktopView, on: bool) {
    if on {
        window.setLevel(NSNormalWindowLevel);
        window.setIgnoresMouseEvents(false);
        window.orderFrontRegardless();
    } else {
        window.setLevel(desktop_level());
        window.setIgnoresMouseEvents(true);
    }
    view.set_editing(on);
}

