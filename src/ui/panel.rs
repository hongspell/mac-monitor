//! 详情面板的内容视图：自定义 NSView，按 PanelModel 自绘。
//! 只在模型变化时 setNeedsDisplay；绘制只用系统动态颜色，自动跟随深浅色外观。

use std::cell::RefCell;

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{DefinedClass, MainThreadOnly, define_class, msg_send};
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBezierPath, NSColor, NSFont, NSFontAttributeName, NSFontWeightRegular,
    NSFontWeightSemibold, NSForegroundColorAttributeName, NSView,
};
use objc2_foundation::{
    MainThreadMarker, NSAttributedString, NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString,
};

use crate::view::PanelModel;

pub const WIDTH: f64 = 300.0;
const PAD: f64 = 14.0;
const INNER: f64 = WIDTH - 2.0 * PAD;
const LINE: f64 = 17.0;
const SMALL: f64 = 15.0;
const SECTION_GAP: f64 = 10.0;
const HIST_H: f64 = 34.0;
const CORE_H: f64 = 26.0;
const BAR_H: f64 = 7.0;
const BOTTOM: f64 = 34.0; // 留给“选项”按钮

/// 按模型算面板高度（与 draw 的布局一致）。
pub fn height(m: &PanelModel) -> f64 {
    let mut h = PAD;
    // CPU：标题、明细、曲线、各组（标题 + 柱）
    h += LINE + SMALL + 4.0 + HIST_H + 6.0;
    h += m.groups.len() as f64 * (SMALL + CORE_H + 6.0);
    h += SECTION_GAP;
    // 内存：标题、条、图例、附加
    h += LINE + BAR_H + 4.0 + SMALL + SMALL + SECTION_GAP;
    // 存储：标题 + 每卷（名字、条、明细）
    h += LINE + m.volumes.len() as f64 * (SMALL + BAR_H + 2.0 + SMALL + 4.0) + SECTION_GAP - 4.0;
    // 网络
    h += LINE + SMALL;
    h + BOTTOM
}

pub struct Ivars {
    model: RefCell<PanelModel>,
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
            draw(&self.ivars().model.borrow());
        }
    }
);

impl PanelView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let m = PanelModel::default();
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, height(&m)));
        let this = Self::alloc(mtm).set_ivars(Ivars { model: RefCell::new(m) });
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// 换模型；返回新高度（变了才需要调整弹出框大小）。
    pub fn set_model(&self, m: PanelModel) -> Option<f64> {
        let old_h = height(&self.ivars().model.borrow());
        let new_h = height(&m);
        *self.ivars().model.borrow_mut() = m;
        self.setNeedsDisplay(true);
        (old_h != new_h).then(|| {
            self.setFrameSize(NSSize::new(WIDTH, new_h));
            new_h
        })
    }
}

// ---- 绘制辅助 ----

struct Fonts {
    title: Retained<NSFont>,
    body: Retained<NSFont>,
    small: Retained<NSFont>,
}

fn fonts() -> Fonts {
    // SAFETY: 读取 AppKit 导出的字重常量。
    let (regular, semibold) = unsafe { (NSFontWeightRegular, NSFontWeightSemibold) };
    Fonts {
        title: NSFont::monospacedDigitSystemFontOfSize_weight(13.0, semibold),
        body: NSFont::monospacedDigitSystemFontOfSize_weight(13.0, regular),
        small: NSFont::monospacedDigitSystemFontOfSize_weight(11.0, regular),
    }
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

fn draw_left(s: &str, font: &NSFont, color: &NSColor, x: f64, y: f64) -> f64 {
    let t = text(s, font, color);
    t.drawAtPoint(NSPoint::new(x, y));
    t.size().width
}

fn draw_right(s: &str, font: &NSFont, color: &NSColor, right: f64, y: f64) {
    let t = text(s, font, color);
    let w = t.size().width;
    t.drawAtPoint(NSPoint::new(right - w, y));
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.0), h.max(0.0)))
}

fn fill_round(r: NSRect, radius: f64, color: &NSColor) {
    color.setFill();
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius).fill();
}

/// 水平条：底色 + 按比例（0–200）填充。
fn hbar(x: f64, y: f64, w: f64, frac: u16, color: &NSColor) {
    fill_round(rect(x, y, w, BAR_H), BAR_H / 2.0, &NSColor::quaternaryLabelColor());
    let fw = w * f64::from(frac.min(200)) / 200.0;
    if fw > 0.5 {
        fill_round(rect(x, y, fw.max(BAR_H), BAR_H), BAR_H / 2.0, color);
    }
}

fn separator(y: f64) {
    NSColor::separatorColor().setFill();
    NSBezierPath::fillRect(rect(PAD, y, INNER, 1.0));
}

fn draw(m: &PanelModel) {
    let f = fonts();
    let label = NSColor::labelColor();
    let second = NSColor::secondaryLabelColor();
    let accent = NSColor::controlAccentColor();
    let right = PAD + INNER;
    let mut y = PAD;

    // 面板背景：不透明的窗口底色圆角矩形 + 细边框（不用毛玻璃）。
    let full = rect(0.0, 0.0, WIDTH, height(m));
    fill_round(full, 10.0, &NSColor::windowBackgroundColor());
    let border = NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(0.5, 0.5, WIDTH - 1.0, height(m) - 1.0), 10.0, 10.0);
    border.setLineWidth(1.0);
    NSColor::separatorColor().setStroke();
    border.stroke();

    // ---- CPU ----
    draw_left("CPU", &f.title, &label, PAD, y);
    draw_right(&m.cpu_total, &f.title, &label, right, y);
    y += LINE;
    draw_left(&m.cpu_detail, &f.small, &second, PAD, y);
    draw_right(&m.load, &f.small, &second, right, y);
    y += SMALL + 4.0;

    // 最近 60 个点的曲线，满宽对应 60 个点。
    fill_round(rect(PAD, y, INNER, HIST_H), 4.0, &NSColor::quaternaryLabelColor().colorWithAlphaComponent(0.5));
    if m.cpu_history.len() >= 2 {
        let step = INNER / (crate::store::HISTORY_LEN as f64 - 1.0);
        let x0 = right - step * (m.cpu_history.len() as f64 - 1.0);
        let path = NSBezierPath::bezierPath();
        for (i, v) in m.cpu_history.iter().enumerate() {
            let p = NSPoint::new(x0 + step * i as f64, y + HIST_H - 2.0 - (HIST_H - 4.0) * f64::from(*v) / 100.0);
            if i == 0 { path.moveToPoint(p) } else { path.lineToPoint(p) }
        }
        path.setLineWidth(1.5);
        accent.setStroke();
        path.stroke();
    }
    y += HIST_H + 6.0;

    for g in &m.groups {
        draw_left(&g.title, &f.small, &second, PAD, y);
        y += SMALL;
        let n = g.cores.len().max(1) as f64;
        let gap = 4.0;
        let w = (INNER - gap * (n - 1.0)) / n;
        for (i, c) in g.cores.iter().enumerate() {
            let x = PAD + i as f64 * (w + gap);
            fill_round(rect(x, y, w, CORE_H), 3.0, &NSColor::quaternaryLabelColor());
            let h = CORE_H * f64::from((*c).min(200)) / 200.0;
            if h > 0.5 {
                fill_round(rect(x, y + CORE_H - h, w, h), 3.0, &accent);
            }
        }
        y += CORE_H + 6.0;
    }
    separator(y + SECTION_GAP / 2.0 - 3.0);
    y += SECTION_GAP;

    // ---- 内存 ----
    draw_left("内存", &f.title, &label, PAD, y);
    draw_right(&m.mem_total, &f.body, &label, right, y);
    y += LINE;
    let colors = [NSColor::systemBlueColor(), NSColor::systemOrangeColor(), NSColor::systemPurpleColor()];
    fill_round(rect(PAD, y, INNER, BAR_H), BAR_H / 2.0, &NSColor::quaternaryLabelColor());
    let mut x = PAD;
    for (part, c) in m.mem_parts.iter().zip(&colors) {
        let w = INNER * f64::from((*part).min(200)) / 200.0;
        c.setFill();
        NSBezierPath::fillRect(rect(x, y, w, BAR_H));
        x += w;
    }
    y += BAR_H + 4.0;
    let mut lx = PAD;
    for (s, c) in m.mem_legend.iter().zip(&colors) {
        fill_round(rect(lx, y + 4.0, 7.0, 7.0), 3.5, c);
        lx += 10.0;
        lx += draw_left(s, &f.small, &second, lx, y) + 10.0;
    }
    y += SMALL;
    draw_left(&m.mem_extra, &f.small, &second, PAD, y);
    draw_right(&m.pressure, &f.small, &second, right, y);
    y += SMALL;
    separator(y + SECTION_GAP / 2.0 - 3.0);
    y += SECTION_GAP;

    // ---- 存储 ----
    draw_left("存储", &f.title, &label, PAD, y);
    y += LINE;
    for v in &m.volumes {
        draw_left(&v.name, &f.small, &label, PAD, y);
        y += SMALL;
        hbar(PAD, y, INNER, v.frac, &NSColor::systemGreenColor());
        y += BAR_H + 2.0;
        draw_left(&v.detail, &f.small, &second, PAD, y);
        y += SMALL + 4.0;
    }
    y -= 4.0;
    separator(y + SECTION_GAP / 2.0 - 3.0);
    y += SECTION_GAP;

    // ---- 网络 ----
    draw_left("网络", &f.title, &label, PAD, y);
    y += LINE;
    draw_left(&m.net_rx, &f.body, &label, PAD, y);
    draw_left(&m.net_tx, &f.body, &label, PAD + INNER / 2.0, y);
}
