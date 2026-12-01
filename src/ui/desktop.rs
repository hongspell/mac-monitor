//! 桌面窗口：无边框、透明背景、在壁纸之上桌面图标之下，所有桌面空间可见，默认不响应鼠标。
//! 内容 6 行（CPU 带迷你曲线），半透明纯色圆角背景，没有毛玻璃和动画。
//! 被遮挡（occlusionState 不含 Visible）时不重绘，见 app.rs 的遮挡通知处理。

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBackingStoreType, NSBezierPath, NSColor, NSEvent, NSFont, NSFontAttributeName,
    NSFontWeightRegular, NSForegroundColorAttributeName, NSNormalWindowLevel, NSView, NSWindow,
    NSWindowCollectionBehavior, NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString,
};

use crate::view::DesktopModel;

pub const WIDTH: f64 = 250.0;
const PAD: f64 = 10.0;
const ROW: f64 = 18.0;
const ROWS: usize = 6;
pub const HEIGHT: f64 = PAD * 2.0 + ROW * ROWS as f64;
const VALUE_X: f64 = 48.0;
const SPARK_W: f64 = 90.0;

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
    model: RefCell<DesktopModel>,
    editing: Cell<bool>,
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
        fn draw_rect(&self, dirty: NSRect) {
            crate::log::trace("desktop draw");
            draw(&self.ivars().model.borrow(), self.ivars().editing.get(), dirty);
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
        let this = Self::alloc(mtm).set_ivars(Ivars { model: RefCell::new(DesktopModel::default()), editing: Cell::new(false) });
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// 换模型；只把内容变了的行标记为需要重绘。`visible` 为 false（被遮挡）时只存不画，
    /// 变为可见时由调用方整体重绘。
    pub fn set_model(&self, m: DesktopModel, visible: bool) {
        let rows = crate::view::desktop_dirty_rows(&self.ivars().model.borrow(), &m);
        *self.ivars().model.borrow_mut() = m;
        if visible {
            for i in rows {
                self.setNeedsDisplayInRect(row_rect(i));
            }
        }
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

// ---- 绘制 ----

/// 第 i 行占的区域（含上下余量，首末行延伸到边缘）。
fn row_rect(i: usize) -> NSRect {
    let top = if i == 0 { 0.0 } else { PAD + i as f64 * ROW };
    let bottom = if i + 1 >= ROWS { HEIGHT } else { PAD + (i + 1) as f64 * ROW };
    NSRect::new(NSPoint::new(0.0, top), NSSize::new(WIDTH, bottom - top))
}

fn intersects(a: NSRect, b: NSRect) -> bool {
    a.origin.x < b.origin.x + b.size.width
        && b.origin.x < a.origin.x + a.size.width
        && a.origin.y < b.origin.y + b.size.height
        && b.origin.y < a.origin.y + a.size.height
}

fn text(s: &str, font: &NSFont, color: &NSColor) -> Retained<NSAttributedString> {
    // SAFETY: 读取 AppKit 导出的属性键常量。
    let (kf, kc): (&NSAttributedStringKey, &NSAttributedStringKey) =
        unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
    let attrs: Retained<NSDictionary<NSAttributedStringKey, AnyObject>> =
        NSDictionary::from_slices(&[kf, kc], &[font.as_ref() as &AnyObject, color.as_ref() as &AnyObject]);
    // SAFETY: 属性字典的值类型与键匹配（NSFont、NSColor）。
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(s), &attrs) }
}

fn draw(m: &DesktopModel, editing: bool, dirty: NSRect) {
    let bounds = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, HEIGHT));
    let bg = NSColor::windowBackgroundColor().colorWithAlphaComponent(if editing { 0.85 } else { 0.55 });
    bg.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(bounds, 10.0, 10.0).fill();
    if editing {
        let r = NSRect::new(NSPoint::new(1.0, 1.0), NSSize::new(WIDTH - 2.0, HEIGHT - 2.0));
        let p = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, 9.0, 9.0);
        p.setLineWidth(2.0);
        let dash = [6.0f64, 4.0];
        // SAFETY: dash 数组长度为 2，与 count 一致，调用期间有效。
        unsafe { p.setLineDash_count_phase(dash.as_ptr().cast_mut().cast(), 2, 0.0) };
        NSColor::controlAccentColor().setStroke();
        p.stroke();
    }

    // 与面板用同样的字号和字重（11、13 常规），CoreText 只缓存一套字体。
    // SAFETY: 读取 AppKit 导出的字重常量。
    let regular = unsafe { NSFontWeightRegular };
    let name_font = NSFont::monospacedDigitSystemFontOfSize_weight(11.0, regular);
    let value_font = NSFont::monospacedDigitSystemFontOfSize_weight(13.0, regular);
    let second = NSColor::secondaryLabelColor();
    let label = NSColor::labelColor();
    for (i, (name, value)) in m.rows.iter().enumerate() {
        // 只排版落在重绘区域里的行（文字排版是绘制开销的大头）。
        if !intersects(row_rect(i), dirty) {
            continue;
        }
        let y = PAD + i as f64 * ROW;
        text(name, &name_font, &second).drawAtPoint(NSPoint::new(PAD, y + 1.0));
        text(value, &value_font, &label).drawAtPoint(NSPoint::new(PAD + VALUE_X, y - 1.0));
    }

    // CPU 行右侧的迷你曲线：最近 60 个点。
    if m.cpu_history.len() >= 2 && intersects(row_rect(0), dirty) {
        let x1 = WIDTH - PAD;
        let x0 = x1 - SPARK_W;
        let (top, h) = (PAD + 2.0, ROW - 5.0);
        let step = SPARK_W / (crate::store::HISTORY_LEN as f64 - 1.0);
        let start = x1 - step * (m.cpu_history.len() as f64 - 1.0);
        let path = NSBezierPath::bezierPath();
        for (i, v) in m.cpu_history.iter().enumerate() {
            let p = NSPoint::new(start.max(x0) + step * i as f64, top + h - h * f64::from(*v) / 100.0);
            if i == 0 { path.moveToPoint(p) } else { path.lineToPoint(p) }
        }
        path.setLineWidth(1.2);
        NSColor::controlAccentColor().setStroke();
        path.stroke();
    }
}
