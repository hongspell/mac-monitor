//! 详情面板的内容视图：自定义 NSView，按 PanelModel 自绘。
//! 只把内容变了的分区标记为需要重绘，绘制时也只排版这些分区（D-025）。
//! （试过每个分区一个子视图：各自的图层缓冲反而让常驻内存多 2 MB，没采用，见 D-026。）
//! 绘制只用系统动态颜色，自动跟随深浅色外观。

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

use crate::view::{PANEL_SECTIONS, PanelModel, panel_dirty_sections};

/// 各分区的纵向范围（上沿、下沿），由测量那一遍算出。
type Spans = [(f64, f64); PANEL_SECTIONS];

pub const WIDTH: f64 = 280.0;
const PAD: f64 = 12.0;
const INNER: f64 = WIDTH - 2.0 * PAD;
const LINE: f64 = 16.0;
const SMALL: f64 = 14.0;
const SECTION_GAP: f64 = 8.0;
const HIST_H: f64 = 26.0;
const CORE_H: f64 = 18.0;
const BAR_H: f64 = 6.0;
const BOTTOM: f64 = 28.0; // 留给“选项”按钮

/// 按模型算面板高度（与绘制共用同一份布局代码，不会对不上）。
pub fn height(m: &PanelModel) -> f64 {
    layout(m, None, &mut [(0.0, 0.0); PANEL_SECTIONS])
}

fn spans(m: &PanelModel) -> Spans {
    let mut s = [(0.0, 0.0); PANEL_SECTIONS];
    layout(m, None, &mut s);
    s
}

pub struct Ivars {
    model: RefCell<PanelModel>,
    spans: RefCell<Spans>,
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
        fn draw_rect(&self, dirty: NSRect) {
            let h = self.bounds().size.height;
            // 背景：不透明的窗口底色圆角矩形 + 细边框（不用毛玻璃）。绘制被裁剪到重绘区域内。
            fill_round(rect(0.0, 0.0, WIDTH, h), 10.0, &NSColor::windowBackgroundColor());
            let border =
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(rect(0.5, 0.5, WIDTH - 1.0, h - 1.0), 10.0, 10.0);
            border.setLineWidth(1.0);
            NSColor::separatorColor().setStroke();
            border.stroke();
            let mut sp = *self.ivars().spans.borrow();
            let st = styles();
            for i in 0..PANEL_SECTIONS {
                let (top, bottom) = sp[i];
                if dirty.origin.y < bottom && top < dirty.origin.y + dirty.size.height {
                    layout(&self.ivars().model.borrow(), Some((i, &st)), &mut sp);
                }
            }
        }
    }
);

impl PanelView {
    pub fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let m = PanelModel::default();
        let frame = NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(WIDTH, height(&m)));
        let sp = spans(&m);
        let this = Self::alloc(mtm).set_ivars(Ivars { model: RefCell::new(m), spans: RefCell::new(sp) });
        // SAFETY: NSView 的 initWithFrame: 签名正确。
        unsafe { msg_send![super(this), initWithFrame: frame] }
    }

    /// 换模型；返回新高度（变了才需要调整面板窗口大小）。
    pub fn set_model(&self, m: PanelModel) -> Option<f64> {
        let old_h = height(&self.ivars().model.borrow());
        let new_h = height(&m);
        let dirty = panel_dirty_sections(&self.ivars().model.borrow(), &m);
        let old_sp = *self.ivars().spans.borrow();
        let sp = spans(&m);
        *self.ivars().model.borrow_mut() = m;
        *self.ivars().spans.borrow_mut() = sp;
        if old_sp != sp {
            // 布局变了（卷或核组数量变化），整体重画。
            self.setFrameSize(NSSize::new(WIDTH, new_h));
            self.setNeedsDisplay(true);
        } else {
            for (i, (top, bottom)) in sp.iter().enumerate() {
                if dirty[i] {
                    self.setNeedsDisplayInRect(rect(0.0, *top, WIDTH, bottom - top));
                }
            }
        }
        (old_h != new_h).then_some(new_h)
    }
}

// ---- 绘制辅助 ----

type Attrs = Retained<NSDictionary<NSAttributedStringKey, AnyObject>>;

/// 一次绘制里用到的 4 种文字样式和强调色：每次重绘只建一次，所有字符串共用（少产生临时对象，D-029）。
struct Styles {
    title: Attrs,
    body: Attrs,
    small: Attrs,
    small2: Attrs,
    accent: Retained<NSColor>,
}

fn attrs(font: &NSFont, color: &NSColor) -> Attrs {
    // SAFETY: 读取 AppKit 导出的属性键常量。
    let (kf, kc): (&NSAttributedStringKey, &NSAttributedStringKey) =
        unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
    NSDictionary::from_slices(&[kf, kc], &[font.as_ref() as &AnyObject, color.as_ref() as &AnyObject])
}

fn styles() -> Styles {
    // SAFETY: 读取 AppKit 导出的字重常量。
    let (regular, semibold) = unsafe { (NSFontWeightRegular, NSFontWeightSemibold) };
    let label = NSColor::labelColor();
    let second = NSColor::secondaryLabelColor();
    let small = NSFont::monospacedDigitSystemFontOfSize_weight(11.0, regular);
    Styles {
        title: attrs(&NSFont::monospacedDigitSystemFontOfSize_weight(13.0, semibold), &label),
        body: attrs(&NSFont::monospacedDigitSystemFontOfSize_weight(13.0, regular), &label),
        small: attrs(&small, &label),
        small2: attrs(&small, &second),
        accent: NSColor::controlAccentColor(),
    }
}

fn text(s: &str, a: &Attrs) -> Retained<NSAttributedString> {
    // SAFETY: 属性字典的值类型与键匹配（NSFont、NSColor）。
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(s), a) }
}

fn draw_left(s: &str, a: &Attrs, x: f64, y: f64) -> f64 {
    let t = text(s, a);
    t.drawAtPoint(NSPoint::new(x, y));
    t.size().width
}

fn draw_right(s: &str, a: &Attrs, right: f64, y: f64) {
    let t = text(s, a);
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

fn label_value(name: &str, value: &str, st: &Styles, x: f64, y: f64) {
    let w = draw_left(name, &st.small2, x, y);
    draw_left(value, &st.small, x + w + 6.0, y);
}

/// 布局 + 绘制。`draw` 为 None 时只测量（算高度和各分区范围，写进 `spans`，不碰任何 AppKit 对象）；
/// 为 Some((i, 样式)) 时只绘制第 i 个分区。
fn layout(m: &PanelModel, draw: Option<(usize, &Styles)>, spans: &mut Spans) -> f64 {
    let show = |i: usize| draw.is_some_and(|(o, _)| o == i);
    let right = PAD + INNER;
    let mid = PAD + INNER / 2.0;
    let mut y = PAD;

    let section_end = |y: &mut f64, on: bool| {
        if on {
            separator(*y + SECTION_GAP / 2.0 - 3.0);
        }
        *y += SECTION_GAP;
    };

    // ---- CPU ----
    let top = 0.0;
    let on = show(0);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("CPU", &st.title, PAD, y);
        draw_right(&m.cpu_total, &st.title, right, y);
        draw_left(&m.cpu_detail, &st.small2, PAD, y + LINE);
        draw_right(&m.load, &st.small2, right, y + LINE);
    }
    y += LINE + SMALL + 4.0;

    // 最近 60 个点的曲线，满宽对应 60 个点。
    if let (true, Some((_, st))) = (on, draw) {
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
            st.accent.setStroke();
            path.stroke();
        }
    }
    y += HIST_H + 6.0;

    for g in &m.groups {
        if let (true, Some((_, st))) = (on, draw) {
            draw_left(&g.title, &st.small2, PAD, y);
            let n = g.cores.len().max(1) as f64;
            let gap = 4.0;
            let w = (INNER - gap * (n - 1.0)) / n;
            for (i, c) in g.cores.iter().enumerate() {
                let x = PAD + i as f64 * (w + gap);
                let cy = y + SMALL;
                fill_round(rect(x, cy, w, CORE_H), 3.0, &NSColor::quaternaryLabelColor());
                let h = CORE_H * f64::from((*c).min(200)) / 200.0;
                if h > 0.5 {
                    fill_round(rect(x, cy + CORE_H - h, w, h), 3.0, &st.accent);
                }
            }
        }
        y += SMALL + CORE_H + 6.0;
    }
    section_end(&mut y, on);
    spans[0] = (top, y);

    // ---- 内存 ----
    let top = y;
    let on = show(1);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("内存", &st.title, PAD, y);
        draw_right(&m.mem_total, &st.body, right, y);
        let by = y + LINE;
        let colors = [NSColor::systemBlueColor(), NSColor::systemOrangeColor(), NSColor::systemPurpleColor()];
        fill_round(rect(PAD, by, INNER, BAR_H), BAR_H / 2.0, &NSColor::quaternaryLabelColor());
        let mut x = PAD;
        for (part, c) in m.mem_parts.iter().zip(&colors) {
            let w = INNER * f64::from((*part).min(200)) / 200.0;
            c.setFill();
            NSBezierPath::fillRect(rect(x, by, w, BAR_H));
            x += w;
        }
        let ly = by + BAR_H + 4.0;
        let mut lx = PAD;
        for (s, c) in m.mem_legend.iter().zip(&colors) {
            fill_round(rect(lx, ly + 4.0, 7.0, 7.0), 3.5, c);
            lx += 10.0;
            lx += draw_left(s, &st.small2, lx, ly) + 10.0;
        }
        draw_left(&m.mem_extra, &st.small2, PAD, ly + SMALL);
        draw_right(&m.pressure, &st.small2, right, ly + SMALL);
    }
    y += LINE + BAR_H + 4.0 + SMALL + SMALL;
    section_end(&mut y, on);
    spans[1] = (top, y);

    // ---- 存储 ----
    let top = y;
    let on = show(2);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("存储", &st.title, PAD, y);
        draw_right(&m.disk_io, &st.small2, right, y + 2.0);
    }
    y += LINE;
    for v in &m.volumes {
        if let (true, Some((_, st))) = (on, draw) {
            draw_left(&v.name, &st.small, PAD, y);
            hbar(PAD, y + SMALL, INNER, v.frac, &NSColor::systemGreenColor());
            draw_left(&v.detail, &st.small2, PAD, y + SMALL + BAR_H + 2.0);
        }
        y += SMALL + BAR_H + 2.0 + SMALL + 4.0;
    }
    y -= 4.0;
    section_end(&mut y, on);
    spans[2] = (top, y);

    // ---- 网络 ----
    let top = y;
    let on = show(3);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("网络", &st.title, PAD, y);
        draw_left(&m.net_rx, &st.body, PAD + 56.0, y);
        draw_left(&m.net_tx, &st.body, mid + 28.0, y);
    }
    y += LINE;
    section_end(&mut y, on);
    spans[3] = (top, y);

    // ---- 温度 ----
    let top = y;
    let on = show(4);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("温度", &st.title, PAD, y);
        draw_right(&m.temp_note, &st.small2, right, y + 2.0);
        for (i, (n, v)) in m.temps.iter().enumerate() {
            let x = if i % 2 == 0 { PAD } else { mid };
            let ry = y + LINE + (i / 2) as f64 * SMALL;
            label_value(n, v, st, x, ry);
        }
        draw_left(&m.thermal_state, &st.small2, PAD, y + LINE + 2.0 * SMALL);
    }
    y += LINE + 3.0 * SMALL;
    section_end(&mut y, on);
    spans[4] = (top, y);

    // ---- GPU 和功耗 ----
    let top = y;
    let on = show(5);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("GPU", &st.title, PAD, y);
        draw_right(&m.gpu, &st.body, right, y);
        hbar(PAD, y + LINE, INNER, m.gpu_frac, &NSColor::systemTealColor());
        draw_left(&m.power, &st.small2, PAD, y + LINE + BAR_H + 4.0);
    }
    y += LINE + BAR_H + 4.0 + SMALL;
    section_end(&mut y, on);
    spans[5] = (top, y);

    // ---- 电池 ----
    let top = y;
    let on = show(6);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("电池", &st.title, PAD, y);
        draw_right(&m.battery, &st.body, right, y);
        hbar(PAD, y + LINE, INNER, m.battery_frac, &NSColor::systemGreenColor());
        draw_left(&m.battery_detail, &st.small2, PAD, y + LINE + BAR_H + 4.0);
    }
    y += LINE + BAR_H + 4.0 + SMALL;
    section_end(&mut y, on);
    spans[6] = (top, y);

    // ---- 进程（按 CPU 前 5）----
    let top = y;
    let on = show(7);
    if let (true, Some((_, st))) = (on, draw) {
        draw_left("进程", &st.title, PAD, y);
        draw_right("CPU     内存", &st.small2, right, y + 2.0);
        for (i, (name, cpu, mem)) in m.procs.iter().enumerate() {
            let ry = y + LINE + i as f64 * SMALL;
            draw_left(name, &st.small, PAD, ry);
            draw_right(cpu, &st.small, right - 64.0, ry);
            draw_right(mem, &st.small2, right, ry);
        }
    }
    y += LINE + m.procs.len() as f64 * SMALL;
    spans[7] = (top, y + BOTTOM);
    y + BOTTOM
}

