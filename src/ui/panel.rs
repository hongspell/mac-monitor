//! 详情面板的内容视图（新版，docs/design/spec.md）。
//! - 静态内容：一个自绘视图（一个后备缓冲），按卡片局部重绘（沿用 D-025/D-026 的做法）。
//! - 会动的东西放在无后备缓冲的图层里（live.rs）：CPU 和网络曲线、环形仪表的弧、细条填充、摘要卡呼吸光晕、悬停高亮。
//! - 数值更新：只重绘变了的卡片（文字直接换）；环和细条由图层做 0.4 秒过渡（spec A4/A5）。
//! - 系统“减少动态效果”打开时一律不加动画。

use std::cell::{Cell, OnceCell, RefCell};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAppearanceCustomization, NSEvent, NSTrackingArea, NSTrackingAreaOptions, NSView, NSWorkspace,
};
use objc2_foundation::{MainThreadMarker, NSPoint, NSRect, NSSize};

use super::ca::{self, Layer};
use super::live::{Bar, Ring, Spark};
use super::dash_draw::{self, Layout, rect};
use super::theme::{self, Palette, size::*};
use crate::dash::{CardId, DashModel, Viz, dirty};

/// 动效开关（实测后决定保留哪些，见 decisions.md D-036）。
/// 面板内容图层的交叉淡化（spec A3/A8）实测让峰值超过 30 MB，已去掉；数值过渡改由环和细条的图层动画承担（A4/A5）。
/// 测量用环境变量：MACMON_NO_FADE=1 关掉桌面窗口的数值淡化（B1），MACMON_NO_BREATHE=1 关掉呼吸光晕（A7）。
pub mod motion {
    use std::sync::OnceLock;

    fn env_off(name: &str) -> bool {
        std::env::var(name).is_ok_and(|v| v == "1")
    }
    /// B1 桌面窗口数值更新的交叉淡化。
    pub fn desk_fade() -> bool {
        static V: OnceLock<bool> = OnceLock::new();
        *V.get_or_init(|| !env_off("MACMON_NO_FADE"))
    }
    /// A7 摘要卡呼吸光晕。
    pub fn breathe() -> bool {
        static V: OnceLock<bool> = OnceLock::new();
        *V.get_or_init(|| !env_off("MACMON_NO_BREATHE"))
    }
    pub const BREATHE_HALF_SECS: f64 = 3.0;
}

struct Layers {
    overlay: Layer,
    cpu_spark: Spark,
    /// 6 张小卡片各自的图形（按 Viz：0、1 环形，2 曲线，3–5 细条）。
    rings: [Option<Ring>; 6],
    bars: [Option<Bar>; 6],
    net_spark: Spark,
    glow: Layer,
    hover: Layer,
}

pub struct Ivars {
    model: RefCell<DashModel>,
    layout: Cell<Layout>,
    expanded: Cell<Option<CardId>>,
    hover: Cell<Option<CardId>>,
    palette: Cell<&'static Palette>,
    layers: OnceCell<Option<Layers>>,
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

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _dirty: NSRect) {
            let f = theme::fonts();
            let p = self.ivars().palette.get();
            dash_draw::draw_panel(&self.ivars().model.borrow(), p, f, self.ivars().expanded.get(), true);
        }

        /// 面板不是 key window，第一次点击也要直接生效。
        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _e: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let l = self.ivars().layout.get();
            if inside(&l.options, p) {
                super::app::show_options_from_panel(self, NSPoint::new(l.options.origin.x, l.options.origin.y + l.options.size.height));
                return;
            }
            if let Some(id) = dash_draw::hit(&l, p.x, p.y) {
                let cur = self.ivars().expanded.get();
                self.set_expanded(if cur == Some(id) { None } else { Some(id) });
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let l = self.ivars().layout.get();
            self.set_hover(dash_draw::hit(&l, p.x, p.y));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _e: &NSEvent) {
            self.set_hover(None);
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.apply_appearance();
        }
    }
);

fn inside(r: &NSRect, p: NSPoint) -> bool {
    p.x >= r.origin.x && p.x < r.origin.x + r.size.width && p.y >= r.origin.y && p.y < r.origin.y + r.size.height
}

/// 系统“减少动态效果”。
pub fn reduce_motion() -> bool {
    let ws = NSWorkspace::sharedWorkspace();
    // SAFETY: NSWorkspace 的公开属性（macOS 10.12+），返回 BOOL。
    unsafe { msg_send![&*ws, accessibilityDisplayShouldReduceMotion] }
}

impl PanelView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let m = DashModel::default();
        let l = dash_draw::layout(&m, None);
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(PANEL_W, l.h));
        let this = Self::alloc(mtm).set_ivars(Ivars {
            model: RefCell::new(m),
            layout: Cell::new(l),
            expanded: Cell::new(None),
            hover: Cell::new(None),
            palette: Cell::new(&theme::DARK),
            layers: OnceCell::new(),
        });
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        let v: Retained<Self> = unsafe { msg_send![super(this), initWithFrame: frame] };
        v.setWantsLayer(true);
        // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
        let root: Option<Retained<AnyObject>> = unsafe { msg_send![&*v, layer] };
        if let Some(root) = root {
            super::ca::set_rgba8(&root);
        }
        // 悬停：只在面板可见时有鼠标移动事件（InVisibleRect 跟随视图大小）。
        let opts = NSTrackingAreaOptions::MouseMoved
            | NSTrackingAreaOptions::MouseEnteredAndExited
            | NSTrackingAreaOptions::ActiveAlways
            | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: owner 是视图自己，跟踪区域随视图释放。
        let ta = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), frame, opts, Some(&v), None)
        };
        v.addTrackingArea(&ta);
        v.apply_appearance();
        v
    }

    fn view_layer(&self) -> Option<Layer> {
        // SAFETY: 层支持的视图，layer 属性返回它的后备图层。
        unsafe { msg_send![self, layer] }
    }

    fn scale(&self) -> f64 {
        self.window().map_or(2.0, |w| w.backingScaleFactor())
    }

    /// 第一次需要时建图层（视图已有后备图层之后）。
    fn layers(&self) -> Option<&Layers> {
        self.ivars()
            .layers
            .get_or_init(|| {
                let root = self.view_layer()?;
                let s = self.scale();
                let overlay = super::live::overlay(&root, self.bounds(), s)?;
                let hover = ca::plain(s)?;
                ca::set_corner_radius(&hover, R_CARD);
                ca::set_opacity(&hover, 0.0);
                ca::add(&overlay, &hover);
                let glow = ca::gradient(s)?;
                ca::set_corner_radius(&glow, R_CARD);
                ca::set_masks_to_bounds(&glow, true);
                ca::set_opacity(&glow, 0.0);
                ca::add(&overlay, &glow);
                let cpu_spark = Spark::new(&overlay, s, true)?;
                let net_spark = Spark::new(&overlay, s, true)?;
                let rings = std::array::from_fn(|i| if i < 2 { Ring::new(&overlay, s) } else { None });
                let bars = std::array::from_fn(|i| if i >= 3 { Bar::new(&overlay, s) } else { None });
                Some(Layers { overlay, cpu_spark, rings, bars, net_spark, glow, hover })
            })
            .as_ref()
    }

    /// 按当前外观设置色板和图层颜色，整体重绘。
    fn apply_appearance(&self) {
        let p = theme::palette_for(&self.effectiveAppearance());
        self.ivars().palette.set(p);
        if let Some(ly) = self.layers() {
            ly.cpu_spark.set_colors(p);
            ly.net_spark.set_colors(p);
            for r in ly.rings.iter().flatten() {
                r.recolor(p);
            }
            for b in ly.bars.iter().flatten() {
                b.recolor(p);
            }
            ca::no_actions(|| {
                ca::set_gradient(
                    &ly.glow,
                    &[&p.cyan.alpha(if p.dark { 0.30 } else { 0.20 }).color(), &p.cyan.alpha(0.0).color()],
                    (0.12, 0.5),
                    (0.75, 1.6),
                    true,
                );
                let hv = if p.dark { theme::Tok(0xFFFFFF, 0.035) } else { theme::Tok(0x0F172A, 0.03) };
                ca::set_background(&ly.hover, &hv.color());
            });
        }
        self.setNeedsDisplay(true);
    }

    /// 根据布局摆放图层（布局变了、外观变了时）。
    fn place_layers(&self) {
        let l = self.ivars().layout.get();
        let p = self.ivars().palette.get();
        let Some(ly) = self.layers() else { return };
        ca::no_actions(|| {
            ca::set_frame(&ly.overlay, rect(0.0, 0.0, PANEL_W, l.h));
            ca::set_frame(&ly.glow, l.summary);
        });
        for (i, r) in ly.rings.iter().enumerate() {
            if let Some(r) = r {
                r.place(dash_draw::tile_ring_rect(l.tiles[i]), RING_W, p);
            }
        }
        for (i, b) in ly.bars.iter().enumerate() {
            if let Some(b) = b {
                b.place(dash_draw::tile_bar_rect(l.tiles[i]));
            }
        }
        self.sync_values(false);
    }

    /// 把数据放进图层：曲线直接换路径；环和细条按 `animate` 做 0.4 秒过渡（spec A4/A5）。
    fn sync_values(&self, animate: bool) {
        let l = self.ivars().layout.get();
        let p = self.ivars().palette.get();
        let m = self.ivars().model.borrow();
        let Some(ly) = self.layers() else { return };
        ly.cpu_spark.set(l.cpu_spark, &m.cpu.history);
        let animate = animate && !reduce_motion();
        for (i, c) in m.cards.iter().enumerate() {
            let lv = p.level(c.level);
            match &c.viz {
                Viz::Ring(f) => {
                    if let Some(r) = &ly.rings[i] {
                        r.set(*f, lv, p, animate);
                    }
                }
                Viz::Bar(f) => {
                    if let Some(b) = &ly.bars[i] {
                        b.set(*f, lv, p, animate);
                    }
                }
                Viz::Spark(h) => ly.net_spark.set(dash_draw::tile_spark_rect(l.tiles[i]), h),
                Viz::None => {}
            }
        }
    }

    /// 换模型；返回新高度（变了才需要调整面板窗口大小）。
    pub fn set_model(&self, m: DashModel) -> Option<f64> {
        let d = dirty(&self.ivars().model.borrow(), &m);
        let ex = self.ivars().expanded.get();
        let old = self.ivars().layout.get();
        let l = dash_draw::layout(&m, ex);
        *self.ivars().model.borrow_mut() = m;
        self.ivars().layout.set(l);
        if old != l {
            self.place_layers();
        } else if d.cpu_history || d.tiles.iter().any(|t| *t) {
            self.sync_values(self.window().is_some_and(|w| w.isVisible()));
        }
        if old != l {
            self.setFrameSize(NSSize::new(PANEL_W, l.h));
            self.setNeedsDisplay(true);
            return Some(l.h);
        }
        if !d.any_content() {
            return None;
        }
        let mut rects: Vec<NSRect> = Vec::new();
        if d.summary {
            rects.push(l.summary);
        }
        if d.cpu {
            rects.push(l.cpu);
        }
        for (i, t) in d.tiles.iter().enumerate() {
            if *t {
                rects.push(l.tiles[i]);
                if let Some((di, r)) = l.detail
                    && di == i
                {
                    rects.push(r);
                }
            }
        }
        if d.procs {
            rects.push(l.footer);
        }
        for r in rects {
            self.setNeedsDisplayInRect(r);
        }
        None
    }

    fn set_expanded(&self, id: Option<CardId>) {
        self.ivars().expanded.set(id);
        let l = dash_draw::layout(&self.ivars().model.borrow(), id);
        self.ivars().layout.set(l);
        self.set_hover(None);
        self.setFrameSize(NSSize::new(PANEL_W, l.h));
        self.place_layers();
        self.setNeedsDisplay(true);
        super::app::panel_resized();
    }

    fn set_hover(&self, id: Option<CardId>) {
        if self.ivars().hover.replace(id) == id {
            return;
        }
        let Some(ly) = self.layers() else { return };
        let l = self.ivars().layout.get();
        let r = match id {
            Some(CardId::Cpu) => Some(l.cpu),
            Some(CardId::Procs) => Some(l.footer),
            Some(other) => (0..6).find(|i| dash_draw::tile_id(*i) == other).map(|i| l.tiles[i]),
            None => None,
        };
        if let Some(r) = r {
            ca::no_actions(|| ca::set_frame(&ly.hover, r));
        }
        if reduce_motion() {
            ca::no_actions(|| ca::set_opacity(&ly.hover, if r.is_some() { 1.0 } else { 0.0 }));
        } else {
            ca::set_opacity(&ly.hover, if r.is_some() { 1.0 } else { 0.0 });
        }
    }

    /// 面板刚显示：A1 打开动画、A6 曲线描出来、A7 呼吸光晕。
    pub fn did_open(&self) {
        self.place_layers();
        let Some(ly) = self.layers() else { return };
        let motion_ok = !reduce_motion();
        ca::no_actions(|| ca::set_opacity(&ly.glow, if motion_ok { 0.35 } else { 0.6 }));
        if !motion_ok {
            return;
        }
        if let Some(root) = self.view_layer() {
            ca::animate(&root, "opacity", 0.0, 1.0, 0.22, "easeOut", false);
            open_scale(&root, self.bounds().size);
        }
        ly.cpu_spark.draw_on();
        if motion::breathe() {
            ca::animate(&ly.glow, "opacity", 0.35, 0.8, motion::BREATHE_HALF_SECS, "easeInEaseOut", true);
        }
    }

    /// 面板关闭：停掉全部动画，收起展开的卡片（下次打开是折叠状态）。
    pub fn did_close(&self) {
        if let Some(ly) = self.layers() {
            ly.cpu_spark.stop();
            for l in [&ly.glow, &ly.hover] {
                ca::remove_all_animations(l);
            }
            ca::no_actions(|| ca::set_opacity(&ly.hover, 0.0));
        }
        if let Some(root) = self.view_layer() {
            ca::remove_all_animations(&root);
        }
        self.ivars().hover.set(None);
        if self.ivars().expanded.get().is_some() {
            self.ivars().expanded.set(None);
            let l = dash_draw::layout(&self.ivars().model.borrow(), None);
            self.ivars().layout.set(l);
            self.setFrameSize(NSSize::new(PANEL_W, l.h));
            self.place_layers();
            self.setNeedsDisplay(true);
        }
    }

    pub fn height(&self) -> f64 {
        self.ivars().layout.get().h
    }
}

/// A1 的轻微缩放（0.97 → 1），以面板顶边中点为不动点：先读图层的锚点和父层是否翻转，再算补偿平移。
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
    // 父层坐标里，“顶边”在 y 小的一侧（父层翻转）或 y 大的一侧（不翻转）。
    let top_unit = if super_flipped { 0.0 } else { 1.0 };
    let tx = (0.5 - anchor.x) * size.width * (1.0 - S);
    let ty = (top_unit - anchor.y) * size.height * (1.0 - S);
    ca::animate(root, "transform.scale", S, 1.0, 0.22, "easeOut", false);
    ca::animate(root, "transform.translation.x", tx, 0.0, 0.22, "easeOut", false);
    ca::animate(root, "transform.translation.y", ty, 0.0, 0.22, "easeOut", false);
}
