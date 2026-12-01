//! 新版界面的色板、字体和尺寸（docs/design/spec.md 第 2、3 节）。
//! 颜色全部是固定的 sRGB 值，按深浅色各一套，由视图按 effectiveAppearance 选。

use objc2::rc::Retained;
use objc2_app_kit::{
    NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSColor, NSFont, NSFontWeightMedium,
    NSFontWeightRegular, NSFontWeightSemibold,
};
use objc2_foundation::NSArray;

use crate::insight::Level;

/// 一个颜色 token：0xRRGGBB + 不透明度。
#[derive(Clone, Copy)]
pub struct Tok(pub u32, pub f64);

impl Tok {
    pub fn color(self) -> Retained<NSColor> {
        let r = f64::from((self.0 >> 16) & 0xff) / 255.0;
        let g = f64::from((self.0 >> 8) & 0xff) / 255.0;
        let b = f64::from(self.0 & 0xff) / 255.0;
        NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, self.1)
    }
    pub fn alpha(self, a: f64) -> Tok {
        Tok(self.0, a)
    }
}

/// 色板（spec 第 3 节的表与这里一一对应）。
#[derive(Clone, Copy)]
pub struct Palette {
    pub dark: bool,
    pub bg_panel: Tok,
    pub bg_card: Tok,
    pub border: Tok,
    pub border_accent: Tok,
    pub text1: Tok,
    pub text2: Tok,
    pub text3: Tok,
    pub track: Tok,
    pub cyan: Tok,
    pub violet: Tok,
    pub glow: Tok,
    pub ok: Tok,
    pub warn: Tok,
    pub crit: Tok,
    pub bg_desk: Tok,
}

pub const DARK: Palette = Palette {
    dark: true,
    bg_panel: Tok(0x0B0F1A, 0.96),
    bg_card: Tok(0x151B2B, 1.0),
    border: Tok(0xFFFFFF, 0.07),
    border_accent: Tok(0x22D3EE, 0.35),
    text1: Tok(0xE8ECF4, 1.0),
    text2: Tok(0x8A93A6, 1.0),
    text3: Tok(0x5B6478, 1.0),
    track: Tok(0xFFFFFF, 0.08),
    cyan: Tok(0x22D3EE, 1.0),
    violet: Tok(0x8B5CF6, 1.0),
    glow: Tok(0x22D3EE, 0.45),
    ok: Tok(0x34D399, 1.0),
    warn: Tok(0xFBBF24, 1.0),
    crit: Tok(0xF87171, 1.0),
    bg_desk: Tok(0x0B0F1A, 0.62),
};

pub const LIGHT: Palette = Palette {
    dark: false,
    bg_panel: Tok(0xF5F7FB, 0.97),
    bg_card: Tok(0xFFFFFF, 1.0),
    border: Tok(0x0F172A, 0.08),
    border_accent: Tok(0x0891B2, 0.35),
    text1: Tok(0x0F172A, 1.0),
    text2: Tok(0x5B6478, 1.0),
    text3: Tok(0x94A3B8, 1.0),
    track: Tok(0x0F172A, 0.08),
    cyan: Tok(0x0891B2, 1.0),
    violet: Tok(0x7C3AED, 1.0),
    glow: Tok(0x06B6D4, 0.30),
    ok: Tok(0x059669, 1.0),
    warn: Tok(0xD97706, 1.0),
    crit: Tok(0xDC2626, 1.0),
    bg_desk: Tok(0xFFFFFF, 0.62),
};

impl Palette {
    /// 数值/图形的颜色：平时用渐变（这里返回渐变起点），告警级别用状态色。
    pub fn level(&self, l: Level) -> Option<Tok> {
        match l {
            Level::Calm | Level::Busy => None,
            Level::Warn => Some(self.warn),
            Level::Crit => Some(self.crit),
        }
    }
    /// 摘要行状态点的颜色。
    pub fn dot(&self, l: Level) -> Tok {
        match l {
            Level::Calm => self.ok,
            Level::Busy => self.cyan,
            Level::Warn => self.warn,
            Level::Crit => self.crit,
        }
    }
    /// 热力格颜色：5 档（0/25/50/75/100）。
    pub fn heat(&self, step: u8) -> Tok {
        match step {
            0 => self.track,
            25 => self.cyan.alpha(0.35),
            50 => self.cyan.alpha(0.75),
            75 => self.violet.alpha(0.85),
            _ => self.violet,
        }
    }
}

/// 按外观选色板。第二段接入实时界面时使用。
#[allow(dead_code)]
pub fn palette_for(app: &NSAppearance) -> &'static Palette {
    // SAFETY: 读取 AppKit 导出的外观名常量。
    let (aqua, dark) = unsafe { (NSAppearanceNameAqua, NSAppearanceNameDarkAqua) };
    let names = NSArray::from_slice(&[aqua, dark]);
    match app.bestMatchFromAppearancesWithNames(&names) {
        Some(n) if &*n == dark => &DARK,
        _ => &LIGHT,
    }
}

/// 字体：6 种，整个界面共用（CoreText 缓存少）。
pub struct Fonts {
    /// 大号主数值：SF Mono 26 semibold。
    pub hero: Retained<NSFont>,
    /// 卡片主数值：SF Mono 20 medium。
    pub value: Retained<NSFont>,
    /// 正文/摘要：系统 12 regular。
    pub body: Retained<NSFont>,
    /// 标签、单位、副信息：系统 11 medium。
    pub label: Retained<NSFont>,
    /// 明细里的数字：SF Mono 11 regular。
    pub mono_small: Retained<NSFont>,
    /// 桌面窗口小格的数值：SF Mono 13 medium。
    pub mono_mid: Retained<NSFont>,
}

/// 整个进程共用的一套字体（主线程），每次绘制不再新建。
pub fn fonts() -> &'static Fonts {
    thread_local! {
        static F: &'static Fonts = Box::leak(Box::new(make_fonts()));
    }
    F.with(|f| *f)
}

fn make_fonts() -> Fonts {
    // SAFETY: 读取 AppKit 导出的字重常量。
    let (regular, medium, semibold) = unsafe { (NSFontWeightRegular, NSFontWeightMedium, NSFontWeightSemibold) };
    Fonts {
        hero: NSFont::monospacedSystemFontOfSize_weight(26.0, semibold),
        value: NSFont::monospacedSystemFontOfSize_weight(19.0, medium),
        body: NSFont::systemFontOfSize_weight(12.0, regular),
        label: NSFont::systemFontOfSize_weight(11.0, medium),
        mono_small: NSFont::monospacedSystemFontOfSize_weight(11.0, regular),
        mono_mid: NSFont::monospacedSystemFontOfSize_weight(13.0, medium),
    }
}

// ---- 尺寸（pt）----
pub mod size {
    /// 面板宽度。
    pub const PANEL_W: f64 = 320.0;
    /// 面板最大高度（展开一张卡片时），由 dash_draw 的测试保证。
    #[cfg_attr(not(test), allow(dead_code))]
    pub const PANEL_MAX_H: f64 = 680.0;
    /// 面板外边距。
    pub const OUTER: f64 = 14.0;
    /// 卡片间距（网格槽）。
    pub const GAP: f64 = 10.0;
    /// 卡片内边距。
    pub const CARD_PAD: f64 = 12.0;
    /// 面板圆角、卡片圆角、小元件圆角。
    pub const R_PANEL: f64 = 16.0;
    pub const R_CARD: f64 = 12.0;
    pub const R_SMALL: f64 = 3.0;
    /// 摘要卡高度。
    pub const SUMMARY_H: f64 = 58.0;
    /// CPU 卡高度（折叠）。
    pub const CPU_H: f64 = 112.0;
    /// 小卡片高度（折叠）。
    pub const TILE_H: f64 = 90.0;
    /// 底部进程条高度。
    pub const FOOT_H: f64 = 40.0;
    /// 环形仪表直径、线宽。
    pub const RING_D: f64 = 42.0;
    pub const RING_W: f64 = 5.0;
    /// 小卡片里的曲线（与环形仪表同位置）。
    pub const SPARK_TILE_W: f64 = 56.0;
    pub const SPARK_TILE_H: f64 = 32.0;
    /// 细条高度。
    pub const BAR_H: f64 = 4.0;
    /// 热力格边长和间距。
    pub const CELL: f64 = 10.0;
    pub const CELL_GAP: f64 = 4.0;
    /// 明细行高。
    pub const DETAIL_ROW: f64 = 18.0;

    /// 桌面窗口。
    pub const DESK_W: f64 = 248.0;
    pub const DESK_H: f64 = 128.0;
    pub const R_DESK: f64 = 16.0;
}
