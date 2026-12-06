//! 详情面板的宿主视图：持有显示模型和当前风格的渲染器。静态内容在 drawRect 里由渲染器画（一个后备缓冲，RGBA8），
//! 会动的东西由渲染器放进 overlay 图层树。换风格时移除整棵旧图层树、丢掉旧渲染器，采集和调度不受影响。
//! 面板放在 NSVisualEffectView 上（跟随系统透明度，“降低透明度”时系统自动换成不透明）。

use std::cell::{Cell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize, NSString};

use super::ca::{self, Layer};
use super::theme::{self, Ctx, Hit, PanelRenderer, Style, Touch};
use crate::dash::{CardId, DashModel};

/// 测量用：MACMON_NO_FADE=1 关掉桌面窗口的数值过渡。
pub mod motion {
    use std::sync::OnceLock;
    fn env_off(name: &str) -> bool {
        std::env::var(name).is_ok_and(|v| v == "1")
    }
    pub fn desk_anim() -> bool {
        static V: OnceLock<bool> = OnceLock::new();
        *V.get_or_init(|| !env_off("MACMON_NO_FADE"))
    }
}

pub struct Ivars {
    model: RefCell<DashModel>,
    expanded: Cell<Option<CardId>>,
    basis: Cell<bool>,
    style: Cell<Style>,
    renderer: RefCell<Box<dyn PanelRenderer>>,
    overlay: RefCell<Option<Layer>>,
    touch: RefCell<Option<Touch>>,
    palette: Cell<&'static theme::Palette>,
    height: Cell<f64>,
    hover: Cell<Option<CardId>>,
    pressed: Cell<bool>,
    underlay: RefCell<Option<super::material::Underlay>>,
    /// 背景不透明度滑块（0–100）。
    bg: Cell<u8>,
    /// 静态内容的位图。
    backing: RefCell<super::Backing>,
    /// “保持亮屏”是否开着（动作条上那个按钮的状态）；换模型时写进模型。
    awake: Cell<bool>,
    /// 顶上的文字摘要画不画（设置）；换模型时写进模型。
    summary: Cell<bool>,
}

define_class!(
    // SAFETY: NSView 没有额外的子类化要求；PanelView 不实现 Drop。
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "MMPanelView"]
    #[ivars = Ivars]
    pub struct PanelView;

    impl PanelView {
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
            let Some(root) = self.root() else { return };
            let c = self.ctx();
            let b = self.bounds().size;
            self.ivars().backing.borrow_mut().render(&root, b.width, b.height, c.scale, || {
                let r = self.ivars().renderer.borrow();
                let m = self.ivars().model.borrow();
                r.draw(&m, self.ivars().expanded.get(), self.ivars().basis.get(), &c);
                theme::draw_actions(r.action_bar(), &m, &c);
            });
        }

        /// 面板不是 key window，第一次点击也要直接生效。
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let motion = !reduce_motion();
            // 底部动作条的按钮（三套风格共用）先判断。
            let bar = self.ivars().renderer.borrow().action_bar();
            if let Some((a, r)) = theme::hit_action(bar, p.x, p.y) {
                if let Some(t) = self.ivars().touch.borrow().as_ref() {
                    t.press(Some(r), motion);
                    self.ivars().pressed.set(true);
                }
                super::app::panel_action(a);
                return;
            }
            let hit = self.ivars().renderer.borrow().hit(p.x, p.y);
            let r = match hit {
                Hit::Card(id) => self.ivars().renderer.borrow().card_rect(id),
                _ => None,
            };
            if let Some(t) = self.ivars().touch.borrow().as_ref() {
                t.press(r, motion);
                self.ivars().pressed.set(r.is_some());
            }
            match hit {
                Hit::Options => super::app::show_options_from_panel(self, NSPoint::new(p.x - 120.0, p.y + 12.0)),
                Hit::Summary => {
                    self.ivars().basis.set(!self.ivars().basis.get());
                    self.relayout();
                }
                Hit::Card(id) => {
                    let cur = self.ivars().expanded.get();
                    self.ivars().expanded.set(if cur == Some(id) { None } else { Some(id) });
                    self.relayout();
                }
                Hit::None => {}
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, _e: &NSEvent) {
            if self.ivars().pressed.replace(false)
                && let Some(t) = self.ivars().touch.borrow().as_ref()
            {
                t.press(None, !reduce_motion());
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let id = match self.ivars().renderer.borrow().hit(p.x, p.y) {
                Hit::Card(id) => Some(id),
                _ => None,
            };
            self.set_hover(id);
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            self.set_hover(None);
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.ivars().palette.set(theme::palette_for(&self.effectiveAppearance()));
            self.rebuild_layers();
            self.sync_underlay();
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
    }
);

/// 系统“减少动态效果”。
pub fn reduce_motion() -> bool {
    let ws = NSWorkspace::sharedWorkspace();
    // SAFETY: NSWorkspace 的公开属性（macOS 10.12+），返回 BOOL。
    unsafe { msg_send![&*ws, accessibilityDisplayShouldReduceMotion] }
}

impl PanelView {
    pub fn new(mtm: MainThreadMarker, style: Style) -> Retained<Self> {
        let mut renderer = style.panel();
        let m = DashModel::default();
        let h = renderer.layout(&m, None, false);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(renderer.width(), h));
        let this = Self::alloc(mtm).set_ivars(Ivars {
            model: RefCell::new(m),
            expanded: Cell::new(None),
            basis: Cell::new(false),
            style: Cell::new(style),
            renderer: RefCell::new(renderer),
            overlay: RefCell::new(None),
            touch: RefCell::new(None),
            palette: Cell::new(&theme::DARK),
            height: Cell::new(h),
            bg: Cell::new(crate::config::OPACITY_DEFAULT),
            hover: Cell::new(None),
            pressed: Cell::new(false),
            underlay: RefCell::new(None),
            backing: RefCell::new(super::Backing::new()),
            awake: Cell::new(false),
            summary: Cell::new(true),
        });
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        if let Some(root) = v.root() {
            ca::set_rgba8(&root);
        }
        let opts = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: owner 是视图自己，跟踪区域随视图释放。
        let ta = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(
                NSTrackingArea::alloc(),
                frame,
                opts,
                Some(&v),
                None,
            )
        };
        v.addTrackingArea(&ta);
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

    fn scale(&self) -> f64 {
        self.window().map_or(2.0, |w| w.backingScaleFactor())
    }

    fn ctx(&self) -> Ctx {
        Ctx {
            p: self.ivars().palette.get(),
            motion: !reduce_motion() && self.window().is_some_and(|w| w.isVisible()),
            scale: self.scale(),
            mat: theme::material(false),
            opaque: theme::reduce_transparency(),
            bg: self.ivars().bg.get(),
        }
    }

    /// 移除旧图层树、按当前风格和外观重建。
    fn rebuild_layers(&self) {
        if let Some(o) = self.ivars().overlay.borrow_mut().take() {
            ca::remove(&o);
        }
        self.ivars().touch.borrow_mut().take();
        let Some(root) = self.root() else { return };
        let c = self.ctx();
        let Some(o) = super::flipped_overlay(&root, self.bounds(), c.scale) else {
            return;
        };
        self.ivars().renderer.borrow_mut().attach(&o, &c);
        if let Some(t) = Touch::new(&o, c.scale) {
            t.colors(c.p);
            *self.ivars().touch.borrow_mut() = Some(t);
        }
        *self.ivars().overlay.borrow_mut() = Some(o);
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, false);
    }

    /// 换风格：丢掉旧渲染器和它的图层，按新风格排版重画。
    pub fn set_style(&self, s: Style) {
        if self.ivars().style.replace(s) == s {
            return;
        }
        self.ivars().expanded.set(None);
        *self.ivars().renderer.borrow_mut() = s.panel();
        self.relayout_no_notify();
        self.rebuild_layers();
        self.redraw_all();
    }

    /// 放进外层毛玻璃之后调用：在自己下面建衬底（材质方案 B/C）。
    pub fn attach_underlay(&self, outer: &NSView) {
        let mtm = self.mtm();
        *self.ivars().underlay.borrow_mut() =
            Some(super::material::Underlay::new(mtm, outer, self));
        self.sync_underlay();
    }

    fn sync_underlay(&self) {
        let c = self.ctx();
        let rects = self.ivars().renderer.borrow().glass_rects();
        let h = self.ivars().height.get();
        if let Some(u) = self.ivars().underlay.borrow_mut().as_mut() {
            u.sync(&rects, c.mat, c.p, c.opaque, h);
        }
    }

    /// 换外观（预览用）。
    /// 背景不透明度滑块：只重画静态底色，图层（数字、动画部件）不动。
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

    /// 预览用：同时设展开的卡片和是否显示摘要依据。
    pub fn set_expanded_basis(&self, id: Option<CardId>, basis: bool) {
        self.ivars().basis.set(basis);
        self.set_expanded(id);
    }

    pub fn set_expanded(&self, id: Option<CardId>) {
        self.ivars().expanded.set(id);
        self.relayout_no_notify();
        let c = self.ctx();
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, false);
        self.redraw_all();
    }

    fn relayout_no_notify(&self) -> f64 {
        let h = {
            let m = self.ivars().model.borrow();
            self.ivars().renderer.borrow_mut().layout(
                &m,
                self.ivars().expanded.get(),
                self.ivars().basis.get(),
            )
        };
        let w = self.ivars().renderer.borrow().width();
        self.ivars().height.set(h);
        self.setFrameSize(NSSize::new(w, h));
        if let Some(o) = self.ivars().overlay.borrow().as_ref() {
            ca::no_actions(|| {
                ca::set_frame(o, NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(w, h)))
            });
        }
        self.sync_underlay();
        h
    }

    /// 展开/收起、依据开关：重新排版，窗口跟着变高（顶边不动）。
    fn relayout(&self) {
        self.relayout_no_notify();
        let c = self.ctx();
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, false);
        self.set_hover(None);
        self.redraw_all();
        super::app::panel_resized();
    }

    fn set_hover(&self, id: Option<CardId>) {
        if self.ivars().hover.replace(id) == id {
            return;
        }
        let at = id.and_then(|i| self.ivars().renderer.borrow().title_mark(i));
        if let Some(t) = self.ivars().touch.borrow().as_ref() {
            t.hover(at, !reduce_motion());
        }
    }

    /// 换模型；返回新高度（变了才需要调整面板窗口）。
    pub fn set_model(&self, mut m: DashModel) -> Option<f64> {
        m.awake = self.ivars().awake.get();
        m.summary = self.ivars().summary.get();
        let old_h = self.ivars().height.get();
        let old = self.ivars().model.replace(m);
        let lang_changed = old.lang != self.ivars().model.borrow().lang;
        let h = self.relayout_no_notify();
        let c = self.ctx();
        if (h - old_h).abs() > 0.1 || lang_changed {
            self.ivars()
                .renderer
                .borrow_mut()
                .sync(&self.ivars().model.borrow(), &c, false);
            self.redraw_all();
            return Some(h);
        }
        let rects = if super::full_redraw() {
            None
        } else {
            self.ivars()
                .renderer
                .borrow()
                .dirty(&old, &self.ivars().model.borrow())
        };
        match rects {
            Some(mut v) => {
                let new = self.ivars().model.borrow();
                if old.uptime != new.uptime || old.awake != new.awake {
                    v.push(self.ivars().renderer.borrow().action_bar());
                }
                drop(new);
                self.ivars().backing.borrow_mut().mark(v);
                self.setNeedsDisplay(true);
            }
            None => self.redraw_all(),
        }
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, c.motion);
        None
    }

    /// “保持亮屏”开关变了：动作条上的按钮换成对应的样子。
    pub fn set_awake(&self, on: bool) {
        if self.ivars().awake.replace(on) == on {
            return;
        }
        self.ivars().model.borrow_mut().awake = on;
        self.ivars()
            .backing
            .borrow_mut()
            .mark([self.ivars().renderer.borrow().action_bar()]);
        self.setNeedsDisplay(true);
    }

    /// 文字摘要的开关变了：重新排版（面板高度跟着变）。
    pub fn set_summary(&self, on: bool) {
        if self.ivars().summary.replace(on) == on {
            return;
        }
        self.ivars().model.borrow_mut().summary = on;
        if !on {
            self.ivars().basis.set(false);
        }
        self.relayout();
    }

    pub fn height(&self) -> f64 {
        self.ivars().height.get()
    }
    pub fn width(&self) -> f64 {
        self.ivars().renderer.borrow().width()
    }

    /// 面板刚显示：打开时的淡入 + 轻微缩放（220 ms），以及渲染器自己的一次性动画（摘要流式出现、星芒思考）。
    pub fn did_open(&self) {
        let motion = !reduce_motion();
        let c = Ctx {
            motion,
            ..self.ctx()
        };
        self.ivars()
            .renderer
            .borrow_mut()
            .sync(&self.ivars().model.borrow(), &c, false);
        if !motion {
            return;
        }
        if let Some(root) = self.root() {
            ca::animate(&root, "opacity", 0.0, 1.0, 0.22, "easeOut", false);
            open_scale(&root, self.bounds().size);
        }
        self.ivars()
            .renderer
            .borrow_mut()
            .opened(&self.ivars().model.borrow(), &c);
    }

    /// 面板关闭：停掉全部动画，收起展开的卡片和依据。
    pub fn did_close(&self) {
        self.ivars().renderer.borrow_mut().closed();
        if let Some(root) = self.root() {
            ca::remove_all_animations(&root);
        }
        self.ivars().hover.set(None);
        if let Some(t) = self.ivars().touch.borrow().as_ref() {
            t.hover(None, false);
            t.press(None, false);
        }
        if self.ivars().expanded.get().is_some() || self.ivars().basis.get() {
            self.ivars().expanded.set(None);
            self.ivars().basis.set(false);
            self.relayout_no_notify();
            let c = self.ctx();
            self.ivars()
                .renderer
                .borrow_mut()
                .sync(&self.ivars().model.borrow(), &c, false);
            self.redraw_all();
        }
    }
}

/// 打开时的 0.97 → 1 缩放，以面板顶边中点为不动点。
fn open_scale(root: &AnyObject, size: NSSize) {
    const S: f64 = 0.97;
    // SAFETY: anchorPoint / superlayer / contentsAreFlipped 是 CALayer 的公开接口。
    let (anchor, super_flipped): (NSPoint, bool) = unsafe {
        let a: NSPoint = msg_send![root, anchorPoint];
        let sup: Option<Retained<AnyObject>> = msg_send![root, superlayer];
        let f = sup.is_some_and(|s| {
            let f: bool = msg_send![&*s, contentsAreFlipped];
            f
        });
        (a, f)
    };
    let top_unit = if super_flipped { 0.0 } else { 1.0 };
    let tx = (0.5 - anchor.x) * size.width * (1.0 - S);
    let ty = (top_unit - anchor.y) * size.height * (1.0 - S);
    ca::animate(root, "transform.scale", S, 1.0, 0.22, "easeOut", false);
    ca::animate(
        root,
        "transform.translation.x",
        tx,
        0.0,
        0.22,
        "easeOut",
        false,
    );
    ca::animate(
        root,
        "transform.translation.y",
        ty,
        0.0,
        0.22,
        "easeOut",
        false,
    );
}
