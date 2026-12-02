//! 桌面窗口：无边框、透明背景、在壁纸之上桌面图标之下，所有桌面空间可见，默认不响应鼠标。
//! 内容视图是 NSVisualEffectView（跟随系统透明度），上面是当前风格的桌面渲染器。
//! 常驻可见，所以只在数值更新时做一次短过渡，没有循环动画；被遮挡时不重绘，见 app.rs 的遮挡通知处理。

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSBackingStoreType, NSColor, NSEvent, NSNormalWindowLevel, NSView,
    NSVisualEffectView, NSWindow, NSWindowCollectionBehavior, NSWindowLevel, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};

use super::ca::{self, Layer};
use super::theme::widget::Layout;
use super::theme::{self, Ctx, DeskRenderer, Style};
use crate::dash::DeskModel;
use crate::modules::Mods;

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
    style: Cell<Style>,
    renderer: RefCell<Box<dyn DeskRenderer>>,
    overlay: RefCell<Option<Layer>>,
    palette: Cell<&'static theme::Palette>,
    underlay: RefCell<Option<super::material::Underlay>>,
    layout: Cell<Layout>,
    mods: Cell<Mods>,
    /// 背景不透明度滑块（0–100）。
    bg: Cell<u8>,
    /// 静态内容的位图。
    backing: RefCell<super::Backing>,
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

        /// 不走 drawRect：静态内容画进自己的位图，交给后备图层当内容（D-052，见 ui::Backing）。
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            crate::log::trace("desktop draw");
            let Some(root) = self.root() else { return };
            let c = self.ctx(false);
            let b = self.bounds().size;
            self.ivars().backing.borrow_mut().render(&root, b.width, b.height, c.scale, || {
                self.ivars().renderer.borrow().draw(
                    &self.ivars().model.borrow(),
                    self.ivars().editing.get(),
                    &c,
                );
            });
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.ivars().palette.set(theme::palette_for(&self.effectiveAppearance()));
            self.rebuild_layers();
            self.redraw_all();
        }

        // 无障碍：整个视图是自绘的，旁白读不到里面的字。把它当成一段静态文字，内容是当前模型的文字版。
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessibility_element(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn accessibility_role(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str("AXStaticText"))
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn accessibility_label(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str(crate::i18n::t(
                self.ivars().model.borrow().lang,
                crate::i18n::Key::AppName,
            )))
        }

        #[unsafe(method_id(accessibilityValue))]
        fn accessibility_value(&self) -> Option<Retained<NSString>> {
            Some(NSString::from_str(&self.ivars().model.borrow().spoken()))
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
    pub fn new(mtm: MainThreadMarker, style: Style, layout: Layout, mods: Mods) -> Retained<Self> {
        let renderer = style.desk(layout, mods);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), renderer.size());
        let this = Self::alloc(mtm).set_ivars(Ivars {
            model: RefCell::new(DeskModel::default()),
            editing: Cell::new(false),
            style: Cell::new(style),
            renderer: RefCell::new(renderer),
            overlay: RefCell::new(None),
            palette: Cell::new(&theme::DARK),
            underlay: RefCell::new(None),
            layout: Cell::new(layout),
            mods: Cell::new(mods),
            bg: Cell::new(crate::config::OPACITY_DEFAULT),
            backing: RefCell::new(super::Backing::new()),
        });
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        if let Some(root) = v.root() {
            ca::set_rgba8(&root);
        }
        v.ivars()
            .palette
            .set(theme::palette_for(&v.effectiveAppearance()));
        v.rebuild_layers();
        v
    }

    /// 整张重画静态内容。
    fn redraw_all(&self) {
        self.ivars().backing.borrow_mut().mark_all();
        self.setNeedsDisplay(true);
    }

    fn root(&self) -> Option<Layer> {
        // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
        unsafe { msg_send![self, layer] }
    }

    fn ctx(&self, motion: bool) -> Ctx {
        Ctx {
            p: self.ivars().palette.get(),
            motion,
            scale: self.window().map_or(2.0, |w| w.backingScaleFactor()),
            mat: theme::material(true),
            opaque: theme::reduce_transparency(),
            bg: self.ivars().bg.get(),
        }
    }

    fn rebuild_layers(&self) {
        if let Some(o) = self.ivars().overlay.borrow_mut().take() {
            ca::remove(&o);
        }
        let Some(root) = self.root() else { return };
        let c = self.ctx(false);
        let Some(o) = super::flipped_overlay(&root, self.bounds(), c.scale) else {
            return;
        };
        self.ivars().renderer.borrow_mut().attach(&o, &c);
        *self.ivars().overlay.borrow_mut() = Some(o);
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, false);
    }

    pub fn size(&self) -> NSSize {
        self.ivars().renderer.borrow().size()
    }

    /// 换风格、排版或模块：丢掉旧渲染器和图层，换新的；返回新尺寸（窗口要跟着变）。
    pub fn configure(&self, s: Style, layout: Layout, mods: Mods) -> Option<NSSize> {
        let same = self.ivars().style.replace(s) == s;
        let same = self.ivars().layout.replace(layout) == layout && same;
        let same = self.ivars().mods.replace(mods) == mods && same;
        if same {
            return None;
        }
        *self.ivars().renderer.borrow_mut() = s.desk(layout, mods);
        let size = self.size();
        self.setFrameSize(size);
        self.rebuild_layers();
        self.redraw_all();
        Some(size)
    }

    /// 背景不透明度滑块：只重画静态底色。
    pub fn set_opacity(&self, v: u8) {
        if self.ivars().bg.replace(v) != v {
            self.redraw_all();
        }
    }

    pub fn set_palette(&self, p: &'static theme::Palette) {
        self.ivars().palette.set(p);
        self.rebuild_layers();
        self.redraw_all();
    }

    /// 换模型；`visible` 为 false（被遮挡）时只存不画，变为可见时由调用方整体重绘（`refresh_all`）。
    pub fn set_model(&self, m: DeskModel, visible: bool) {
        let old = self.ivars().model.replace(m);
        if !visible {
            return;
        }
        let motion = visible && super::panel::motion::desk_anim() && !super::panel::reduce_motion();
        let c = self.ctx(motion);
        let lang_changed = old.lang != self.ivars().model.borrow().lang;
        let rects = if lang_changed || super::full_redraw() {
            None
        } else {
            self.ivars()
                .renderer
                .borrow()
                .dirty(&old, &self.ivars().model.borrow())
        };
        match rects {
            Some(v) => {
                self.ivars().backing.borrow_mut().mark(v);
                self.setNeedsDisplay(true);
            }
            None => self.redraw_all(),
        }
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, motion);
    }

    /// 重新可见时：整体重绘，图层跟上最新数据。
    pub fn refresh_all(&self) {
        let c = self.ctx(false);
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, false);
        self.redraw_all();
    }

    /// 放进外层毛玻璃之后调用：建衬底（材质方案 D 的静态壁纸背景）。
    pub fn attach_underlay(&self, outer: &NSView) {
        *self.ivars().underlay.borrow_mut() =
            Some(super::material::Underlay::new(self.mtm(), outer, self));
    }

    /// 重算材质：D 方案在窗口位置、屏幕、桌面空间、壁纸可能变化时调用；失败（动态壁纸等）回退 A。
    pub fn refresh_material(&self, effect: &NSVisualEffectView) {
        let Some(w) = self.window() else { return };
        let mat = theme::material(true);
        let opaque = theme::reduce_transparency();
        let mut ok = false;
        if let Some(u) = self.ivars().underlay.borrow_mut().as_mut() {
            if mat == theme::Material::D && !opaque {
                if let Some(screen) = w.screen() {
                    ok = u.set_wallpaper(w.frame(), &screen);
                }
            } else {
                u.clear_wallpaper();
            }
        }
        super::material::outer_state(effect, mat, ok);
        crate::log::trace(&format!("desktop material {:?} wallpaper_ok={ok}", mat));
    }

    pub fn set_editing(&self, on: bool) {
        self.ivars().editing.set(on);
        self.redraw_all();
    }
}

/// 建窗口（尚未显示）：毛玻璃底 + 渲染视图。
pub fn create(
    mtm: MainThreadMarker,
    style: Style,
    layout: Layout,
    mods: Mods,
) -> (
    Retained<NSWindow>,
    Retained<DesktopView>,
    Retained<NSVisualEffectView>,
) {
    let view = DesktopView::new(mtm, style, layout, mods);
    let (content, effect) = super::backdrop(mtm, view.bounds(), 18.0);
    content.addSubview(&view);
    view.attach_underlay(&content);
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
    window.setContentView(Some(&content));
    set_editing(&window, &view, false);
    (window, view, effect)
}

/// 换风格/排版/模块后窗口跟着变大小（保持左上角不动；之后由调用方拉回屏幕内）。
pub fn resize(window: &NSWindow, effect: &NSVisualEffectView, view: &DesktopView, size: NSSize) {
    let f = window.frame();
    let top = f.origin.y + f.size.height;
    window.setFrame_display(
        NSRect::new(NSPoint::new(f.origin.x, top - size.height), size),
        true,
    );
    effect.setFrame(NSRect::new(NSPoint::new(0.0, 0.0), size));
    view.setFrameOrigin(NSPoint::new(0.0, 0.0));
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
