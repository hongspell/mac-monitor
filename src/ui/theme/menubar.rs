//! 菜单栏项：按设置的模块和样式画成一张图（D-045）。
//! - 上下叠放：小号等宽大写标签（次要色、加字距）在上，等宽数字的数值在下，单位小一号；两行作为一组整体在菜单栏高度里垂直居中，
//!   标签和数值两列互相居中。组与组之间是自绘的发丝竖线：几何上正好在两组中间，高度是菜单栏的一半、垂直居中。
//! - 图标：每个模块一个自绘的单色小图标（和 ✻ 同一套线条语言）+ 数值。
//! - 极简：0.1 的纯文字，加单字母前缀（C 6% · T 38°），中间的点也是自绘的、在两组正中。
//!
//! 规则：没有动画；只在数值变化时（最快 2 秒一次）重画；宽度按“最宽的值”固定，只在模块或样式变化时改变；
//! 组按实际宽度排、间距处处相等，整行在固定宽度里居中（数字等宽，位数不变时位置不动）。
//! 颜色在绘制时按菜单栏当前的外观（深/浅）取，阈值色（琥珀/砖红）只用在数值上。

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::Bool;
use objc2::{AnyThread, Message};
use objc2_app_kit::{
    NSAppearance, NSAttributedStringNSStringDrawing, NSBezierPath, NSFont, NSImage,
};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::{Face, Palette, Tok, W, astr, font, rect, star_path, text_w};
use crate::format::DASH;
use crate::modules::{Mods, Module};
use crate::view::{Alert, MenuVals};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuStyle {
    #[default]
    Stacked,
    Glyph,
    Minimal,
}

impl MenuStyle {
    pub const ALL: [MenuStyle; 3] = [MenuStyle::Stacked, MenuStyle::Glyph, MenuStyle::Minimal];
    pub fn from_u8(v: u8) -> MenuStyle {
        MenuStyle::ALL
            .get(usize::from(v))
            .copied()
            .unwrap_or_default()
    }
    pub fn to_u8(self) -> u8 {
        self as u8
    }
    pub fn key(self) -> crate::i18n::Key {
        use crate::i18n::Key;
        match self {
            MenuStyle::Stacked => Key::MenuStacked,
            MenuStyle::Glyph => Key::MenuGlyph,
            MenuStyle::Minimal => Key::MenuMinimal,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            MenuStyle::Stacked => "stacked",
            MenuStyle::Glyph => "glyph",
            MenuStyle::Minimal => "minimal",
        }
    }
    /// 组间距（点）。偶数：中线落在整点上，发丝线两侧的空隙严格相等。
    fn gap(self) -> f64 {
        match self {
            // 原来 12 / 10 / 12：几项挨在一起不好分辨（用户反馈），拉开。
            MenuStyle::Stacked => 18.0,
            MenuStyle::Glyph => 16.0,
            MenuStyle::Minimal => 16.0,
        }
    }
}

// ================= 纯几何（可测试） =================

/// 一行的排版：每组的 x、组间分隔物的中心 x、总宽。
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub xs: Vec<f64>,
    pub dividers: Vec<f64>,
    pub width: f64,
}

/// `lead` 是 ✻ 占的宽度；组宽取整，间距是偶数，所以分隔物中心在整点上，左右空隙相等。
pub fn row(lead: f64, widths: &[f64], gap: f64, pad: f64) -> Row {
    let mut x = pad + lead.ceil();
    if !widths.is_empty() {
        x += (gap * 0.5).round();
    }
    let mut xs = Vec::with_capacity(widths.len());
    let mut dividers = vec![];
    for (i, w) in widths.iter().enumerate() {
        if i > 0 {
            dividers.push(x + gap / 2.0);
            x += gap;
        }
        xs.push(x);
        x += w.ceil();
    }
    Row {
        xs,
        dividers,
        width: x + pad,
    }
}

// ================= 内容 =================

/// 一段文字：内容、字体、颜色、字距。
struct Run {
    text: String,
    font: Retained<NSFont>,
    ink: Ink,
    kern: f64,
}

#[derive(Clone, Copy)]
enum Ink {
    Primary,
    Secondary,
    Value(Alert),
}

impl Ink {
    fn tok(self, dark: bool, p: &Palette) -> Tok {
        match self {
            Ink::Primary => {
                if dark {
                    Tok(0xFFFFFF, 0.92)
                } else {
                    Tok(0x000000, 0.86)
                }
            }
            Ink::Secondary => {
                if dark {
                    Tok(0xFFFFFF, 0.55)
                } else {
                    Tok(0x000000, 0.50)
                }
            }
            Ink::Value(Alert::Warn) => p.amber,
            Ink::Value(Alert::Critical) => p.brick,
            Ink::Value(Alert::Normal) => Ink::Primary.tok(dark, p),
        }
    }
}

fn run(text: &str, font: &NSFont, ink: Ink) -> Run {
    Run {
        text: text.into(),
        font: font.retain(),
        ink,
        kern: 0.0,
    }
}

fn runs_w(rs: &[Run]) -> f64 {
    rs.iter().map(run_w).sum()
}

fn run_w(r: &Run) -> f64 {
    text_w(&r.text, &r.font) + r.kern * r.text.chars().count() as f64
}

/// 一个模块的数值：数字 + 小单位（网速是 ↓数 单位 ↑数 单位）。`widest` 时给测宽用的最宽值。
/// `arrows`：网速前面带不带 ↓↑（“图标”样式的图标已经是上下箭头，不再重复）。
fn value_runs_s(
    m: Module,
    v: &MenuVals,
    widest: bool,
    num: &NSFont,
    unit: &NSFont,
    arrows: bool,
) -> Vec<Run> {
    let ink = Ink::Value(v.level(m));
    let pct = |x: Option<i64>, u: &str| -> Vec<Run> {
        match (widest, x) {
            (true, _) => vec![run("100", num, ink), run(u, unit, Ink::Secondary)],
            (false, Some(n)) => vec![run(&n.to_string(), num, ink), run(u, unit, Ink::Secondary)],
            (false, None) => vec![run(DASH, num, Ink::Secondary)],
        }
    };
    match m {
        Module::Cpu => pct(v.cpu, "%"),
        Module::Mem => pct(v.mem, "%"),
        Module::Gpu => pct(v.gpu, "%"),
        Module::Bat => pct(v.bat, "%"),
        Module::Temp => pct(v.temp, "°"),
        Module::Disk => pct(v.disk, "%"),
        Module::Power => {
            let s = match (widest, v.power) {
                (true, _) => Some("88.8".to_string()),
                (false, Some(t)) if t >= 1000 => Some(format!("{}", t / 10)),
                (false, Some(t)) => Some(format!("{}.{}", t / 10, t % 10)),
                (false, None) => None,
            };
            match s {
                Some(s) => vec![run(&s, num, ink), run("W", unit, Ink::Secondary)],
                None => vec![run(DASH, num, Ink::Secondary)],
            }
        }
        Module::Net => {
            let (rx, tx) = match (widest, &v.net) {
                (true, _) => (("888".to_string(), "M"), ("888".to_string(), "M")),
                (false, Some(((a, au), (b, bu)))) => ((a.clone(), *au), (b.clone(), *bu)),
                (false, None) => return vec![run(DASH, num, Ink::Secondary)],
            };
            let (a, b) = if arrows { ("↓", " ↑") } else { ("", " ") };
            vec![
                run(a, unit, Ink::Secondary),
                run(&rx.0, num, ink),
                run(rx.1, unit, Ink::Secondary),
                run(b, unit, Ink::Secondary),
                run(&tx.0, num, ink),
                run(tx.1, unit, Ink::Secondary),
            ]
        }
    }
}

/// 字体：菜单栏字号（通常 13）为基准。
struct Fonts {
    label: Retained<NSFont>,
    num: Retained<NSFont>,
    unit: Retained<NSFont>,
    letter: Retained<NSFont>,
}

fn fonts(style: MenuStyle) -> Fonts {
    let base = NSFont::menuBarFontOfSize(0.0).pointSize();
    match style {
        MenuStyle::Stacked => Fonts {
            // 原来 7.5 / 11 / 8.5（基准 13）：偏小（用户反馈）。两行加起来仍在菜单栏高度以内。
            label: font(Face::Mono, (base - 4.5).max(7.5), W::Medium),
            num: font(Face::Digits, base - 0.5, W::Semibold),
            unit: font(Face::Digits, base - 3.5, W::Medium),
            letter: font(Face::Mono, 7.5, W::Medium),
        },
        MenuStyle::Glyph => Fonts {
            label: font(Face::Mono, 7.5, W::Medium),
            num: font(Face::Digits, base, W::Medium),
            unit: font(Face::Digits, base - 3.0, W::Medium),
            letter: font(Face::Mono, 7.5, W::Medium),
        },
        MenuStyle::Minimal => Fonts {
            label: font(Face::Mono, 7.5, W::Medium),
            num: font(Face::Digits, base, W::Medium),
            unit: font(Face::Digits, base - 2.5, W::Regular),
            letter: font(Face::Mono, base - 2.5, W::Medium),
        },
    }
}

const LABEL_KERN: f64 = 0.6;
const GLYPH: f64 = 12.0;
const STAR: f64 = 14.0;
const PAD: f64 = 4.0;
/// 电量后面的电源记号（闪电 / 插头）：间隙 + 记号宽。位置一直留着，接不接电源菜单栏项都一样宽。
const MARK_GAP: f64 = 2.0;
const MARK_W: f64 = 7.0;
const MARK_H: f64 = 10.0;

fn mark_w(m: Module) -> f64 {
    if m == Module::Bat {
        MARK_GAP + MARK_W
    } else {
        0.0
    }
}

/// 电源记号，左上角 (x, y)：在充电画闪电，接着电源但没在充（充满，或者停在充电上限）画插头。
fn power_mark(x: f64, y: f64, filling: bool, t: Tok) {
    let c = t.color();
    c.setFill();
    c.setStroke();
    if filling {
        let b = NSBezierPath::bezierPath();
        let pts = [
            (4.4, 0.0),
            (0.4, 5.7),
            (3.1, 5.7),
            (2.4, 10.0),
            (6.6, 4.2),
            (3.9, 4.2),
        ];
        for (i, (px, py)) in pts.iter().enumerate() {
            let pt = NSPoint::new(x + px, y + py);
            if i == 0 {
                b.moveToPoint(pt);
            } else {
                b.lineToPoint(pt);
            }
        }
        b.closePath();
        b.fill();
    } else {
        // 两根插脚、插头身、一小段线。
        for px in [2.1, 4.9] {
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
                rect(x + px - 0.6, y + 0.8, 1.2, 3.0),
                0.6,
                0.6,
            )
            .fill();
        }
        NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(
            rect(x + 0.6, y + 3.4, 5.8, 3.6),
            1.4,
            1.4,
        )
        .fill();
        NSBezierPath::fillRect(rect(x + 2.9, y + 6.8, 1.2, 2.6));
    }
}

/// 一组：标签/图标/字母 + 数值。返回 (组宽, 数值宽)。
fn group_w(style: MenuStyle, m: Module, value: &[Run], f: &Fonts) -> f64 {
    let vw = runs_w(value).ceil() + mark_w(m);
    match style {
        MenuStyle::Stacked => {
            let lw = (text_w(m.tag(), &f.label) + LABEL_KERN * m.tag().len() as f64).ceil();
            lw.max(vw)
        }
        MenuStyle::Glyph => GLYPH + 3.0 + vw,
        MenuStyle::Minimal => (text_w(m.letter(), &f.letter) + 3.0).ceil() + vw,
    }
}

/// 固定宽度：每个模块按最宽值测。
/// ✻ 画不画：设置里关掉后平时不画；但一项都没选时只剩它（否则菜单栏项没了），
/// 有告警时也照样出现——出问题的那一项可能根本没显示在菜单栏（D-055）。
pub fn star_shown(v: &MenuVals) -> bool {
    !v.hide_star || v.mods.is_empty() || v.star != Alert::Normal
}

fn lead(star: bool) -> f64 {
    if star { STAR } else { 0.0 }
}

pub fn width(style: MenuStyle, mods: Mods, star: bool) -> f64 {
    // 每次换菜单栏图都会问一次宽度，而它只跟样式、模块和系统菜单栏字号有关：记住上一次的结果。
    /// 样式、模块、有没有 ✻、菜单栏字号 → 宽度。
    type Last = (u8, Mods, bool, f64, f64);
    thread_local! {
        static LAST: std::cell::Cell<Option<Last>> =
            const { std::cell::Cell::new(None) };
    }
    let base = NSFont::menuBarFontOfSize(0.0).pointSize();
    if let Some((s, m, st, b, w)) = LAST.with(|l| l.get())
        && (s, m, st, b) == (style.to_u8(), mods, star, base)
    {
        return w;
    }
    let w = measure_width(style, mods, star);
    LAST.with(|l| l.set(Some((style.to_u8(), mods, star, base, w))));
    w
}

fn measure_width(style: MenuStyle, mods: Mods, star: bool) -> f64 {
    let f = fonts(style);
    let widest = MenuVals {
        mods,
        ..MenuVals::default()
    };
    let ws: Vec<f64> = mods
        .iter()
        .map(|m| {
            group_w(
                style,
                m,
                &value_runs_s(m, &widest, true, &f.num, &f.unit, style != MenuStyle::Glyph),
                &f,
            )
        })
        .collect();
    row(lead(star), &ws, style.gap(), PAD).width
}

// ================= 绘制 =================

fn draw_run(r: &Run, x: f64, baseline: f64, dark: bool, p: &Palette) -> f64 {
    let a = astr(&r.text, &r.font, r.ink.tok(dark, p));
    if r.kern != 0.0 {
        // SAFETY: 读取 AppKit 导出的属性键常量；值是 NSNumber。
        let k = unsafe { objc2_app_kit::NSKernAttributeName };
        let m = objc2_foundation::NSMutableAttributedString::initWithAttributedString(
            objc2_foundation::NSMutableAttributedString::alloc(),
            &a,
        );
        let n = objc2_foundation::NSNumber::new_f64(r.kern);
        // SAFETY: NSKern 的值是 NSNumber。
        unsafe { m.addAttribute_value_range(k, &n, objc2_foundation::NSRange::new(0, m.length())) };
        m.drawAtPoint(NSPoint::new(x, baseline - r.font.ascender()));
    } else {
        a.drawAtPoint(NSPoint::new(x, baseline - r.font.ascender()));
    }
    run_w(r)
}

fn draw_runs(rs: &[Run], x: f64, baseline: f64, dark: bool, p: &Palette) -> f64 {
    let mut cx = x;
    for r in rs {
        cx += draw_run(r, cx, baseline, dark, p);
    }
    cx - x
}

/// 模块图标（12×12，左上角 (x, y)，翻转坐标）。线宽 1.2，和 ✻ 的圆头一致。
fn glyph(m: Module, x: f64, y: f64, v: &MenuVals, t: Tok) {
    let c = t.color();
    c.setStroke();
    c.setFill();
    let line = |pts: &[(f64, f64)]| {
        let b = NSBezierPath::bezierPath();
        b.setLineWidth(1.2);
        b.setLineCapStyle(objc2_app_kit::NSLineCapStyle::Round);
        b.setLineJoinStyle(objc2_app_kit::NSLineJoinStyle::Round);
        for (i, (px, py)) in pts.iter().enumerate() {
            let pt = NSPoint::new(x + px, y + py);
            if i == 0 {
                b.moveToPoint(pt);
            } else {
                b.lineToPoint(pt);
            }
        }
        b.stroke();
    };
    let rrect = |r: NSRect, rad: f64, fill: bool| {
        let b = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, rad, rad);
        b.setLineWidth(1.2);
        if fill {
            b.fill();
        } else {
            b.stroke();
        }
    };
    match m {
        Module::Cpu => {
            rrect(rect(x + 2.6, y + 2.6, 6.8, 6.8), 1.5, false);
            rrect(rect(x + 4.8, y + 4.8, 2.4, 2.4), 0.6, true);
            for k in [4.5, 7.5] {
                line(&[(k, 0.6), (k, 2.0)]);
                line(&[(k, 10.0), (k, 11.4)]);
                line(&[(0.6, k), (2.0, k)]);
                line(&[(10.0, k), (11.4, k)]);
            }
        }
        Module::Mem => {
            for (i, h) in [5.0, 8.0, 6.0, 9.5].iter().enumerate() {
                let bx = x + 1.2 + i as f64 * 2.6;
                rrect(rect(bx, y + 11.0 - h, 1.6, *h), 0.8, true);
            }
        }
        Module::Temp => {
            rrect(rect(x + 4.4, y + 0.8, 3.2, 7.0), 1.6, false);
            NSBezierPath::bezierPathWithOvalInRect(rect(x + 3.2, y + 6.6, 5.6, 5.0)).fill();
        }
        Module::Gpu => {
            for i in 0..3 {
                for j in 0..3 {
                    rrect(
                        rect(x + 1.0 + i as f64 * 3.6, y + 1.0 + j as f64 * 3.6, 2.6, 2.6),
                        0.6,
                        true,
                    );
                }
            }
        }
        Module::Net => {
            line(&[(3.5, 1.0), (3.5, 10.5)]);
            line(&[(1.2, 8.2), (3.5, 10.5), (5.8, 8.2)]);
            line(&[(8.5, 11.0), (8.5, 1.5)]);
            line(&[(6.2, 3.8), (8.5, 1.5), (10.8, 3.8)]);
        }
        Module::Bat => {
            rrect(rect(x + 0.6, y + 3.0, 9.6, 6.0), 1.6, false);
            rrect(rect(x + 10.8, y + 4.8, 1.0, 2.4), 0.4, true);
            let frac = v.bat.map_or(0.0, |b| b.clamp(0, 100) as f64 / 100.0);
            if frac > 0.0 {
                rrect(rect(x + 2.0, y + 4.4, 6.8 * frac, 3.2), 0.6, true);
            }
        }
        Module::Power => {
            let b = NSBezierPath::bezierPath();
            for (i, (px, py)) in [
                (7.2, 0.6),
                (2.4, 6.8),
                (5.6, 6.8),
                (4.6, 11.4),
                (9.6, 5.0),
                (6.4, 5.0),
            ]
            .iter()
            .enumerate()
            {
                let pt = NSPoint::new(x + px, y + py);
                if i == 0 {
                    b.moveToPoint(pt);
                } else {
                    b.lineToPoint(pt);
                }
            }
            b.closePath();
            b.fill();
        }
        Module::Disk => {
            rrect(rect(x + 1.0, y + 2.2, 10.0, 7.6), 2.0, false);
            line(&[(1.6, 6.8), (10.4, 6.8)]);
            NSBezierPath::bezierPathWithOvalInRect(rect(x + 8.0, y + 7.6, 1.4, 1.4)).fill();
        }
    }
}

/// 自绘分隔：上下叠放用发丝竖线（菜单栏一半高、垂直居中，宽 1 物理像素）；极简用居中的小圆点。
fn divider(style: MenuStyle, cx: f64, h: f64, mid: f64, scale: f64, t: Tok) {
    t.color().setFill();
    match style {
        MenuStyle::Stacked => {
            let w = 1.0 / scale;
            NSBezierPath::fillRect(rect(cx - w / 2.0, h / 4.0, w, h / 2.0));
        }
        MenuStyle::Minimal => {
            let d = 2.6;
            NSBezierPath::bezierPathWithOvalInRect(rect(cx - d / 2.0, mid - d / 2.0, d, d)).fill();
        }
        MenuStyle::Glyph => {}
    }
}

/// 在 (0,0)–(w,h) 的翻转坐标里画整行。`dark` 是菜单栏外观。
/// 每组占的宽度（按当前值的实际宽度，组与组挨着排）。
fn group_widths(style: MenuStyle, v: &MenuVals, f: &Fonts) -> Vec<f64> {
    v.mods
        .iter()
        .map(|m| {
            group_w(
                style,
                m,
                &value_runs_s(m, v, false, &f.num, &f.unit, style != MenuStyle::Glyph),
                f,
            )
        })
        .collect()
}

/// 一段文字最左边的“墨”离它的起笔点多远（字形的左侧留白）。等宽数字里的 “1” 左边空得多，
/// 两行左对齐时要按墨迹对，不能按起笔点对，否则 “CPU / 14%” 这种还是差一点。
fn ink_left(r: &Run) -> f64 {
    let a = astr(&r.text, &r.font, Tok(0, 1.0));
    use objc2_app_kit::NSAttributedStringNSExtendedStringDrawing as _;
    let b = a.boundingRectWithSize_options_context(
        NSSize::new(10_000.0, 10_000.0),
        objc2_app_kit::NSStringDrawingOptions::UsesDeviceMetrics,
        None,
    );
    b.origin.x
}

pub fn draw(style: MenuStyle, v: &MenuVals, w: f64, h: f64, dark: bool, scale: f64) {
    let p: &Palette = if dark { &super::DARK } else { &super::LIGHT };
    let f = fonts(style);
    let mods: Vec<Module> = v.mods.iter().collect();
    let values: Vec<Vec<Run>> = mods
        .iter()
        .map(|m| value_runs_s(*m, v, false, &f.num, &f.unit, style != MenuStyle::Glyph))
        .collect();
    let ws = group_widths(style, v, &f);
    let shown = star_shown(v);
    let r = row(lead(shown), &ws, style.gap(), PAD);
    // 整行在固定宽度里居中（取整，文字落在整点上）。
    let off = ((w - r.width) / 2.0).max(0.0).floor();
    // ✻：0.1 的品牌记号，平时陶土橙；有告警时琥珀/砖红——哪怕出问题的那一项没显示在菜单栏（D-055）。
    let sr = 5.2;
    match v.star {
        Alert::Normal => p.clay,
        Alert::Warn => p.amber,
        Alert::Critical => p.brick,
    }
    .color()
    .setStroke();
    if shown {
        let star = star_path(off + PAD + STAR / 2.0, (h / 2.0).round(), sr);
        star.setLineWidth(1.5);
        star.stroke();
    }

    // 数值行的基线：上下叠放时两行一起垂直居中（按大写字高做光学对齐），其余按数字大写字高居中。
    let cap_v = f.num.capHeight();
    let (label_base, value_base) = match style {
        MenuStyle::Stacked => {
            let cap_l = f.label.capHeight();
            // 标签基线到数值大写字顶的距离。原来 2.5，两行贴得太近（用户反馈）。
            let gap = 4.0;
            let top = ((h - (cap_l + gap + cap_v)) / 2.0 * 2.0).round() / 2.0;
            (top + cap_l, top + cap_l + gap + cap_v)
        }
        _ => {
            let b = ((h + cap_v) / 2.0 * 2.0).round() / 2.0;
            (b, b)
        }
    };
    let mid = value_base - cap_v / 2.0;
    let sec = Ink::Secondary.tok(dark, p);
    for (((m, vr), x), gw) in mods.iter().zip(&values).zip(&r.xs).zip(&ws) {
        let x = x + off;
        // 数值画到哪儿为止（电量后面的电源记号接在这里）。
        let end = match style {
            MenuStyle::Stacked => {
                // 标签和数值的墨迹左边对齐在同一条竖线上。原来各自在组里居中：数值后面带一个更小更淡的单位，
                // 眼睛按亮的数字找中心，标签就显得往右歪（用户反馈“CPU 和 14% 是歪的”，D-057）。
                let _ = gw;
                let mut lab = run(m.tag(), &f.label, Ink::Secondary);
                lab.kern = LABEL_KERN;
                let (li, vi) = (ink_left(&lab), vr.first().map_or(0.0, ink_left));
                // 两行里墨迹更靠左的那一行贴着组的左边，另一行往左收一点对上它；量到半个像素。
                let edge = li.min(vi);
                let snap = |v: f64| (v * 2.0).round() / 2.0;
                draw_run(&lab, snap(x - (li - edge)), label_base, dark, p);
                let vx = snap(x - (vi - edge));
                vx + draw_runs(vr, vx, value_base, dark, p)
            }
            MenuStyle::Glyph => {
                let ink = match v.level(*m) {
                    Alert::Normal => Ink::Primary.tok(dark, p).a(0.85),
                    a => Ink::Value(a).tok(dark, p),
                };
                glyph(*m, x, (mid - GLYPH / 2.0).round(), v, ink);
                x + GLYPH + 3.0 + draw_runs(vr, x + GLYPH + 3.0, value_base, dark, p)
            }
            MenuStyle::Minimal => {
                let l = run(m.letter(), &f.letter, Ink::Secondary);
                let lw = (run_w(&l) + 3.0).ceil();
                draw_run(&l, x, value_base, dark, p);
                x + lw + draw_runs(vr, x + lw, value_base, dark, p)
            }
        };
        if *m == Module::Bat && v.charging && v.bat.is_some() {
            power_mark(
                (end + MARK_GAP).round(),
                ((mid - MARK_H / 2.0) * 2.0).round() / 2.0,
                v.filling,
                Ink::Primary.tok(dark, p),
            );
        }
    }
    for d in &r.dividers {
        divider(style, d + off, h, mid, scale, sec.a(sec.1 * 0.8));
    }
}

/// 分隔物的中心 x（和 `draw` 同一套计算；预览里按像素检查用）。
pub fn divider_xs(style: MenuStyle, v: &MenuVals, w: f64) -> Vec<f64> {
    let f = fonts(style);
    let ws = group_widths(style, v, &f);
    let r = row(lead(star_shown(v)), &ws, style.gap(), PAD);
    let off = ((w - r.width) / 2.0).max(0.0).floor();
    r.dividers.iter().map(|d| d + off).collect()
}

/// 菜单栏项的图：用绘制回调，系统按菜单栏当前外观（深/浅）调用它，换壁纸或外观不用我们重画。
pub fn image(style: MenuStyle, v: &MenuVals, w: f64, h: f64) -> Retained<NSImage> {
    image_with(style, v, w, h, None)
}

/// `force_dark`：预览时指定深浅色，不跟随绘制外观。
pub fn image_with(
    style: MenuStyle,
    v: &MenuVals,
    w: f64,
    h: f64,
    force_dark: Option<bool>,
) -> Retained<NSImage> {
    let v = v.clone();
    let handler = RcBlock::new(move |_r: NSRect| -> Bool {
        let dark = force_dark
            .unwrap_or_else(|| super::palette_for(&NSAppearance::currentDrawingAppearance()).dark);
        draw(style, &v, w, h, dark, 2.0);
        Bool::YES
    });
    NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(w, h), true, &handler)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dividers_are_centered_between_groups() {
        // 组宽有小数（文字测宽），间距是偶数：分隔物中心到左组右边、到右组左边的距离严格相等。
        let ws = [27.3, 41.9, 18.0, 33.5];
        for gap in [10.0, 12.0] {
            let r = row(STAR, &ws, gap, PAD);
            assert_eq!(r.dividers.len(), 3);
            for (i, d) in r.dividers.iter().enumerate() {
                let left_end = r.xs[i] + ws[i].ceil();
                let right_start = r.xs[i + 1];
                assert_eq!(d - left_end, right_start - d, "左右空隙相等（第 {i} 条）");
                assert_eq!(d.fract(), 0.0, "中线在整点上");
            }
            // 组的起点都是整点（文字不糊）。
            assert!(r.xs.iter().all(|x| x.fract() == 0.0));
        }
        // ✻ 关掉后：平时不画；全不选或有告警时照样画。
        let hidden = MenuVals {
            mods: Mods::menu_default(),
            hide_star: true,
            ..MenuVals::default()
        };
        assert!(!star_shown(&hidden));
        assert!(star_shown(&MenuVals {
            hide_star: false,
            ..hidden.clone()
        }));
        assert!(star_shown(&MenuVals {
            mods: Mods::NONE,
            ..hidden.clone()
        }));
        assert!(star_shown(&MenuVals {
            star: Alert::Warn,
            ..hidden.clone()
        }));
        assert_eq!(
            row(0.0, &[20.0], 12.0, PAD).xs[0],
            row(STAR, &[20.0], 12.0, PAD).xs[0] - STAR,
            "没有 ✻ 时整行左移一个记号的宽度"
        );
        let empty = row(STAR, &[], 12.0, PAD);
        assert!(empty.xs.is_empty() && empty.dividers.is_empty());
        assert_eq!(empty.width, 2.0 * PAD + STAR, "全不选时只剩 ✻");
    }

    #[test]
    fn styles_roundtrip() {
        for s in MenuStyle::ALL {
            assert_eq!(MenuStyle::from_u8(s.to_u8()), s);
        }
        assert_eq!(MenuStyle::from_u8(9), MenuStyle::Stacked);
    }
}
