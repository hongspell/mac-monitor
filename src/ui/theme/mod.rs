//! 界面风格：三套（仪器 / 场 / 来信）共用同一份显示模型（DashModel、DeskModel、insight、i18n），
//! 每套风格各自实现面板和桌面窗口的渲染器（instrument.rs、field.rs、correspondence.rs）。
//! 切换风格只换渲染器和它的图层树，采集和调度不动。设计稿：HTML 概念稿。
//!
//! 本文件：暖色纸面色板、字体缓存、绘图小工具、渲染器 trait，以及几种风格共用的动画部件
//! （星芒、里程表数字、摘要“声音”、悬停/按压高亮）。

pub mod correspondence;
pub mod field;
pub mod instrument;
pub mod menubar;
pub mod widget;

use std::cell::RefCell;
use std::collections::HashMap;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread, msg_send};
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua,
    NSAttributedStringNSExtendedStringDrawing, NSAttributedStringNSStringDrawing, NSBezierPath,
    NSBitmapImageRep, NSColor, NSFont, NSFontAttributeName, NSFontDescriptor,
    NSFontDescriptorSystemDesignSerif, NSFontWeightLight, NSFontWeightMedium, NSFontWeightRegular,
    NSFontWeightSemibold, NSForegroundColorAttributeName, NSGraphicsContext,
    NSStringDrawingOptions,
};
use objc2_foundation::{
    NSArray, NSAttributedString, NSAttributedStringKey, NSDictionary, NSMutableAttributedString,
    NSPoint, NSRect, NSSize, NSString,
};

use super::ca::{self, Layer};
use crate::dash::{CardId, DashModel, DeskModel};
use crate::i18n::Lang;
use crate::insight::{Level, Tok as ITok};

// ================= 风格 =================

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Style {
    #[default]
    Instrument,
    Field,
    Correspondence,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Instrument, Style::Field, Style::Correspondence];
    pub fn from_u8(v: u8) -> Style {
        match v {
            1 => Style::Field,
            2 => Style::Correspondence,
            _ => Style::Instrument,
        }
    }
    pub fn to_u8(self) -> u8 {
        match self {
            Style::Instrument => 0,
            Style::Field => 1,
            Style::Correspondence => 2,
        }
    }
    pub fn key(self) -> crate::i18n::Key {
        match self {
            Style::Instrument => crate::i18n::Key::StyleInstrument,
            Style::Field => crate::i18n::Key::StyleField,
            Style::Correspondence => crate::i18n::Key::StyleLetter,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Style::Instrument => "instrument",
            Style::Field => "field",
            Style::Correspondence => "correspondence",
        }
    }
    pub fn parse(s: &str) -> Option<Style> {
        Style::ALL.into_iter().find(|x| x.name() == s)
    }
    pub fn panel(self) -> Box<dyn PanelRenderer> {
        match self {
            Style::Instrument => Box::new(instrument::Panel::default()),
            Style::Field => Box::new(field::Panel::default()),
            Style::Correspondence => Box::new(correspondence::Panel::default()),
        }
    }
    pub fn desk(self, layout: widget::Layout, mods: crate::modules::Mods) -> Box<dyn DeskRenderer> {
        Box::new(widget::Widget::new(self, layout, mods))
    }
}

/// 绘制和图层更新时的上下文。
#[derive(Clone, Copy)]
pub struct Ctx {
    pub p: &'static Palette,
    /// 系统“减少动态效果”关闭、且界面可见时为真。
    pub motion: bool,
    pub scale: f64,
    /// 数据区的材质方案。
    pub mat: Material,
    /// 系统“降低透明度”：外层和数据区都不透明，只留明度差和描边。
    pub opaque: bool,
    /// 背景不透明度滑块 0–100（只作用于底色和数据区色调；文字、数字、图形不变）。
    pub bg: u8,
}

/// 透明度滑块的拐点（也是默认值）：到这里毛玻璃满强度、底色是原来的色调，即 0.1 的观感。
/// 0 → 拐点：毛玻璃和底色一起从无到有（0 = 完全透明，直接看到后面，像 iTerm 的透明度）；
/// 拐点 → 100：毛玻璃保持，底色继续变实直到接近不透明。
/// 拐点放在 70 而不是 50：变化最明显的是前一段，给它多留行程（D-051）。
pub const OPACITY_KNEE: u8 = 70;

fn knee_frac(slider: u8) -> f64 {
    (f64::from(slider.min(100)) / f64::from(OPACITY_KNEE)).min(1.0)
}

/// 外层底色的透明度：滑块 0 没有底色，拐点 = 原来的色调，100 接近不透明（0.96）。
pub fn bg_alpha(base: f64, slider: u8) -> f64 {
    let s = slider.min(100);
    if s <= OPACITY_KNEE {
        base * knee_frac(s)
    } else {
        base + (0.96 - base) * f64::from(s - OPACITY_KNEE) / f64::from(100 - OPACITY_KNEE)
    }
}

/// 毛玻璃（系统模糊层）的强度：滑块 0 完全没有，线性变强到拐点满强度，之后保持。
/// 原来滑块只调底色，毛玻璃一直是满的，而它本身就接近不透明，所以怎么拖都几乎看不出变化（D-051）。
pub fn material_alpha(slider: u8) -> f64 {
    knee_frac(slider)
}

/// 数据区色调的透明度：滑块 0 → 拐点线性淡入，之后保持原值（外层已经变实，数据区的明度差不变）。
pub fn glass_alpha(base: f64, slider: u8) -> f64 {
    base * knee_frac(slider)
}

/// 数据区“第二层玻璃”的实现方案。外层总是一层 behindWindow 的 NSVisualEffectView（“降低透明度”时系统自动变不透明）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Material {
    /// 半透明色调填充 + 上亮下暗的渐变内描边 + 极淡内阴影；全窗口只有一次模糊。
    #[default]
    A,
    /// A 的描边和阴影 + 一层设了 compositingFilter（softLight）的色调图层，“更密的玻璃”，不额外模糊。
    B,
    /// 数据区各自嵌一层 withinWindow 的 NSVisualEffectView（磨砂叠磨砂），色调更淡。
    C,
    /// 只用于桌面窗口：读壁纸、按窗口位置裁剪、Core Image 模糊一次作为静态背景；动态壁纸或读不到时回退 A。
    D,
}

impl Material {
    pub fn parse(s: &str) -> Option<Material> {
        match s.to_ascii_uppercase().as_str() {
            "A" => Some(Material::A),
            "B" => Some(Material::B),
            "C" => Some(Material::C),
            "D" => Some(Material::D),
            _ => None,
        }
    }
}

/// --bench-material 指定的方案。
pub static BENCH_MATERIAL: std::sync::OnceLock<Material> = std::sync::OnceLock::new();

/// 当前材质：--bench-material、环境变量 MACMON_MATERIAL（测量用）优先，其次 NSUserDefaults 键 Material，默认 A。
/// `desktop` 为假时 D 不适用，按 A 处理。
pub fn material(desktop: bool) -> Material {
    let pick = BENCH_MATERIAL
        .get()
        .copied()
        .or_else(|| {
            std::env::var("MACMON_MATERIAL")
                .ok()
                .and_then(|v| Material::parse(&v))
        })
        .or_else(|| crate::config::material().and_then(|v| Material::parse(&v)))
        .unwrap_or_default();
    if pick == Material::D && !desktop {
        Material::A
    } else {
        pick
    }
}

/// 系统“降低透明度”。
pub fn reduce_transparency() -> bool {
    let ws = objc2_app_kit::NSWorkspace::sharedWorkspace();
    // SAFETY: NSWorkspace 的公开属性（macOS 10.10+），返回 BOOL。
    unsafe { msg_send![&*ws, accessibilityDisplayShouldReduceTransparency] }
}

/// 点击命中。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Card(CardId),
    Summary,
    Options,
    None,
}

/// 面板底部动作条里的按钮（D-059）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// 保持亮屏开关。
    Awake,
    CleanScreen,
    /// 系统工具，按 `app::TOOLS` 的下标。
    Tool(u8),
}

/// 动作条：三套风格共用同一种画法，各自只在排版末尾留出这么高的一条（`PanelRenderer::action_bar`），
/// 绘制、命中、重绘判断都由宿主视图（ui::panel）统一做。
pub const ACTIONS_H: f64 = 58.0;
const ACTIONS: [(Action, crate::i18n::Key); 5] = [
    (Action::Awake, crate::i18n::Key::ActAwake),
    (Action::CleanScreen, crate::i18n::Key::ActClean),
    (Action::Tool(0), crate::i18n::Key::ActActivity),
    (Action::Tool(1), crate::i18n::Key::ActDisk),
    (Action::Tool(2), crate::i18n::Key::ActInfo),
];
const ACT_PAD: f64 = 14.0;
const ACT_GAP: f64 = 5.0;

/// 第 `i` 个按钮的矩形。
pub fn action_rect(bar: NSRect, i: usize) -> NSRect {
    let n = ACTIONS.len() as f64;
    let w = (bar.size.width - 2.0 * ACT_PAD - (n - 1.0) * ACT_GAP) / n;
    rect(
        bar.origin.x + ACT_PAD + i as f64 * (w + ACT_GAP),
        bar.origin.y + 9.0,
        w,
        24.0,
    )
}

/// 点中了哪个按钮（连同它的矩形，按压高亮用）。
pub fn hit_action(bar: NSRect, x: f64, y: f64) -> Option<(Action, NSRect)> {
    (0..ACTIONS.len()).find_map(|i| {
        let r = action_rect(bar, i);
        (x >= r.origin.x
            && x < r.origin.x + r.size.width
            && y >= r.origin.y
            && y < r.origin.y + r.size.height)
            .then_some((ACTIONS[i].0, r))
    })
}

pub fn draw_actions(bar: NSRect, m: &DashModel, c: &Ctx) {
    if bar.size.height <= 0.0 {
        return;
    }
    let p = c.p;
    hline(
        bar.origin.x + ACT_PAD,
        bar.origin.y,
        bar.size.width - 2.0 * ACT_PAD,
        p.inka(0.10),
    );
    let f = font(Face::Sans, 10.5, W::Medium);
    for (i, (a, key)) in ACTIONS.iter().enumerate() {
        let r = action_rect(bar, i);
        let on = *a == Action::Awake && m.awake;
        fill(r, 7.0, if on { p.clay.a(0.20) } else { p.inka(0.07) });
        if on {
            stroke(r, 7.0, 1.0, p.clay.a(0.55));
        }
        let s = fit(crate::i18n::t(m.lang, *key), &f, r.size.width - 4.0);
        let tw = text_w(&s, &f);
        text(
            &s,
            &f,
            if on { p.clay } else { p.ink2 },
            r.origin.x + (r.size.width - tw) / 2.0,
            r.origin.y + 5.5,
        );
    }
    if !m.uptime.is_empty() {
        text(
            &m.uptime,
            &font(Face::Sans, 10.0, W::Regular),
            p.ink3,
            bar.origin.x + ACT_PAD,
            bar.origin.y + 39.0,
        );
    }
}

/// 面板渲染器：静态内容在宿主视图的 drawRect 里画（一个后备缓冲），会动的东西放进 `overlay` 下的图层。
pub trait PanelRenderer {
    fn width(&self) -> f64;
    /// 按模型排版，返回面板高度；排版结果由渲染器自己缓存（命中判断、局部重绘用）。
    fn layout(&mut self, m: &DashModel, ex: Option<CardId>, basis: bool) -> f64;
    fn draw(&self, m: &DashModel, ex: Option<CardId>, basis: bool, c: &Ctx);
    fn hit(&self, x: f64, y: f64) -> Hit;
    /// 卡片的区域（悬停/按压高亮用）和标题下沿的位置（悬停时出现的陶土橙短线）。
    fn card_rect(&self, id: CardId) -> Option<NSRect>;
    /// 排版末尾留给动作条的那一条（高 `ACTIONS_H`）。
    fn action_bar(&self) -> NSRect;
    fn title_mark(&self, id: CardId) -> Option<NSPoint>;
    /// 两份模型之间要重绘的区域；None 表示整体重绘。
    fn dirty(&self, a: &DashModel, b: &DashModel) -> Option<Vec<NSRect>>;
    /// 建图层（宿主每次换风格或外观都会先移除旧 overlay 再调用它）。
    fn attach(&mut self, overlay: &Layer, c: &Ctx);
    /// 把数据放进图层；`animate` 为真时做一次性过渡。
    fn sync(&mut self, m: &DashModel, c: &Ctx, animate: bool);
    /// 面板打开（播放打开时的一次性动画）/ 关闭（停掉动画）。
    fn opened(&mut self, m: &DashModel, c: &Ctx);
    fn closed(&mut self);
    /// 数据区（玻璃）的矩形和圆角：B/C 方案由宿主在内容视图下面放混合图层或嵌套毛玻璃。
    fn glass_rects(&self) -> Vec<(NSRect, f64)> {
        vec![]
    }
}

/// 桌面窗口渲染器：常驻可见，只在数值变化时做一次过渡，没有循环动画。
pub trait DeskRenderer {
    fn size(&self) -> NSSize;
    fn draw(&self, m: &DeskModel, editing: bool, c: &Ctx);
    fn attach(&mut self, overlay: &Layer, c: &Ctx);
    fn sync(&mut self, m: &DeskModel, c: &Ctx, animate: bool);
    /// 内容变了要重绘的区域（None = 整体）。
    fn dirty(&self, a: &DeskModel, b: &DeskModel) -> Option<Vec<NSRect>>;
}

// ================= 色板（暖色纸面：墨 = 结构，陶 = 数据和智能体的声音） =================

/// 颜色 token：0xRRGGBB + 不透明度。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tok(pub u32, pub f64);

impl Tok {
    pub fn color(self) -> Retained<NSColor> {
        let ch = |s: u32| f64::from((self.0 >> s) & 0xff) / 255.0;
        NSColor::colorWithSRGBRed_green_blue_alpha(ch(16), ch(8), ch(0), self.1)
    }
    pub fn a(self, a: f64) -> Tok {
        Tok(self.0, a)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// 纸色（色板基准，规范第 2 节；其他 token 由它派生）。
    #[allow(dead_code)]
    pub paper: Tok,
    pub ink: Tok,
    pub ink2: Tok,
    pub ink3: Tok,
    pub clay: Tok,
    pub amber: Tok,
    pub brick: Tok,
    pub sage: Tok,
    /// 盖在毛玻璃上的一层纸色（让材质带一点暖色）。
    pub tint: Tok,
    /// 数据区：A 的色调、C 的色调（下面已经有一层模糊，更淡）、“降低透明度”时的不透明底。
    pub glass: Tok,
    pub glass_c: Tok,
    pub glass_solid: Tok,
    /// 不透明时外层的底色。
    pub solid: Tok,
    /// 玻璃边缘：上沿高光、下沿、内阴影。
    pub edge_t: Tok,
    pub edge_b: Tok,
    pub ishadow: Tok,
    /// “场”读数下的径向柔光。
    pub glow: Tok,
}

pub const LIGHT: Palette = Palette {
    dark: false,
    paper: Tok(0xFAF9F5, 1.0),
    ink: Tok(0x1F1E1D, 1.0),
    ink2: Tok(0x5C5B55, 1.0),
    ink3: Tok(0x8E8B84, 1.0),
    clay: Tok(0xD97757, 1.0),
    amber: Tok(0xC98A2B, 1.0),
    brick: Tok(0xB5452E, 1.0),
    sage: Tok(0x7D9A6B, 1.0),
    tint: Tok(0xFAF9F5, 0.45),
    glass: Tok(0xFFFFFF, 0.42),
    glass_c: Tok(0xFFFFFF, 0.20),
    glass_solid: Tok(0xECE9E2, 1.0),
    solid: Tok(0xF4F2EC, 1.0),
    edge_t: Tok(0xFFFFFF, 0.55),
    edge_b: Tok(0xFFFFFF, 0.06),
    ishadow: Tok(0x50381E, 0.10),
    glow: Tok(0xFFFFFF, 0.55),
};

pub const DARK: Palette = Palette {
    dark: true,
    paper: Tok(0x1F1E1D, 1.0),
    ink: Tok(0xECEAE4, 1.0),
    ink2: Tok(0xA3A099, 1.0),
    ink3: Tok(0x6B6A63, 1.0),
    clay: Tok(0xE08A6B, 1.0),
    amber: Tok(0xE0A24A, 1.0),
    brick: Tok(0xD0644B, 1.0),
    sage: Tok(0x93AE80, 1.0),
    tint: Tok(0x1F1E1D, 0.40),
    glass: Tok(0x000000, 0.26),
    glass_c: Tok(0x000000, 0.14),
    glass_solid: Tok(0x2C2B28, 1.0),
    solid: Tok(0x24231F, 1.0),
    edge_t: Tok(0xFFFFFF, 0.12),
    edge_b: Tok(0xFFFFFF, 0.02),
    ishadow: Tok(0x000000, 0.35),
    glow: Tok(0x141312, 0.62),
};

impl Palette {
    /// 墨色加透明度（结构：轨道、刻度、未激活的格子）。
    pub fn inka(&self, a: f64) -> Tok {
        self.ink.a(a)
    }
    /// 数据的颜色：平时陶土橙，告警时琥珀/砖红。
    pub fn data(&self, l: Level) -> Tok {
        match l {
            Level::Warn => self.amber,
            Level::Crit => self.brick,
            _ => self.clay,
        }
    }
    /// 数值文字的颜色：平时墨色，告警时琥珀/砖红。
    pub fn value(&self, l: Level) -> Tok {
        match l {
            Level::Warn => self.amber,
            Level::Crit => self.brick,
            _ => self.ink,
        }
    }
    /// 状态灯：平稳鼠尾草绿、忙陶土橙、注意琥珀、警告砖红。
    pub fn lamp(&self, l: Level) -> Tok {
        match l {
            Level::Calm => self.sage,
            Level::Busy => self.clay,
            Level::Warn => self.amber,
            Level::Crit => self.brick,
        }
    }
}

pub fn palette_for(app: &NSAppearance) -> &'static Palette {
    // SAFETY: 读取 AppKit 导出的外观名常量。
    let (aqua, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let names = NSArray::from_slice(&[aqua, dark]);
    match app.bestMatchFromAppearancesWithNames(&names) {
        Some(n) if &*n == dark => &DARK,
        _ => &LIGHT,
    }
}

// ================= 字体（缓存，整个进程共用） =================

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Face {
    /// 系统衬线体 New York，中文回退到宋体（Songti SC）：摘要、标题、小结。
    Serif,
    /// 系统无衬线：标签、正文。
    Sans,
    /// 等宽数字（比 SF Mono 柔和）：“场”“来信”的主数值。
    Digits,
    /// SF Mono：“仪器”的数字和编号标注、明细表格。
    Mono,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum W {
    Light,
    Regular,
    Medium,
    Semibold,
}

thread_local! {
    static FONTS: RefCell<HashMap<(Face, u32, W), Retained<NSFont>>> = RefCell::new(HashMap::new());
}

fn weight(w: W) -> f64 {
    // SAFETY: 读取 AppKit 导出的字重常量。
    unsafe {
        match w {
            W::Light => NSFontWeightLight,
            W::Regular => NSFontWeightRegular,
            W::Medium => NSFontWeightMedium,
            W::Semibold => NSFontWeightSemibold,
        }
    }
}

fn make_font(face: Face, size: f64, w: W) -> Retained<NSFont> {
    let wt = weight(w);
    match face {
        Face::Sans => NSFont::systemFontOfSize_weight(size, wt),
        Face::Digits => NSFont::monospacedDigitSystemFontOfSize_weight(size, wt),
        Face::Mono => NSFont::monospacedSystemFontOfSize_weight(size, wt),
        Face::Serif => {
            let base = NSFont::systemFontOfSize_weight(size, wt);
            // SAFETY: 读取 AppKit 导出的设计名常量。
            let serif = unsafe { NSFontDescriptorSystemDesignSerif };
            let Some(desc) = base.fontDescriptor().fontDescriptorWithDesign(serif) else {
                return base;
            };
            // 中文字形：New York 没有，回退列表里放宋体（D-038：系统默认回退是苹方，和衬线不搭）。
            let song = NSFontDescriptor::fontDescriptorWithName_size(
                &NSString::from_str(if matches!(w, W::Medium | W::Semibold) {
                    "STSongti-SC-Bold"
                } else {
                    "STSongti-SC-Regular"
                }),
                size,
            );
            // SAFETY: 读取 AppKit 导出的属性名常量；值是 NSArray<NSFontDescriptor>，与键匹配。
            let desc = unsafe {
                let k = objc2_app_kit::NSFontCascadeListAttribute;
                let list = NSArray::from_slice(&[&*song]);
                let attrs: Retained<
                    NSDictionary<objc2_app_kit::NSFontDescriptorAttributeName, AnyObject>,
                > = NSDictionary::from_slices(&[k], &[list.as_ref() as &AnyObject]);
                desc.fontDescriptorByAddingAttributes(&attrs)
            };
            NSFont::fontWithDescriptor_size(&desc, size).unwrap_or(base)
        }
    }
}

pub fn font(face: Face, size: f64, w: W) -> Retained<NSFont> {
    let key = (face, (size * 10.0).round() as u32, w);
    FONTS.with(|f| {
        f.borrow_mut()
            .entry(key)
            .or_insert_with(|| make_font(face, size, w))
            .clone()
    })
}

// ================= 绘图小工具（翻转坐标，y 向下） =================

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.0), h.max(0.0)))
}

pub fn round(r: NSRect, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius)
}

pub fn fill(r: NSRect, radius: f64, t: Tok) {
    t.color().setFill();
    if radius > 0.0 {
        round(r, radius).fill()
    } else {
        NSBezierPath::fillRect(r)
    }
}

pub fn stroke(r: NSRect, radius: f64, width: f64, t: Tok) {
    let i = width / 2.0;
    let p = round(
        rect(
            r.origin.x + i,
            r.origin.y + i,
            r.size.width - width,
            r.size.height - width,
        ),
        radius,
    );
    p.setLineWidth(width);
    t.color().setStroke();
    p.stroke();
}

/// 点线：从 `x0` 起每 `step` 一个 1×1 的点，到 `x1` 之前为止。一条路径、一次填充
/// （逐点 `fillRect` 的话每个点都要新建一个 NSColor，“来信”一次重绘约 600 个）。
pub fn dots(x0: f64, x1: f64, y: f64, step: f64, t: Tok) {
    if step <= 0.0 || x0 >= x1 {
        return;
    }
    let path = NSBezierPath::bezierPath();
    let mut x = x0;
    while x < x1 {
        path.appendBezierPathWithRect(rect(x, y, 1.0, 1.0));
        x += step;
    }
    t.color().setFill();
    path.fill();
}

pub fn hline(x: f64, y: f64, w: f64, t: Tok) {
    fill(rect(x, y, w, 1.0), 0.0, t);
}
pub fn vline(x: f64, y: f64, h: f64, t: Tok) {
    fill(rect(x, y, 1.0, h), 0.0, t);
}

type Attrs = Retained<NSDictionary<NSAttributedStringKey, AnyObject>>;

pub fn attrs(font: &NSFont, t: Tok) -> Attrs {
    // SAFETY: 读取 AppKit 导出的属性键常量。
    let (kf, kc): (&NSAttributedStringKey, &NSAttributedStringKey) =
        unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
    let c = t.color();
    NSDictionary::from_slices(
        &[kf, kc],
        &[font.as_ref() as &AnyObject, c.as_ref() as &AnyObject],
    )
}

/// 全角标点：字形只占格子的左半边，右半边是空的。夹在句子中间时这半格空白很显眼
/// （“10%，　温度 48°，　不用担心”），所以把它后面收紧一些（标点挤压的简化版）。
const FULLWIDTH_PUNCT: [char; 7] = ['，', '。', '：', '；', '、', '！', '？'];
/// 收紧多少（字号的倍数）。全角标点右边约有半个字宽的空白，收掉其中大部分，留一点当词距。
const PUNCT_TIGHTEN: f64 = 0.24;

pub fn astr(s: &str, font: &NSFont, t: Tok) -> Retained<NSAttributedString> {
    // SAFETY: 属性字典的值类型与键匹配（NSFont、NSColor）。
    let plain =
        unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(s), &attrs(font, t)) };
    if !s.contains(FULLWIDTH_PUNCT) {
        return plain;
    }
    let out = NSMutableAttributedString::from_attributed_nsstring(&plain);
    let kern = objc2_foundation::NSNumber::new_f64(-PUNCT_TIGHTEN * font.pointSize());
    let mut at = 0usize;
    for ch in s.chars() {
        if FULLWIDTH_PUNCT.contains(&ch) {
            // SAFETY: 读取 AppKit 导出的属性键常量；值是 NSNumber；范围在字符串内（按 UTF-16 计）。
            unsafe {
                out.addAttribute_value_range(
                    objc2_app_kit::NSKernAttributeName,
                    &kern,
                    objc2_foundation::NSRange::new(at, 1),
                );
            }
        }
        at += ch.len_utf16();
    }
    Retained::into_super(out)
}

/// 画字（左上角对齐），返回宽度。
pub fn text(s: &str, f: &NSFont, t: Tok, x: f64, y: f64) -> f64 {
    let a = astr(s, f, t);
    a.drawAtPoint(NSPoint::new(x, y));
    a.size().width
}

pub fn text_r(s: &str, f: &NSFont, t: Tok, right: f64, y: f64) -> f64 {
    let a = astr(s, f, t);
    let w = a.size().width;
    a.drawAtPoint(NSPoint::new(right - w, y));
    w
}

pub fn text_w(s: &str, f: &NSFont) -> f64 {
    astr(s, f, Tok(0, 1.0)).size().width
}

/// 多行文字的高度（按宽度换行）。
pub fn text_h(a: &NSAttributedString, w: f64) -> f64 {
    let r = a.boundingRectWithSize_options_context(
        NSSize::new(w, 10_000.0),
        NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::UsesFontLeading,
        None,
    );
    r.size.height.ceil()
}

/// 在矩形里画多行文字。
pub fn text_box(a: &NSAttributedString, r: NSRect) {
    a.drawWithRect_options_context(
        r,
        NSStringDrawingOptions::UsesLineFragmentOrigin | NSStringDrawingOptions::UsesFontLeading,
        None,
    );
}

/// 摘要的富文本：普通文字用 `body`，数字用 `num`（陶土橙、半粗）。
pub fn insight_text(
    tokens: &[ITok],
    body: &NSFont,
    body_t: Tok,
    num: &NSFont,
    num_t: Tok,
) -> Retained<NSAttributedString> {
    let out = NSMutableAttributedString::new();
    for tk in tokens {
        let part = match tk {
            ITok::Text(s) => astr(s, body, body_t),
            ITok::Num { text, unit } => astr(&format!("{text}{unit}"), num, num_t),
        };
        out.appendAttributedString(&part);
    }
    Retained::into_super(out)
}

/// 迷你曲线的点（v 为 0–1，最新的在右；满宽对应 60 个点）。
pub fn spark_points(v: &[f32], x: f64, y: f64, w: f64, h: f64) -> Vec<NSPoint> {
    let n = crate::store::HISTORY_LEN as f64 - 1.0;
    let step = w / n;
    let x0 = x + w - step * (v.len() as f64 - 1.0);
    v.iter()
        .enumerate()
        .map(|(i, f)| {
            NSPoint::new(
                x0 + step * i as f64,
                y + h - 1.0 - (h - 2.0) * f64::from(f.clamp(0.0, 1.0)),
            )
        })
        .collect()
}

pub fn spark_path(v: &[f32], x: f64, y: f64, w: f64, h: f64) -> Option<Retained<NSBezierPath>> {
    if v.len() < 2 {
        return None;
    }
    let pts = spark_points(v, x, y, w, h);
    let p = NSBezierPath::bezierPath();
    p.moveToPoint(pts[0]);
    for q in &pts[1..] {
        p.lineToPoint(*q);
    }
    p.setLineJoinStyle(objc2_app_kit::NSLineJoinStyle::Round);
    Some(p)
}

/// 静态迷你曲线（描边 + 末端点）。
pub fn spark(v: &[f32], r: NSRect, t: Tok, width: f64) {
    if let Some(p) = spark_path(v, r.origin.x, r.origin.y, r.size.width, r.size.height) {
        p.setLineWidth(width);
        t.color().setStroke();
        p.stroke();
        let last =
            spark_points(v, r.origin.x, r.origin.y, r.size.width, r.size.height)[v.len() - 1];
        t.color().setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect(last.x - 1.8, last.y - 1.8, 3.6, 3.6)).fill();
    }
}

/// 发丝刻度尺：n 个刻度，到 `frac` 为止的用数据色；每 `major` 个一个长刻度。
pub fn ruler(r: NSRect, frac: f32, n: usize, major: usize, p: &Palette, on: Tok) {
    let st = r.size.width / (n - 1) as f64;
    for i in 0..n {
        let x = (r.origin.x + i as f64 * st).round() + 0.5;
        let lit = i as f64 / (n - 1) as f64 <= f64::from(frac) + 1e-6;
        let tall = i % major == 0;
        let y0 = r.origin.y + if tall { 0.0 } else { 3.0 };
        vline(
            x - 0.5,
            y0,
            r.origin.y + 8.0 - y0,
            if lit { on } else { p.inka(0.28) },
        );
    }
}

// ================= 玻璃（数据区） =================

/// 外层：盖在毛玻璃上的纸色；“降低透明度”时直接画不透明底。
pub fn panel_base(r: NSRect, radius: f64, c: &Ctx) {
    let t = c.p.tint;
    fill(
        r,
        radius,
        if c.opaque {
            c.p.solid
        } else {
            // 留一点点底（4%）：滑块到 0 时窗口也不是纯透明像素，点击不会穿透（D-052）。
            t.a(bg_alpha(t.1, c.bg).max(MIN_BG_ALPHA))
        },
    );
}

/// 面板和桌面窗口底色的下限。
pub const MIN_BG_ALPHA: f64 = 0.04;

/// 数据区的“第二层玻璃”：色调（按方案）+ 极淡内阴影（上沿往下 4 pt 渐隐）+ 上亮下暗的 1 px 渐变内描边。
/// B 方案的色调由宿主的混合图层提供、C 方案下面已有一层嵌套毛玻璃，这里只画更淡的色调或不画。
pub fn glass(r: NSRect, radius: f64, c: &Ctx) {
    let p = c.p;
    let tint = if c.opaque {
        Some(p.glass_solid)
    } else {
        match c.mat {
            Material::A | Material::D => Some(p.glass),
            Material::B => None,
            Material::C => Some(p.glass_c),
        }
        .map(|t| t.a(glass_alpha(t.1, c.bg)))
    };
    if let Some(t) = tint {
        fill(r, radius, t);
    }
    // 内阴影：裁到圆角矩形里，上沿一条 4 pt 的渐隐带
    NSGraphicsContext::saveGraphicsState_class();
    round(r, radius).addClip();
    if let Some(g) = objc2_app_kit::NSGradient::initWithStartingColor_endingColor(
        objc2_app_kit::NSGradient::alloc(),
        &p.ishadow.color(),
        &p.ishadow.a(0.0).color(),
    ) {
        g.drawFromPoint_toPoint_options(
            r.origin,
            NSPoint::new(r.origin.x, r.origin.y + 4.0),
            objc2_app_kit::NSGradientDrawingOptions(0),
        );
    }
    NSGraphicsContext::restoreGraphicsState_class();
    edge(r, radius, p);
}

/// 1 px 渐变内描边：上沿最亮、往下渐弱。
pub fn edge(r: NSRect, radius: f64, p: &Palette) {
    NSGraphicsContext::saveGraphicsState_class();
    let outer = round(r, radius);
    let inner = round(
        rect(
            r.origin.x + 1.0,
            r.origin.y + 1.0,
            r.size.width - 2.0,
            r.size.height - 2.0,
        ),
        (radius - 1.0).max(0.0),
    );
    outer.appendBezierPath(&inner.bezierPathByReversingPath());
    outer.addClip();
    if let Some(g) = objc2_app_kit::NSGradient::initWithStartingColor_endingColor(
        objc2_app_kit::NSGradient::alloc(),
        &p.edge_t.color(),
        &p.edge_b.color(),
    ) {
        g.drawFromPoint_toPoint_options(
            r.origin,
            NSPoint::new(r.origin.x, r.origin.y + r.size.height),
            objc2_app_kit::NSGradientDrawingOptions(0),
        );
    }
    NSGraphicsContext::restoreGraphicsState_class();
}

/// “场”的读数底：从中心往外渐隐到 0 的径向柔光，没有硬边。
pub fn soft_glow(r: NSRect, c: &Ctx) {
    let t = if c.opaque {
        c.p.glass_solid
    } else {
        c.p.glow.a(glass_alpha(c.p.glow.1, c.bg))
    };
    // 径向半径到矩形的角，所以在约 2/3 处就要渐隐到 0，矩形各边中点才是完全透明（没有方框边）。
    let (a, m, b) = (t.color(), t.a(t.1 * 0.55).color(), t.a(0.0).color());
    let cols = NSArray::from_slice(&[&*a, &*m, &*b, &*b]);
    if let Some(g) =
        objc2_app_kit::NSGradient::initWithColors(objc2_app_kit::NSGradient::alloc(), &cols)
    {
        g.drawInRect_relativeCenterPosition(r, NSPoint::new(-0.1, -0.05));
    }
}

/// 发丝线 + 下面一条极淡的高光（“仪器”的表头边框：不是实色硬边）。
pub fn hair_bevel(x: f64, y: f64, w: f64, p: &Palette) {
    hline(x, y, w, p.inka(if p.dark { 0.16 } else { 0.14 }));
    hline(x, y + 1.0, w, p.edge_t.a(p.edge_t.1 * 0.5));
}

// ================= 星芒 ✻ =================

/// 八道光芒的星芒（原创图形：四长四短，圆头），中心在 (cx, cy)，外半径 r。
pub fn star_path(cx: f64, cy: f64, r: f64) -> Retained<NSBezierPath> {
    let p = NSBezierPath::bezierPath();
    for i in 0..8 {
        let a = (i as f64) * std::f64::consts::FRAC_PI_4;
        let len = if i % 2 == 0 { r } else { r * 0.82 };
        let r0 = r * 0.21;
        p.moveToPoint(NSPoint::new(cx + r0 * a.sin(), cy - r0 * a.cos()));
        p.lineToPoint(NSPoint::new(cx + len * a.sin(), cy - len * a.cos()));
    }
    p.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
    p
}

/// 星芒图层：形状层，中心锚点，可以做“思考”动画（呼吸 + 转 45°，一次）。
pub struct Star {
    pub layer: Layer,
    r: f64,
}

impl Star {
    pub fn new(parent: &Layer, scale: f64, r: f64) -> Option<Star> {
        let layer = ca::shape(scale)?;
        ca::add(parent, &layer);
        Some(Star { layer, r })
    }
    pub fn place(&self, cx: f64, cy: f64, t: Tok) {
        let d = self.r * 2.0 + 4.0;
        ca::no_actions(|| {
            ca::set_bounds(&self.layer, rect(0.0, 0.0, d, d));
            ca::set_position(&self.layer, NSPoint::new(cx, cy));
            ca::set_path(&self.layer, &star_path(d / 2.0, d / 2.0, self.r));
            ca::set_stroke(&self.layer, Some(&t.color()), self.r * 0.22);
            ca::set_fill(&self.layer, None);
        });
    }
    /// 思考：吸气放大、呼气还原，同时转 45°、透明度轻微起伏，约 1.2 秒，然后静止（UI Moments Breath Orb）。
    pub fn think(&self) {
        ca::animate_at(
            &self.layer,
            "transform.rotation.z",
            0.0,
            std::f64::consts::FRAC_PI_4,
            1.2,
            0.0,
            false,
        );
        ca::animate_at(&self.layer, "transform.scale", 1.0, 1.22, 0.5, 0.0, false);
        ca::animate_at(&self.layer, "transform.scale", 1.22, 1.0, 0.7, 0.5, false);
        ca::animate_at(&self.layer, "opacity", 0.72, 1.0, 1.2, 0.0, false);
    }
    pub fn stop(&self) {
        ca::remove_all_animations(&self.layer);
    }
}

// ================= 摘要的“声音”：一层富文本 + 从左到右渐显的遮罩（流式出现） =================

pub struct Voice {
    pub text: Layer,
    mask: Layer,
    last_key: Option<u64>,
    /// 当前文字图像（AppKit 排版，中英文换行都正确；CATextLayer 不给中文换行）。
    image: Option<Retained<NSBitmapImageRep>>,
    last: Option<(String, (u64, u64))>,
}

/// 把多行富文本画成一张位图（翻转坐标，左上开始），用作图层内容。
/// 在一张自己的 8 位 RGBA 位图（CPU 内存）里画东西，返回位图和它的 CGImage。`draw` 里的坐标是左上原点、单位是点。
/// 宿主视图用它代替 drawRect（D-052）：macOS 27 上图层支持的视图在屏幕上重绘时，系统走 GPU 加速的绘图路径，
/// 每画一次本进程名下多出约 54 MB 图形内存、持续约 1.2 秒；自己画进位图再交给图层就没有这笔开销。
pub fn bitmap(
    w: f64,
    h: f64,
    scale: f64,
    draw: impl FnOnce(),
) -> Option<(Retained<NSBitmapImageRep>, *const std::ffi::c_void)> {
    // SAFETY: 标准 RGBA 位图初始化，planes 为空让 AppKit 分配。
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            ((w * scale).ceil() as isize).max(1),
            ((h * scale).ceil() as isize).max(1),
            8,
            4,
            true,
            false,
            objc2_app_kit::NSDeviceRGBColorSpace,
            0,
            0,
        )
    }?;
    rep.setSize(NSSize::new(w, h));
    let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    // CGContext 在 ctx 存活期间有效；翻转后用翻转的 NSGraphicsContext 画。
    let cg = ca::cg_context_of(&ctx);
    // SAFETY: cg 是 ctx 持有的有效 CGContextRef。
    unsafe {
        unsafe extern "C" {
            fn CGContextTranslateCTM(c: *mut std::ffi::c_void, tx: f64, ty: f64);
            fn CGContextScaleCTM(c: *mut std::ffi::c_void, sx: f64, sy: f64);
        }
        CGContextTranslateCTM(cg, 0.0, h);
        CGContextScaleCTM(cg, 1.0, -1.0);
    }
    let flipped = ca::flipped_graphics_context(cg)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&flipped));
    draw();
    NSGraphicsContext::restoreGraphicsState_class();
    // SAFETY: CGImage 由 rep 持有；rep 由调用方保活。
    let cg = ca::cg_image_of(&rep);
    if cg.is_null() { None } else { Some((rep, cg)) }
}

fn text_bitmap(
    a: &NSAttributedString,
    w: f64,
    h: f64,
    scale: f64,
) -> Option<(Retained<NSBitmapImageRep>, *const std::ffi::c_void)> {
    bitmap(w, h, scale, || text_box(a, rect(0.0, 0.0, w, h)))
}

impl Voice {
    pub fn new(parent: &Layer, scale: f64) -> Option<Voice> {
        let text = ca::plain(scale)?;
        let mask = ca::gradient(scale)?;
        ca::add(parent, &text);
        Some(Voice {
            text,
            mask,
            last_key: None,
            image: None,
            last: None,
        })
    }
    /// 换文字（只有文字或位置变了才重新排版成图）；返回措辞是否变了（星芒“思考”用）。
    pub fn set(&mut self, a: &NSAttributedString, r: NSRect, key: u64) -> bool {
        let sig = (
            a.string().to_string(),
            (r.size.width.to_bits(), r.size.height.to_bits()),
        );
        ca::no_actions(|| {
            ca::set_frame(&self.text, r);
            // 遮罩跟着文字大小走（打开时可能还是一行“正在收集数据…”）。
            ca::set_frame(
                &self.mask,
                rect(0.0, 0.0, 2.0 * r.size.width.max(1.0), r.size.height),
            );
        });
        if self.last.as_ref() != Some(&sig) {
            // SAFETY: contentsScale 读取。
            let scale: f64 = unsafe { msg_send![&*self.text, contentsScale] };
            if let Some((rep, cg)) = text_bitmap(a, r.size.width, r.size.height, scale.max(1.0)) {
                ca::no_actions(|| ca::set_contents(&self.text, cg));
                self.image = Some(rep);
            }
            self.last = Some(sig);
        }
        let changed = self.last_key.is_some_and(|k| k != key);
        self.last_key = Some(key);
        changed
    }
    /// 流式出现：遮罩是 2 倍宽的渐变（左半全黑、右半渐隐），从文字左边外面平移到覆盖整段，约 500 ms，只在打开时播放一次。
    pub fn stream(&self) {
        let black = NSColor::blackColor();
        let clear = NSColor::clearColor();
        // SAFETY: bounds 属性读取。
        let b: NSRect = unsafe { msg_send![&*self.text, bounds] };
        let w = b.size.width.max(1.0);
        ca::no_actions(|| {
            ca::set_frame(&self.mask, rect(0.0, 0.0, 2.0 * w, b.size.height));
            ca::set_gradient(
                &self.mask,
                &[&black, &black, &clear],
                (0.0, 0.5),
                (1.0, 0.5),
                false,
            );
            ca::set_mask(&self.text, &self.mask);
        });
        ca::animate_at(&self.mask, "position.x", -w, w, 0.5, 0.0, false);
    }
    pub fn stop(&self) {
        ca::remove_all_animations(&self.mask);
    }
}

// ================= 里程表数字（UI Moments Odometer Stepper） =================
// 每一位一个“条带”：0–9 竖排的字形遮罩（灰度 + alpha，同字体的所有条带共用一张，与颜色无关），
// 条带本身是纯色图层（颜色 = 背景色，换颜色不用重画字形），外面套一个裁剪容器；
// 数值变化时条带的 position.y 用回弹动画滚到新数字，约 280 ms。非数字字符用单字遮罩。

struct GlyphImage {
    _rep: Retained<NSBitmapImageRep>,
    cg: *const std::ffi::c_void,
    w: f64,
    h: f64,
}

thread_local! {
    static GLYPHS: RefCell<HashMap<(String, String, u32, u32), GlyphImage>> = RefCell::new(HashMap::new());
}

// 缓存只按字体和字号区分（与颜色无关），三套风格合计十几张小遮罩；图层直接引用这些图像，所以不清理。

/// 渲染一段竖排文字（每个字符一行）成灰度 + alpha 遮罩，缓存。返回 (CGImage, 单字宽, 单行高)。
fn glyph_image(chars: &str, f: &NSFont, scale: f64) -> Option<(*const std::ffi::c_void, f64, f64)> {
    let key = (
        chars.to_string(),
        f.fontName().to_string(),
        (f.pointSize() * 10.0) as u32,
        (scale * 10.0) as u32,
    );
    if let Some(r) = GLYPHS.with(|g| g.borrow().get(&key).map(|i| (i.cg, i.w, i.h))) {
        return Some(r);
    }
    let white = Tok(0xFFFFFF, 1.0);
    let cw = chars
        .chars()
        .map(|c| text_w(&c.to_string(), f))
        .fold(0.0, f64::max)
        .ceil();
    let lh = (f.ascender() - f.descender()).ceil();
    let n = chars.chars().count() as f64;
    let (pw, ph) = ((cw * scale) as isize, (lh * n * scale) as isize);
    // SAFETY: 灰度 + alpha 位图（每像素 2 字节），planes 为空让 AppKit 分配。
    let rep = unsafe {
        NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
            NSBitmapImageRep::alloc(),
            std::ptr::null_mut(),
            pw.max(1),
            ph.max(1),
            8,
            2,
            true,
            false,
            objc2_app_kit::NSDeviceWhiteColorSpace,
            0,
            0,
        )
    }?;
    rep.setSize(NSSize::new(cw, lh * n));
    let ctx = NSGraphicsContext::graphicsContextWithBitmapImageRep(&rep)?;
    NSGraphicsContext::saveGraphicsState_class();
    NSGraphicsContext::setCurrentContext(Some(&ctx));
    // 位图上下文原点在左下：第 0 个字符画在最上面。
    for (i, c) in chars.chars().enumerate() {
        let a = astr(&c.to_string(), f, white);
        let x = (cw - a.size().width) / 2.0;
        a.drawAtPoint(NSPoint::new(x, lh * (n - 1.0 - i as f64)));
    }
    NSGraphicsContext::restoreGraphicsState_class();
    // SAFETY: NSBitmapImageRep.CGImage 返回由 rep 持有的 CGImageRef；rep 存进缓存保活。
    let cg = ca::cg_image_of(&rep);
    if cg.is_null() {
        return None;
    }
    GLYPHS.with(|g| {
        g.borrow_mut().insert(
            key,
            GlyphImage {
                _rep: rep,
                cg,
                w: cw,
                h: lh,
            },
        )
    });
    Some((cg, cw, lh))
}

struct Col {
    clip: Layer,
    strip: Layer,
    _mask: Layer,
    ch: char,
}

/// 一串里程表数字（左上角对齐）。
pub struct Odo {
    root: Layer,
    cols: Vec<Col>,
    font: Retained<NSFont>,
    color: Tok,
    scale: f64,
}

impl Odo {
    pub fn new(parent: &Layer, scale: f64, font: Retained<NSFont>, color: Tok) -> Option<Odo> {
        let root = ca::plain(scale)?;
        ca::add(parent, &root);
        Some(Odo {
            root,
            cols: vec![],
            font,
            color,
            scale,
        })
    }

    /// 文字的宽度（排版用）。
    pub fn width(&self, s: &str) -> f64 {
        let digit_w = glyph_image("0123456789", &self.font, self.scale).map_or(10.0, |g| g.1);
        s.chars()
            .map(|c| {
                if c.is_ascii_digit() {
                    digit_w
                } else {
                    text_w(&c.to_string(), &self.font).ceil()
                }
            })
            .sum()
    }

    /// 放到 (x, y)（左上角）并显示 `s`；`animate` 时只让变了的数字位滚动。
    pub fn set(&mut self, s: &str, x: f64, y: f64, color: Tok, animate: bool) {
        let rebuild = s.chars().count() != self.cols.len()
            || s.chars().zip(self.cols.iter()).any(|(a, c)| {
                a.is_ascii_digit() != c.ch.is_ascii_digit() || (!a.is_ascii_digit() && a != c.ch)
            });
        let Some((dimg, dw, lh)) = glyph_image("0123456789", &self.font, self.scale) else {
            return;
        };
        let col = color.color();
        if rebuild {
            for c in self.cols.drain(..) {
                ca::remove(&c.clip);
            }
            let mut cx = 0.0;
            for ch in s.chars() {
                let (Some(clip), Some(strip), Some(mask)) = (
                    ca::plain(self.scale),
                    ca::plain(self.scale),
                    ca::plain(self.scale),
                ) else {
                    return;
                };
                let (img, w, n) = if ch.is_ascii_digit() {
                    (dimg, dw, 10.0)
                } else {
                    match glyph_image(&ch.to_string(), &self.font, self.scale) {
                        Some((i, w, _)) => (i, w, 1.0),
                        None => continue,
                    }
                };
                ca::no_actions(|| {
                    ca::set_frame(&clip, rect(cx, 0.0, w, lh));
                    ca::set_masks_to_bounds(&clip, true);
                    ca::set_contents(&mask, img);
                    ca::set_frame(&mask, rect(0.0, 0.0, w, lh * n));
                    ca::set_mask(&strip, &mask);
                    ca::set_background(&strip, &col);
                    let idx = ch.to_digit(10).map_or(0.0, f64::from);
                    ca::set_frame(&strip, rect(0.0, -idx * lh, w, lh * n));
                });
                ca::add(&clip, &strip);
                ca::add(&self.root, &clip);
                self.cols.push(Col {
                    clip,
                    strip,
                    _mask: mask,
                    ch,
                });
                cx += w;
            }
            self.color = color;
        } else {
            if color != self.color {
                ca::no_actions(|| {
                    for c in &self.cols {
                        ca::set_background(&c.strip, &col);
                    }
                });
                self.color = color;
            }
            // 滚动结束后把每一位重新钉到模型位置并清掉动画（D-046）：桌面窗口在动画进行中被遮挡、
            // 显示器睡眠或换桌面空间时，窗口服务器可能停在动画中途的一帧（“00⁵ 下面挂一道横”）；
            // 结束时再提交一次最终状态，下一帧一定是对的。
            if !animate {
                // 不动画的同步（重新可见、换外观）：顺手清掉可能卡住的旧动画。
                ca::no_actions(|| {
                    for c in &self.cols {
                        ca::remove_all_animations(&c.strip);
                    }
                });
            }
            let mut moved: Vec<(Layer, NSRect)> = vec![];
            let mut changes: Vec<(usize, f64, f64)> = vec![];
            for (i, (c, ch)) in self.cols.iter_mut().zip(s.chars()).enumerate() {
                if ch == c.ch || !ch.is_ascii_digit() {
                    continue;
                }
                let (from, to) = (
                    c.ch.to_digit(10).map_or(0.0, f64::from),
                    f64::from(ch.to_digit(10).unwrap_or(0)),
                );
                let fr = rect(0.0, -to * lh, dw, lh * 10.0);
                ca::no_actions(|| {
                    ca::remove_all_animations(&c.strip);
                    ca::set_frame(&c.strip, fr);
                });
                moved.push((c.strip.clone(), fr));
                changes.push((i, from, to));
                c.ch = ch;
            }
            if animate && !changes.is_empty() {
                let cols: Vec<Layer> = changes
                    .iter()
                    .filter_map(|(i, _, _)| self.cols.get(*i).map(|c| c.strip.clone()))
                    .collect();
                let h = lh * 10.0;
                ca::with_completion(
                    || {
                        for (l, (_, from, to)) in cols.iter().zip(&changes) {
                            // 位置是锚点（中心）：y = -idx*lh + h/2
                            ca::animate_at(
                                l,
                                "position.y",
                                -from * lh + h / 2.0,
                                -to * lh + h / 2.0,
                                0.28,
                                0.0,
                                true,
                            );
                        }
                    },
                    move || {
                        ca::no_actions(|| {
                            for (l, fr) in &moved {
                                ca::remove_all_animations(l);
                                ca::set_frame(l, *fr);
                            }
                        });
                    },
                );
            }
        }
        let total: f64 = self.width(s);
        ca::no_actions(|| ca::set_frame(&self.root, rect(x, y, total, lh)));
    }

    pub fn hide(&self, h: bool) {
        ca::no_actions(|| ca::set_hidden(&self.root, h));
    }
}

// ================= 悬停短线 + 按压高亮（宿主管理，三套风格通用） =================

pub struct Touch {
    pub mark: Layer,
    pub press: Layer,
}

impl Touch {
    pub fn new(parent: &Layer, scale: f64) -> Option<Touch> {
        let mark = ca::plain(scale)?;
        let press = ca::plain(scale)?;
        ca::set_opacity(&mark, 0.0);
        ca::set_opacity(&press, 0.0);
        ca::set_corner_radius(&press, 10.0);
        ca::add(parent, &press);
        ca::add(parent, &mark);
        Some(Touch { mark, press })
    }
    pub fn colors(&self, p: &Palette) {
        ca::no_actions(|| {
            ca::set_background(&self.mark, &p.clay.color());
            ca::set_background(
                &self.press,
                &p.inka(if p.dark { 0.07 } else { 0.05 }).color(),
            );
        });
    }
    /// 悬停：标题下淡出一条 18 pt 的陶土橙短线。
    pub fn hover(&self, at: Option<NSPoint>, motion: bool) {
        match at {
            Some(pt) => {
                ca::no_actions(|| ca::set_frame(&self.mark, rect(pt.x, pt.y, 18.0, 1.5)));
                if motion {
                    ca::animate_at(&self.mark, "opacity", 0.0, 1.0, 0.18, 0.0, false);
                }
                ca::no_actions(|| ca::set_opacity(&self.mark, 1.0));
            }
            None => ca::no_actions(|| ca::set_opacity(&self.mark, 0.0)),
        }
    }
    /// 按压：45 ms 内压暗（UI Moments：透明度降到 0.78 的观感），松开时回弹淡出。
    pub fn press(&self, r: Option<NSRect>, motion: bool) {
        match r {
            Some(r) => {
                ca::no_actions(|| {
                    ca::set_frame(&self.press, r);
                    ca::set_opacity(&self.press, 1.0);
                });
                if motion {
                    ca::animate_at(&self.press, "opacity", 0.0, 1.0, 0.045, 0.0, false);
                }
            }
            None => {
                if motion {
                    ca::animate_at(&self.press, "opacity", 1.0, 0.0, 0.3, 0.0, true);
                }
                ca::no_actions(|| ca::set_opacity(&self.press, 0.0));
            }
        }
    }
}

// ================= 共用：卡片明细（两列“名称 值”） =================

/// 名称和数值之间至少留的空。
const DETAIL_MIN_GAP: f64 = 10.0;

fn detail_fonts() -> (Retained<NSFont>, Retained<NSFont>) {
    (
        font(Face::Sans, 11.0, W::Regular),
        font(Face::Mono, 11.0, W::Regular),
    )
}

/// 两列放得下（每一行“名称 + 空隙 + 数值”都不超过半列宽）就用两列，否则一行一项。
/// 布局和绘制都用它，保证高度和画出来的一致。
pub fn detail_two_col(rows: &[(String, String)], w: f64, gap: f64) -> bool {
    let (k, v) = detail_fonts();
    let colw = (w - gap) / 2.0;
    rows.iter()
        .all(|(n, val)| text_w(n, &k) + DETAIL_MIN_GAP + text_w(val, &v) <= colw)
}

/// 明细占几行。
pub fn detail_lines(rows: &[(String, String)], w: f64, gap: f64) -> usize {
    if detail_two_col(rows, w, gap) {
        rows.len().div_ceil(2)
    } else {
        rows.len()
    }
}

pub fn detail_rows(
    rows: &[(String, String)],
    c: &Ctx,
    x: f64,
    y: f64,
    w: f64,
    row_h: f64,
    gap: f64,
) {
    let p = c.p;
    let two = detail_two_col(rows, w, gap);
    let (cols, colw) = if two { (2, (w - gap) / 2.0) } else { (1, w) };
    let (k, v) = detail_fonts();
    for (i, (name, val)) in rows.iter().enumerate() {
        let cx = x + (i % cols) as f64 * (colw + gap);
        let ry = y + (i / cols) as f64 * row_h;
        let vw = text_r(val, &v, p.ink, cx + colw, ry);
        // 名称放不下（很长的卷名）就截断，不压到右边的数值上。
        let name = fit(name, &k, colw - vw - DETAIL_MIN_GAP);
        text(&name, &k, p.ink2, cx, ry);
    }
}

/// 按宽度截断：放不下时去掉末尾的字并加“…”。
pub fn fit(s: &str, f: &NSFont, max_w: f64) -> String {
    if text_w(s, f) <= max_w {
        return s.to_string();
    }
    let mut chars: Vec<char> = s.chars().collect();
    while chars.pop().is_some() {
        let t: String = chars.iter().collect::<String>() + "…";
        if text_w(&t, f) <= max_w {
            return t;
        }
    }
    String::new()
}

// ================= 共用：明细上面的小结（按宽度换行） =================

fn summary_astr(s: &str, t: Tok) -> Retained<NSAttributedString> {
    astr(s, &font(Face::Serif, 13.0, W::Regular), t)
}

/// 小结换行后比单行多出来的高度（一行放得下时是 0）。排版用它把明细块加高、把下面的行往下挪。
pub fn detail_summary_extra(s: &str, w: f64) -> f64 {
    let a = summary_astr(s, Tok(0, 1.0));
    (text_h(&a, w) - text_h(&a, 10_000.0)).max(0.0)
}

/// 画小结（放不下就换行），返回多出来的高度。
pub fn draw_detail_summary(s: &str, t: Tok, x: f64, y: f64, w: f64) -> f64 {
    let a = summary_astr(s, t);
    let h = text_h(&a, w);
    text_box(&a, rect(x, y, w, h + 2.0));
    (h - text_h(&a, 10_000.0)).max(0.0)
}

// ================= 共用：摘要的“依据”行（按宽度换行） =================

fn basis_font() -> Retained<NSFont> {
    font(Face::Mono, 9.5, W::Regular)
}

/// “依据”文字按宽度换行后的高度。
pub fn basis_h(s: &str, w: f64) -> f64 {
    text_h(&astr(s, &basis_font(), Tok(0, 1.0)), w).max(12.0)
}

pub fn draw_basis(s: &str, t: Tok, x: f64, y: f64, w: f64) {
    let a = astr(s, &basis_font(), t);
    text_box(&a, rect(x, y, w, text_h(&a, w) + 2.0));
}

/// 明细上面一行衬线体的小结（语气接着摘要）。
pub fn detail_summary(id: CardId, m: &DashModel) -> String {
    let zh = m.lang == Lang::Zh;
    let card = |i: usize| &m.cards[i];
    match id {
        CardId::Cpu => {
            let p = m.cpu.groups.first().map_or(0.0, |g| {
                g.cores.iter().map(|c| f64::from(*c)).sum::<f64>() / g.cores.len().max(1) as f64
            });
            let e = m.cpu.groups.get(1).map_or(0.0, |g| {
                g.cores.iter().map(|c| f64::from(*c)).sum::<f64>() / g.cores.len().max(1) as f64
            });
            match (zh, p > e + 5.0) {
                (true, true) => "性能核在干大部分的活，能效核还很空。".into(),
                (true, false) => "负载分得比较均匀。".into(),
                (false, true) => {
                    "The P-cores are carrying the load; the E-cores have room to spare.".into()
                }
                (false, false) => "The load is spread fairly evenly.".into(),
            }
        }
        CardId::Memory => match (zh, card(0).level >= Level::Warn) {
            (true, true) => "内存吃紧，压缩和交换都在工作。".into(),
            (true, false) => "内存还有余量。".into(),
            (false, true) => "Memory is tight; compression and swap are both working.".into(),
            (false, false) => "There's headroom to spare.".into(),
        },
        CardId::Temp => match (zh, card(1).level >= Level::Warn) {
            (true, true) => "有点热，留意一下散热。".into(),
            (true, false) => "各处温度都在舒适区间。".into(),
            (false, true) => "It's warm — keep an eye on it.".into(),
            (false, false) => "Everything is within a comfortable range.".into(),
        },
        CardId::Net => if zh {
            "网络的情况。"
        } else {
            "Here's the network."
        }
        .into(),
        CardId::Disk => match (zh, card(3).level >= Level::Warn) {
            (true, true) => "空间不多了。".into(),
            (true, false) => "空间充足。".into(),
            (false, true) => "Space is running low.".into(),
            (false, false) => "Plenty of space.".into(),
        },
        CardId::Battery => if zh {
            "电池的状况。"
        } else {
            "How the battery is doing."
        }
        .into(),
        CardId::Gpu => match (zh, card(5).level >= Level::Busy) {
            (true, true) => "GPU 正在忙。".into(),
            (true, false) => "GPU 基本闲着。".into(),
            (false, true) => "The GPU is busy.".into(),
            (false, false) => "The GPU is mostly idle.".into(),
        },
        CardId::Procs => if zh {
            "占用最多的几个进程。"
        } else {
            "The busiest processes."
        }
        .into(),
    }
}

/// 有没有数据（没有时显示骨架）。
pub fn loading(m: &DashModel) -> bool {
    m.cpu.value == crate::format::DASH && m.cards.iter().all(|c| c.value == crate::format::DASH)
}

/// 骨架条（墨色）。
pub fn skel(r: NSRect, p: &Palette) {
    fill(r, 3.0, p.inka(if p.dark { 0.10 } else { 0.07 }));
}

#[cfg(test)]
mod tests {
    use super::{OPACITY_KNEE, bg_alpha, glass_alpha, material_alpha};

    #[test]
    fn opacity_slider_mapping() {
        // 0：什么都没有（完全透明）。
        assert_eq!(
            (material_alpha(0), bg_alpha(0.5, 0), glass_alpha(0.3, 0)),
            (0.0, 0.0, 0.0)
        );
        // 拐点（默认）：毛玻璃满、底色和数据区是原来的色调。
        assert_eq!(material_alpha(OPACITY_KNEE), 1.0);
        assert!((bg_alpha(0.5, OPACITY_KNEE) - 0.5).abs() < 1e-9);
        assert!((glass_alpha(0.3, OPACITY_KNEE) - 0.3).abs() < 1e-9);
        // 一半行程：毛玻璃一半。
        assert!((material_alpha(35) - 0.5).abs() < 1e-9);
        // 100：毛玻璃保持，底色接近不透明；越界当 100。
        assert_eq!(material_alpha(100), 1.0);
        assert!((bg_alpha(0.5, 100) - 0.96).abs() < 1e-9);
        assert!((bg_alpha(0.5, 250) - 0.96).abs() < 1e-9);
        // 单调。
        let v: Vec<f64> = (0..=100).map(|s| bg_alpha(0.5, s)).collect();
        assert!(v.windows(2).all(|w| w[1] >= w[0]));
    }
}
