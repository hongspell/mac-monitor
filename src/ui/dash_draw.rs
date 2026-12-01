//! 新版面板和桌面窗口的静态绘制（docs/design/spec.md）。
//! 第一段只给 `--render-preview` 用：画的是所有动效结束后的“静止帧”。
//! 坐标系是翻转的（y 向下），调用方的视图 isFlipped 必须为真。

use objc2::rc::Retained;
use objc2::AnyThread;
use objc2::runtime::AnyObject;
use objc2_app_kit::{
    NSAttributedStringNSStringDrawing, NSBezierPath, NSColor, NSFont, NSFontAttributeName,
    NSForegroundColorAttributeName, NSGradient, NSGraphicsContext, NSLineCapStyle, NSShadow,
};
use objc2_foundation::{NSAttributedString, NSAttributedStringKey, NSDictionary, NSPoint, NSRect, NSSize, NSString};

use super::theme::{Fonts, Palette, Tok, size::*};
use crate::dash::{Card, CardId, DashModel, DeskModel, Viz};
use crate::format::DASH;

// ---- 基础图元 ----

pub fn rect(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    NSRect::new(NSPoint::new(x, y), NSSize::new(w.max(0.0), h.max(0.0)))
}

fn round(r: NSRect, radius: f64) -> Retained<NSBezierPath> {
    NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, radius, radius)
}

fn fill(r: NSRect, radius: f64, t: Tok) {
    t.color().setFill();
    round(r, radius).fill();
}

fn stroke(r: NSRect, radius: f64, width: f64, t: Tok) {
    let inset = width / 2.0;
    let p = round(rect(r.origin.x + inset, r.origin.y + inset, r.size.width - width, r.size.height - width), radius);
    p.setLineWidth(width);
    t.color().setStroke();
    p.stroke();
}

pub fn lerp(a: Tok, b: Tok, t: f64) -> Retained<NSColor> {
    let ch = |c: u32, s: u32| f64::from((c >> s) & 0xff) / 255.0;
    let mix = |s: u32| ch(a.0, s) + (ch(b.0, s) - ch(a.0, s)) * t;
    NSColor::colorWithSRGBRed_green_blue_alpha(mix(16), mix(8), mix(0), a.1 + (b.1 - a.1) * t)
}

/// 在 f 里临时设置一层柔光（霓虹效果），只用在强调处。
fn with_glow(color: Tok, blur: f64, f: impl FnOnce()) {
    NSGraphicsContext::saveGraphicsState_class();
    let sh = NSShadow::new();
    sh.setShadowBlurRadius(blur);
    sh.setShadowOffset(NSSize::new(0.0, 0.0));
    sh.setShadowColor(Some(&color.color()));
    sh.set();
    f();
    NSGraphicsContext::restoreGraphicsState_class();
}

/// 渐变描边：沿 x 方向把青到紫的渐变画进圆角矩形边框（先裁剪到边框环，再整块填渐变）。
fn gradient_border(r: NSRect, radius: f64, width: f64, a: Tok, b: Tok) {
    NSGraphicsContext::saveGraphicsState_class();
    let outer = round(r, radius);
    let inner = round(
        rect(r.origin.x + width, r.origin.y + width, r.size.width - 2.0 * width, r.size.height - 2.0 * width),
        radius - width,
    );
    outer.appendBezierPath(&inner.bezierPathByReversingPath());
    outer.addClip();
    if let Some(g) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &a.color(), &b.color()) {
        g.drawInRect_angle(r, 0.0);
    }
    NSGraphicsContext::restoreGraphicsState_class();
}

type Attrs = Retained<NSDictionary<NSAttributedStringKey, AnyObject>>;

fn attrs(font: &NSFont, t: Tok) -> Attrs {
    // SAFETY: 读取 AppKit 导出的属性键常量。
    let (kf, kc): (&NSAttributedStringKey, &NSAttributedStringKey) =
        unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
    let c = t.color();
    NSDictionary::from_slices(&[kf, kc], &[font.as_ref() as &AnyObject, c.as_ref() as &AnyObject])
}

fn text(s: &str, font: &NSFont, t: Tok) -> Retained<NSAttributedString> {
    // SAFETY: 属性字典的值类型与键匹配（NSFont、NSColor）。
    unsafe { NSAttributedString::new_with_attributes(&NSString::from_str(s), &attrs(font, t)) }
}

/// 左对齐画字，返回宽度。
fn draw(s: &str, font: &NSFont, t: Tok, x: f64, y: f64) -> f64 {
    let a = text(s, font, t);
    a.drawAtPoint(NSPoint::new(x, y));
    a.size().width
}

fn draw_r(s: &str, font: &NSFont, t: Tok, right: f64, y: f64) -> f64 {
    let a = text(s, font, t);
    let w = a.size().width;
    a.drawAtPoint(NSPoint::new(right - w, y));
    w
}

#[allow(clippy::too_many_arguments)]
/// 主数值 + 小单位，基线对齐（单位用小字、次要色）。返回总宽。
fn value_unit(v: &str, unit: &str, big: &NSFont, small: &NSFont, vt: Tok, ut: Tok, x: f64, y: f64) -> f64 {
    let w = draw(v, big, vt, x, y);
    if unit.is_empty() || v == DASH {
        return w;
    }
    // 两种字号的基线差：大字上沿 y，基线 ≈ y + ascender；小字对齐到同一基线。
    let dy = big.ascender() - small.ascender();
    w + 2.0 + draw(unit, small, ut, x + w + 2.0, y + dy)
}

/// 环形仪表：轨道 + 青→紫渐变弧（48 段插值近似锥形渐变），起点在 12 点钟，顺时针。
/// `level` 为告警色时整段用状态色。
fn ring(cx: f64, cy: f64, d: f64, w: f64, frac: f32, p: &Palette, level: Option<Tok>) {
    let r = (d - w) / 2.0;
    let track = NSBezierPath::bezierPath();
    track.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(NSPoint::new(cx, cy), r, 0.0, 360.0, false);
    track.setLineWidth(w);
    p.track.color().setStroke();
    track.stroke();
    let f = f64::from(frac.clamp(0.0, 1.0));
    if f <= 0.0 {
        return;
    }
    // 翻转坐标系里角度增加是顺时针；-90° 是 12 点钟方向。
    let segs = ((48.0 * f).ceil() as usize).max(1);
    let span = 360.0 * f;
    let glow = level.unwrap_or(p.glow).alpha(if p.dark { 0.55 } else { 0.35 });
    with_glow(glow, 6.0, || {
        for i in 0..segs {
            let a0 = -90.0 + span * i as f64 / segs as f64;
            let a1 = -90.0 + span * (i + 1) as f64 / segs as f64 + if i + 1 < segs { 0.6 } else { 0.0 };
            let seg = NSBezierPath::bezierPath();
            seg.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(NSPoint::new(cx, cy), r, a0, a1, false);
            seg.setLineWidth(w);
            let cap = if i == 0 || i + 1 == segs { NSLineCapStyle::Round } else { NSLineCapStyle::Butt };
            seg.setLineCapStyle(cap);
            match level {
                Some(t) => t.color().setStroke(),
                None => lerp(p.cyan, p.violet, (i as f64 + 0.5) / segs as f64 * f).setStroke(),
            }
            seg.stroke();
        }
    });
}

/// 细条：轨道 + 渐变填充。
fn bar(x: f64, y: f64, w: f64, frac: f32, p: &Palette, level: Option<Tok>) {
    fill(rect(x, y, w, BAR_H), BAR_H / 2.0, p.track);
    let fw = (w * f64::from(frac.clamp(0.0, 1.0))).max(if frac > 0.0 { BAR_H } else { 0.0 });
    if fw <= 0.0 {
        return;
    }
    let r = rect(x, y, fw, BAR_H);
    match level {
        Some(t) => fill(r, BAR_H / 2.0, t),
        None => {
            if let Some(g) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &p.cyan.color(), &p.violet.color()) {
                g.drawInBezierPath_angle(&round(r, BAR_H / 2.0), 0.0);
            }
        }
    }
}

/// 平滑曲线（Catmull-Rom 转三次贝塞尔）上的点。
pub fn spark_points(v: &[f32], x: f64, y: f64, w: f64, h: f64) -> Vec<NSPoint> {
    let n = crate::store::HISTORY_LEN as f64 - 1.0;
    let step = w / n;
    let x0 = x + w - step * (v.len() as f64 - 1.0);
    v.iter()
        .enumerate()
        .map(|(i, f)| NSPoint::new(x0 + step * i as f64, y + h - 1.0 - (h - 2.0) * f64::from(f.clamp(0.0, 1.0))))
        .collect()
}

pub fn curve_to(path: &NSBezierPath, pts: &[NSPoint], i: usize) {
    let p0 = pts[i.saturating_sub(1)];
    let p1 = pts[i];
    let p2 = pts[i + 1];
    let p3 = pts[(i + 2).min(pts.len() - 1)];
    let c1 = NSPoint::new(p1.x + (p2.x - p0.x) / 6.0, p1.y + (p2.y - p0.y) / 6.0);
    let c2 = NSPoint::new(p2.x - (p3.x - p1.x) / 6.0, p2.y - (p3.y - p1.y) / 6.0);
    path.curveToPoint_controlPoint1_controlPoint2(p2, c1, c2);
}

/// 迷你曲线：渐变面积填充（上浓下淡）+ 青→紫渐变描边；`glow` 只在面板 CPU 卡里开。
fn spark(v: &[f32], x: f64, y: f64, w: f64, h: f64, p: &Palette, glow: bool) {
    if v.len() < 2 {
        return;
    }
    let pts = spark_points(v, x, y, w, h);
    // 面积
    let area = NSBezierPath::bezierPath();
    area.moveToPoint(NSPoint::new(pts[0].x, y + h));
    area.lineToPoint(pts[0]);
    for i in 0..pts.len() - 1 {
        curve_to(&area, &pts, i);
    }
    area.lineToPoint(NSPoint::new(pts[pts.len() - 1].x, y + h));
    area.closePath();
    NSGraphicsContext::saveGraphicsState_class();
    area.addClip();
    let top = p.cyan.alpha(if p.dark { 0.30 } else { 0.22 });
    if let Some(g) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &top.color(), &p.cyan.alpha(0.0).color()) {
        g.drawFromPoint_toPoint_options(NSPoint::new(x, y), NSPoint::new(x, y + h), objc2_app_kit::NSGradientDrawingOptions(0));
    }
    NSGraphicsContext::restoreGraphicsState_class();
    // 描边：每段按 x 位置插值颜色。
    let body = || {
        let n = pts.len() - 1;
        for i in 0..n {
            let seg = NSBezierPath::bezierPath();
            seg.moveToPoint(pts[i]);
            curve_to(&seg, &pts, i);
            seg.setLineWidth(1.6);
            seg.setLineCapStyle(NSLineCapStyle::Round);
            lerp(p.cyan, p.violet, (pts[i].x - x) / w).setStroke();
            seg.stroke();
        }
        // 末端亮点
        let last = pts[pts.len() - 1];
        p.violet.color().setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect(last.x - 2.5, last.y - 2.5, 5.0, 5.0)).fill();
    };
    if glow {
        with_glow(p.glow, 5.0, body);
    } else {
        body();
    }
}

// ---- 面板 ----

/// 小卡片网格里每格的位置（相对面板）：第 i 张（0–5）。
fn tile_origin(i: usize, top: f64) -> (f64, f64) {
    let w = tile_w();
    let col = (i % 2) as f64;
    let row = (i / 2) as f64;
    (OUTER + col * (w + GAP), top + row * (TILE_H + GAP))
}

fn tile_w() -> f64 {
    (PANEL_W - 2.0 * OUTER - GAP) / 2.0
}

fn inner_w() -> f64 {
    PANEL_W - 2.0 * OUTER
}

pub fn tile_id(i: usize) -> CardId {
    [CardId::Memory, CardId::Temp, CardId::Net, CardId::Disk, CardId::Battery, CardId::Gpu][i]
}

fn detail_h(rows: usize) -> f64 {
    if rows == 0 { 0.0 } else { CARD_PAD * 2.0 + rows.div_ceil(2) as f64 * DETAIL_ROW }
}

/// 面板布局：各区域的矩形（与绘制、点击判断、局部重绘共用）。
#[derive(Clone, Copy, PartialEq)]
pub struct Layout {
    pub h: f64,
    pub summary: NSRect,
    pub cpu: NSRect,
    /// CPU 曲线的区域（实时界面里由图层画）。
    pub cpu_spark: NSRect,
    pub tiles: [NSRect; 6],
    /// 展开的小卡片的明细卡：(小卡片序号, 矩形)。
    pub detail: Option<(usize, NSRect)>,
    pub footer: NSRect,
    /// 进程条右端“⋯”的点击区域。
    pub options: NSRect,
}

fn cpu_extra(m: &DashModel) -> f64 {
    8.0 + m.cpu.detail.len().div_ceil(2) as f64 * DETAIL_ROW + 2.0
}

fn procs_extra(m: &DashModel) -> f64 {
    m.procs.len().saturating_sub(1) as f64 * DETAIL_ROW + 6.0
}

pub fn layout(m: &DashModel, expanded: Option<CardId>) -> Layout {
    let w = inner_w();
    let mut y = OUTER;
    let summary = rect(OUTER, y, w, SUMMARY_H);
    y += SUMMARY_H + GAP;
    let ch = CPU_H + if expanded == Some(CardId::Cpu) { cpu_extra(m) } else { 0.0 };
    let cpu = rect(OUTER, y, w, ch);
    let sx = OUTER + 112.0;
    let cpu_spark = rect(sx, y + CARD_PAD, OUTER + w - CARD_PAD - sx, 50.0);
    y += ch + GAP;
    let mut tiles = [NSRect::ZERO; 6];
    let mut detail = None;
    for row in 0..3 {
        for col in 0..2 {
            let i = row * 2 + col;
            let (x, _) = tile_origin(i, 0.0);
            tiles[i] = rect(x, y, tile_w(), TILE_H);
        }
        y += TILE_H + GAP;
        if let Some(i) = (row * 2..row * 2 + 2).find(|i| expanded == Some(tile_id(*i))) {
            let dh = detail_h(m.cards[i].detail.len());
            if dh > 0.0 {
                detail = Some((i, rect(OUTER, y, w, dh)));
                y += dh + GAP;
            }
        }
    }
    let fh = FOOT_H + if expanded == Some(CardId::Procs) { procs_extra(m) } else { 0.0 };
    let footer = rect(OUTER, y, w, fh);
    let options = rect(OUTER + w - 34.0, y, 34.0, FOOT_H);
    y += fh + OUTER;
    Layout { h: y, summary, cpu, cpu_spark, tiles, detail, footer, options }
}

/// 面板高度（与绘制同一套布局）。
pub fn panel_height(m: &DashModel, expanded: Option<CardId>) -> f64 {
    layout(m, expanded).h
}

/// 点击位置对应的卡片（坐标是面板视图的翻转坐标）。
pub fn hit(l: &Layout, x: f64, y: f64) -> Option<CardId> {
    let inside = |r: &NSRect| x >= r.origin.x && x < r.origin.x + r.size.width && y >= r.origin.y && y < r.origin.y + r.size.height;
    if inside(&l.cpu) {
        return Some(CardId::Cpu);
    }
    if inside(&l.footer) {
        return Some(CardId::Procs);
    }
    (0..6).find(|i| inside(&l.tiles[*i])).map(tile_id)
}

/// `live` 为真时不画曲线、环形弧和细条填充（实时界面里由图层画，见 live.rs）。
pub fn draw_panel(m: &DashModel, p: &Palette, f: &Fonts, expanded: Option<CardId>, live: bool) {
    let l = layout(m, expanded);
    // 背景
    fill(rect(0.0, 0.0, PANEL_W, l.h), R_PANEL, p.bg_panel);
    stroke(rect(0.0, 0.0, PANEL_W, l.h), R_PANEL, 1.0, p.border);

    summary(m, p, f, l.summary.origin.y);
    let extra = l.cpu.size.height - CPU_H;
    cpu(m, p, f, l.cpu.origin.y, extra, !live);
    for i in 0..6 {
        tile(&m.cards[i], p, f, l.tiles[i], expanded == Some(tile_id(i)), live);
    }
    if let Some((i, r)) = l.detail {
        detail_card(&m.cards[i].detail, p, f, r.origin.x, r.origin.y, r.size.width, r.size.height);
    }
    footer(m, p, f, l.footer.origin.y, expanded == Some(CardId::Procs));
}

fn card_bg(x: f64, y: f64, w: f64, h: f64, p: &Palette, active: bool) {
    let r = rect(x, y, w, h);
    fill(r, R_CARD, p.bg_card);
    if active {
        gradient_border(r, R_CARD, 1.0, p.cyan.alpha(0.8), p.violet.alpha(0.8));
    } else {
        stroke(r, R_CARD, 1.0, p.border);
    }
}

fn summary(m: &DashModel, p: &Palette, f: &Fonts, y: f64) {
    let x = OUTER;
    let w = inner_w();
    let r = rect(x, y, w, SUMMARY_H);
    fill(r, R_CARD, p.bg_card);
    // 背景柔光：左上角一团很淡的青色（动效版是缓慢呼吸的光晕层）。
    NSGraphicsContext::saveGraphicsState_class();
    round(r, R_CARD).addClip();
    if let Some(g) = NSGradient::initWithStartingColor_endingColor(
        NSGradient::alloc(),
        &p.cyan.alpha(if p.dark { 0.16 } else { 0.10 }).color(),
        &p.violet.alpha(0.0).color(),
    ) {
        g.drawInRect_angle(r, 0.0);
    }
    NSGraphicsContext::restoreGraphicsState_class();
    // 霓虹描边：只有这张卡片有。
    gradient_border(r, R_CARD, 1.0, p.cyan.alpha(0.75), p.violet.alpha(0.75));

    let lv = m.insight.level;
    let dot = p.dot(lv);
    let cy = y + CARD_PAD + 7.0;
    with_glow(dot.alpha(0.9), 6.0, || {
        dot.color().setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect(x + CARD_PAD, cy - 3.5, 7.0, 7.0)).fill();
    });
    draw(lv.headline(), &f.label, dot, x + CARD_PAD + 13.0, y + CARD_PAD);
    draw_r("✦ 智能摘要", &f.label, p.text3, x + w - CARD_PAD, y + CARD_PAD);
    // 放不下时从后往前去掉片段（片段按严重程度排过序，去掉的是最不重要的）。
    let max = w - 2.0 * CARD_PAD;
    let mut segs: Vec<&str> = m.insight.text.split(" · ").collect();
    let mut line = segs.join(" · ");
    while segs.len() > 1 && text(&line, &f.body, p.text1).size().width > max {
        segs.pop();
        line = segs.join(" · ");
    }
    draw(&line, &f.body, p.text1, x + CARD_PAD, y + CARD_PAD + 20.0);
}

fn cpu(m: &DashModel, p: &Palette, f: &Fonts, y: f64, extra: f64, with_spark: bool) {
    let x = OUTER;
    let w = inner_w();
    card_bg(x, y, w, CPU_H + extra, p, extra > 0.0);
    let c = &m.cpu;
    draw("CPU", &f.label, p.text2, x + CARD_PAD, y + CARD_PAD);
    let vt = p.level(c.level).unwrap_or(p.text1);
    value_unit(&c.value, "%", &f.hero, &f.label, vt, p.text2, x + CARD_PAD, y + CARD_PAD + 16.0);
    // 迷你曲线：右侧 60%。
    if with_spark {
        let sx = x + 112.0;
        spark(&c.history, sx, y + CARD_PAD, x + w - CARD_PAD - sx, 50.0, p, true);
    }
    // 性能核 / 能效核：各一个平均值 + 一排热力格。
    let gy = y + 70.0;
    let half = (w - 2.0 * CARD_PAD) / 2.0;
    for (gi, g) in c.groups.iter().take(2).enumerate() {
        let gx = x + CARD_PAD + gi as f64 * half;
        let lw = draw(g.label, &f.label, p.text2, gx, gy);
        draw(&g.avg, &f.mono_small, p.text1, gx + lw + 6.0, gy);
        for (k, s) in g.cells.iter().enumerate() {
            let cx = gx + k as f64 * (CELL + CELL_GAP);
            fill(rect(cx, gy + 18.0, CELL, CELL), R_SMALL, p.heat(*s));
        }
    }
    if extra > 0.0 {
        let dy = y + CPU_H - 4.0;
        divider(x + CARD_PAD, dy, w - 2.0 * CARD_PAD, p);
        detail_rows(&c.detail, p, f, x + CARD_PAD, dy + 8.0, w - 2.0 * CARD_PAD);
    }
}

fn divider(x: f64, y: f64, w: f64, p: &Palette) {
    p.border.color().setFill();
    NSBezierPath::fillRect(rect(x, y, w, 1.0));
}

/// 把“313 GB”拆成数字和单位。
fn split_unit(c: &Card) -> (&str, &str) {
    if !c.unit.is_empty() {
        return (&c.value, c.unit);
    }
    match c.value.split_once(' ') {
        Some((v, u)) => (v, u),
        None => (&c.value, ""),
    }
}

/// 小卡片里图形的位置（相对面板）：环形仪表外接正方形、曲线区域、细条轨道。
pub fn tile_ring_rect(t: NSRect) -> NSRect {
    let (x, y, w) = (t.origin.x, t.origin.y, t.size.width);
    rect(x + w - CARD_PAD - RING_D, y + CARD_PAD + 16.0, RING_D, RING_D)
}
pub fn tile_spark_rect(t: NSRect) -> NSRect {
    let (x, y, w) = (t.origin.x, t.origin.y, t.size.width);
    let cy = y + CARD_PAD + 16.0 + RING_D / 2.0;
    rect(x + w - CARD_PAD - SPARK_TILE_W, cy - SPARK_TILE_H / 2.0, SPARK_TILE_W, SPARK_TILE_H)
}
pub fn tile_bar_rect(t: NSRect) -> NSRect {
    let (x, y, w) = (t.origin.x, t.origin.y, t.size.width);
    rect(x + CARD_PAD, y + TILE_H - CARD_PAD - 24.0, w - 2.0 * CARD_PAD, BAR_H)
}

/// `live` 为真时只画轨道，弧、细条填充和曲线由图层画（live.rs）。
fn tile(c: &Card, p: &Palette, f: &Fonts, t: NSRect, active: bool, live: bool) {
    let (x, y, w) = (t.origin.x, t.origin.y, t.size.width);
    card_bg(x, y, w, TILE_H, p, active);
    let lv = p.level(c.level);
    draw(c.title, &f.label, p.text2, x + CARD_PAD, y + CARD_PAD);
    // 右上角展开箭头。
    draw_r(if active { "⌃" } else { "⌄" }, &f.label, p.text3, x + w - CARD_PAD, y + CARD_PAD - 2.0);
    let (v, u) = split_unit(c);
    let vy = y + CARD_PAD + 16.0;
    value_unit(v, u, &f.value, &f.label, lv.unwrap_or(p.text1), p.text2, x + CARD_PAD, vy);
    let sub_y = y + TILE_H - CARD_PAD - 14.0;
    match &c.viz {
        Viz::Ring(fr) => {
            let r = tile_ring_rect(t);
            let (cx, cy) = (r.origin.x + RING_D / 2.0, r.origin.y + RING_D / 2.0);
            ring(cx, cy, RING_D, RING_W, if live { 0.0 } else { *fr }, p, lv);
        }
        // 曲线与环形仪表同一位置：右侧、垂直居中，带面积填充和柔光。
        Viz::Spark(h) if !live => {
            let r = tile_spark_rect(t);
            spark(h, r.origin.x, r.origin.y, r.size.width, r.size.height, p, true)
        }
        Viz::Bar(fr) => {
            let r = tile_bar_rect(t);
            bar(r.origin.x, r.origin.y, r.size.width, if live { 0.0 } else { *fr }, p, lv)
        }
        _ => {}
    }
    draw(&c.sub, &f.label, p.text2, x + CARD_PAD, sub_y);
}

fn detail_rows(rows: &[(String, String)], p: &Palette, f: &Fonts, x: f64, y: f64, w: f64) {
    let colw = (w - GAP) / 2.0;
    for (i, (k, v)) in rows.iter().enumerate() {
        let cx = x + (i % 2) as f64 * (colw + GAP);
        let ry = y + (i / 2) as f64 * DETAIL_ROW;
        draw(k, &f.label, p.text2, cx, ry);
        draw_r(v, &f.mono_small, p.text1, cx + colw, ry);
    }
}

fn detail_card(rows: &[(String, String)], p: &Palette, f: &Fonts, x: f64, y: f64, w: f64, h: f64) {
    fill(rect(x, y, w, h), R_CARD, p.bg_card.alpha(if p.dark { 0.6 } else { 0.7 }));
    stroke(rect(x, y, w, h), R_CARD, 1.0, p.border_accent);
    detail_rows(rows, p, f, x + CARD_PAD, y + CARD_PAD, w - 2.0 * CARD_PAD);
}

fn footer(m: &DashModel, p: &Palette, f: &Fonts, y: f64, expanded: bool) {
    let x = OUTER;
    let w = inner_w();
    let extra = if expanded { procs_extra(m) } else { 0.0 };
    card_bg(x, y, w, FOOT_H + extra, p, expanded);
    let ty = y + (FOOT_H - 15.0) / 2.0;
    let lw = draw("主要进程", &f.label, p.text2, x + CARD_PAD, ty);
    // 右端：“⋯”设置按钮（真实界面里是 NSButton）。
    draw_r("⋯", &f.body, p.text2, x + w - CARD_PAD, ty - 1.0);
    let right = x + w - CARD_PAD - 22.0;
    let rows: &[(String, String, String)] = if expanded { &m.procs } else { m.procs.get(..1).unwrap_or(&[]) };
    if rows.is_empty() {
        draw(DASH, &f.body, p.text1, x + CARD_PAD + lw + 12.0, ty - 1.0);
    }
    for (i, (name, cpu, mem)) in rows.iter().enumerate() {
        let ry = ty - 1.0 + i as f64 * DETAIL_ROW;
        draw(name, &f.body, p.text1, x + CARD_PAD + lw + 12.0, ry);
        let cw = draw_r(cpu, &f.mono_small, if i == 0 { p.cyan } else { p.text1 }, right - 64.0, ry + 1.0);
        let _ = cw;
        draw_r(mem, &f.mono_small, p.text2, right, ry + 1.0);
    }
}

// ---- 桌面窗口 ----

/// 预览专用的假壁纸：深色是深蓝到紫，浅色是浅灰蓝到浅紫。
pub fn fake_wallpaper(r: NSRect, dark: bool) {
    let (a, b) = if dark { (Tok(0x1E2A4A, 1.0), Tok(0x3B1F4F, 1.0)) } else { (Tok(0xC9D6EA, 1.0), Tok(0xE6D5F2, 1.0)) };
    if let Some(g) = NSGradient::initWithStartingColor_endingColor(NSGradient::alloc(), &a.color(), &b.color()) {
        g.drawInRect_angle(r, 30.0);
    }
}

/// 平移坐标系后执行 f。
pub fn translate(dx: f64, dy: f64, f: impl FnOnce()) {
    NSGraphicsContext::saveGraphicsState_class();
    let t = objc2_foundation::NSAffineTransform::transform();
    t.translateXBy_yBy(dx, dy);
    objc2_app_kit::NSAffineTransformNSAppKitAdditions::concat(&*t);
    f();
    NSGraphicsContext::restoreGraphicsState_class();
}

/// 桌面窗口曲线的区域。
pub const DESK_SPARK: NSRect = NSRect::new(NSPoint::new(104.0, 16.0), NSSize::new(DESK_W - 14.0 - 104.0, 42.0));

/// `live` 为真时不画曲线（由图层画）。
pub fn draw_desk(m: &DeskModel, p: &Palette, f: &Fonts, editing: bool, live: bool) {
    let r = rect(0.0, 0.0, DESK_W, DESK_H);
    fill(r, R_DESK, if editing { p.bg_desk.alpha(0.9) } else { p.bg_desk });
    // 品牌细描边：常驻、静态；编辑位置时换成 2 pt 完整渐变边框。
    if editing {
        gradient_border(r, R_DESK, 2.0, p.cyan, p.violet);
    } else {
        gradient_border(r, R_DESK, 1.0, p.cyan.alpha(0.35), p.violet.alpha(0.35));
    }
    let pad = 14.0;
    draw("CPU", &f.label, p.text2, pad, pad);
    let vt = p.level(m.cpu_level).unwrap_or(p.text1);
    value_unit(&m.cpu, "%", &f.hero, &f.label, vt, p.text2, pad, pad + 15.0);
    if !live {
        let r = DESK_SPARK;
        spark(&m.history, r.origin.x, r.origin.y, r.size.width, r.size.height, p, false);
    }
    divider(pad, 72.0, DESK_W - 2.0 * pad, p);
    // 4 列等宽，每列左对齐。
    let colw = (DESK_W - 2.0 * pad) / 4.0;
    for (i, (label, value, lv)) in m.cells.iter().enumerate() {
        let x = pad + i as f64 * colw;
        draw(label, &f.label, p.text2, x, 82.0);
        draw(value, &f.mono_mid, p.level(*lv).unwrap_or(p.text1), x, 99.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dash::{dash, typical_snapshot};

    #[test]
    fn heights_within_max_and_hits() {
        let m = dash(&typical_snapshot());
        let base = layout(&m, None);
        assert_eq!(base.h, 558.0);
        for id in [
            CardId::Cpu,
            CardId::Memory,
            CardId::Temp,
            CardId::Net,
            CardId::Disk,
            CardId::Battery,
            CardId::Gpu,
            CardId::Procs,
        ] {
            let l = layout(&m, Some(id));
            assert!(l.h <= PANEL_MAX_H, "{id:?} {}", l.h);
            assert!(l.h >= base.h, "{id:?}");
        }
        let l = layout(&m, Some(CardId::Memory));
        assert!(l.detail.is_some());
        let t = l.tiles[3];
        assert_eq!(hit(&l, t.origin.x + 5.0, t.origin.y + 5.0), Some(CardId::Disk));
        assert_eq!(hit(&l, l.footer.origin.x + 5.0, l.footer.origin.y + 5.0), Some(CardId::Procs));
        assert_eq!(hit(&l, 2.0, 2.0), None);
    }
}
