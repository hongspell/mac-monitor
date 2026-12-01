//! 「仪器」Instrument：一块精密仪表面板。墨色发丝线把模块分成编号表头（CPU / 01），
//! 里程表数字、刻度盘逐格点亮、示波器小窗、LED 核心柱；陶土橙只用在指针、点亮的刻度和正在变化的数据上。
//! 对照 docs/design/concepts/index.html 的概念 2。

use objc2_app_kit::NSBezierPath;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::*;
use crate::dash::{CARD_ORDER, Card, CardId, DashModel, DeskModel, Viz};
use crate::format::DASH;
use crate::insight::Level;

pub const W_PANEL: f64 = 340.0;
const PAD: f64 = 14.0;
const CELL_H: f64 = 92.0;
const CPU_H: f64 = 124.0;
const FOOT_H: f64 = 36.0;
const ROW: f64 = 17.0;
const DIAL_N: usize = 31;
const DIAL_D: f64 = 58.0;

const TAGS: [(&str, &str); 6] = [
    ("MEM", "02"),
    ("TEMP", "03"),
    ("NET", "04"),
    ("DISK", "05"),
    ("BAT", "06"),
    ("GPU", "07"),
];

fn hair(p: &Palette) -> Tok {
    p.inka(if p.dark { 0.16 } else { 0.14 })
}

fn tag(name: &str, no: &str, p: &Palette, x: f64, y: f64, right: f64) {
    let f = font(Face::Mono, 9.5, W::Medium);
    text(&spaced(name), &f, p.ink3, x, y);
    text_r(no, &f, p.ink2, right, y);
}

/// 等宽小标注加一点字距（用空格模拟 .12em）。
fn spaced(s: &str) -> String {
    s.to_uppercase()
}

#[derive(Default, Clone, Copy)]
struct Lay {
    h: f64,
    display: NSRect,
    voice: NSRect,
    star: NSPoint,
    lamp: NSPoint,
    basis_y: f64,
    cpu: NSRect,
    cpu_detail: Option<NSRect>,
    cells: [NSRect; 6],
    detail: Option<(usize, NSRect)>,
    foot: NSRect,
    procs: Option<NSRect>,
}

#[derive(Default)]
pub struct Panel {
    l: Lay,
    parts: Option<Parts>,
}

struct Parts {
    overlay: Layer,
    star: Star,
    voice: Voice,
    cpu: Odo,
    odos: Vec<Odo>,
    leds: Vec<Layer>,
    cpu_ptr: Layer,
    gpu_ptr: Layer,
    ring: Layer,
    ring_track: Layer,
    dial: Vec<Layer>,
    dial_lit: usize,
    needle: Layer,
    bat: Layer,
    shown: bool,
}

fn voice_font() -> (Retained<NSFont>, Retained<NSFont>) {
    (
        font(Face::Serif, 14.5, W::Regular),
        font(Face::Digits, 14.5, W::Semibold),
    )
}

fn led_rect(cpu: NSRect, i: usize, n: usize) -> NSRect {
    let w = 170.0;
    let x0 = cpu.origin.x + cpu.size.width - PAD - w;
    let gap = 4.0;
    let cw = (w - gap * (n as f64 - 1.0)) / n as f64;
    rect(x0 + i as f64 * (cw + gap), cpu.origin.y + 44.0, cw, 16.0)
}

fn ruler_rect(cpu: NSRect) -> NSRect {
    rect(
        cpu.origin.x + PAD,
        cpu.origin.y + 84.0,
        cpu.size.width - 2.0 * PAD,
        9.0,
    )
}

fn ring_rect(c: NSRect) -> NSRect {
    rect(
        c.origin.x + c.size.width - PAD - 42.0,
        c.origin.y + 26.0,
        42.0,
        42.0,
    )
}

fn dial_rect(c: NSRect) -> NSRect {
    rect(
        c.origin.x + c.size.width - 10.0 - DIAL_D,
        c.origin.y + 24.0,
        DIAL_D,
        DIAL_D,
    )
}

fn bar_rect(c: NSRect) -> NSRect {
    rect(
        c.origin.x + PAD,
        c.origin.y + 61.0,
        c.size.width - 2.0 * PAD,
        6.0,
    )
}

fn gruler_rect(c: NSRect) -> NSRect {
    rect(
        c.origin.x + PAD,
        c.origin.y + 59.0,
        c.size.width - 2.0 * PAD,
        9.0,
    )
}

fn dial_angle(f: f64) -> f64 {
    (-225.0 + 270.0 * f).to_radians()
}

impl Panel {
    fn odo_pos(&self, i: usize) -> NSPoint {
        let c = self.l.cells[i];
        NSPoint::new(c.origin.x + PAD, c.origin.y + 28.0)
    }
}

impl PanelRenderer for Panel {
    fn width(&self) -> f64 {
        W_PANEL
    }

    fn layout(&mut self, m: &DashModel, ex: Option<CardId>, basis: bool) -> f64 {
        let mut l = Lay::default();
        let (vf, nf) = voice_font();
        let vw = W_PANEL - 24.0 - 26.0;
        let a = insight_text(&m.insight.tokens, &vf, LIGHT.ink, &nf, LIGHT.clay);
        let th = text_h(&a, vw).max(20.0) + 3.0;
        let top = 12.0;
        let inner = 12.0 + 10.0 + 8.0;
        let bh = if basis { 18.0 } else { 0.0 };
        l.display = rect(10.0, top - 2.0, W_PANEL - 20.0, inner + th + bh + 14.0);
        l.star = NSPoint::new(12.0 + 13.0 + 6.0, top + 12.0 + 4.5);
        l.lamp = NSPoint::new(W_PANEL - 12.0 - 13.0 - 3.0, top + 12.0 + 4.5);
        l.voice = rect(12.0 + 13.0, top + inner, vw, th);
        l.basis_y = top + inner + th + 4.0;
        let mut y = l.display.origin.y + l.display.size.height + 12.0;
        l.cpu = rect(0.0, y, W_PANEL, CPU_H);
        y += CPU_H;
        if ex == Some(CardId::Cpu) {
            let h = 12.0 + 20.0 + m.cpu.detail.len().div_ceil(2) as f64 * ROW + 10.0;
            l.cpu_detail = Some(rect(0.0, y, W_PANEL, h));
            y += h;
        }
        for row in 0..3 {
            for col in 0..2 {
                let i = row * 2 + col;
                l.cells[i] = rect(col as f64 * W_PANEL / 2.0, y, W_PANEL / 2.0, CELL_H);
            }
            y += CELL_H;
            if let Some(i) = (row * 2..row * 2 + 2).find(|i| ex == Some(CARD_ORDER[*i])) {
                let n = m.cards[i].detail.len();
                let h = 12.0 + 20.0 + n.div_ceil(2) as f64 * ROW + 10.0;
                l.detail = Some((i, rect(0.0, y, W_PANEL, h)));
                y += h;
            }
        }
        l.foot = rect(0.0, y, W_PANEL, FOOT_H);
        y += FOOT_H;
        if ex == Some(CardId::Procs) {
            let h = 8.0 + m.procs.len() as f64 * ROW + 8.0;
            l.procs = Some(rect(0.0, y, W_PANEL, h));
            y += h;
        }
        l.h = y + 2.0;
        self.l = l;
        l.h
    }

    fn draw(&self, m: &DashModel, ex: Option<CardId>, basis: bool, c: &Ctx) {
        let p = c.p;
        let l = &self.l;
        let hl = hair(p);
        panel_base(rect(0.0, 0.0, W_PANEL, l.h), 16.0, c);
        // 状态窗：凹进去的显示窗
        let d = l.display;
        // 内层圆角 = 外层 16 − 内边距 10
        glass(d, 6.0, c);
        let mf = font(Face::Mono, 9.5, W::Medium);
        text(
            "STATUS / 00",
            &mf,
            p.ink3,
            l.star.x + 11.0,
            d.origin.y + 12.0,
        );
        p.lamp(m.insight.level).color().setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect(l.lamp.x - 3.0, l.lamp.y - 3.0, 6.0, 6.0))
            .fill();
        if basis {
            text(
                &m.insight.basis,
                &font(Face::Mono, 9.5, W::Regular),
                p.ink3,
                l.voice.origin.x,
                l.basis_y,
            );
        }
        let loading = super::loading(m);
        if loading {
            skel(
                rect(
                    l.voice.origin.x,
                    l.voice.origin.y + 2.0,
                    l.voice.size.width * 0.9,
                    11.0,
                ),
                p,
            );
        }
        // CPU / 01
        let cp = l.cpu;
        hair_bevel(0.0, cp.origin.y, W_PANEL, p);
        tag("CPU", "01", p, PAD, cp.origin.y + 12.0, W_PANEL - PAD);
        let dw = text_w("0", &font(Face::Mono, 40.0, W::Light)).ceil();
        text(
            "%",
            &font(Face::Mono, 12.0, W::Regular),
            p.ink2,
            PAD + 3.0 * dw + 4.0,
            cp.origin.y + 54.0,
        );
        if loading {
            skel(rect(PAD, cp.origin.y + 30.0, 110.0, 34.0), p);
        }
        // LED 底槽
        let n: usize = m
            .cpu
            .groups
            .iter()
            .map(|g| g.cores.len())
            .sum::<usize>()
            .max(1);
        for i in 0..n {
            fill(led_rect(cp, i, n), 2.0, p.inka(0.08));
        }
        let lr = led_rect(cp, 0, n);
        let sm = font(Face::Mono, 9.0, W::Regular);
        if let Some(g) = m.cpu.groups.first() {
            text(
                &format!("P {}", g.avg.trim_end_matches('%')),
                &sm,
                p.ink3,
                lr.origin.x,
                lr.origin.y + 20.0,
            );
        }
        if let Some(g) = m.cpu.groups.get(1) {
            text_r(
                &format!("E {}", g.avg.trim_end_matches('%')),
                &sm,
                p.ink3,
                cp.size.width - PAD,
                lr.origin.y + 20.0,
            );
        }
        let rr = ruler_rect(cp);
        ruler(rr, m.cpu.total, 51, 5, p, p.data(m.cpu.level));
        for (i, s) in ["0", "25", "50", "75", "100"].iter().enumerate() {
            let x = rr.origin.x + rr.size.width * i as f64 / 4.0;
            let w = text_w(s, &sm);
            text(
                s,
                &sm,
                p.ink3,
                (x - w / 2.0).clamp(rr.origin.x, rr.origin.x + rr.size.width - w),
                rr.origin.y + 18.0,
            );
        }
        if let Some(r) = l.cpu_detail {
            detail_block(r, &detail_summary(CardId::Cpu, m), &m.cpu.detail, c);
        }
        // 6 个表头
        hair_bevel(0.0, l.cells[0].origin.y, W_PANEL, p);
        for (i, card) in m.cards.iter().enumerate() {
            cell(i, card, l.cells[i], c, ex == Some(CARD_ORDER[i]));
        }
        for row in 0..3 {
            let a = l.cells[row * 2];
            hair_bevel(0.0, a.origin.y + CELL_H, W_PANEL, p);
            vline(W_PANEL / 2.0, a.origin.y, CELL_H, hl);
            // 十字定位标（格线交点）
            let (cx, cy) = (W_PANEL / 2.0 + 0.5, a.origin.y + CELL_H + 0.5);
            fill(rect(cx - 4.5, cy - 0.5, 9.0, 1.0), 0.0, p.inka(0.5));
            fill(rect(cx - 0.5, cy - 4.5, 1.0, 9.0), 0.0, p.inka(0.5));
        }
        if let Some((i, r)) = l.detail {
            detail_block(r, &detail_summary(CARD_ORDER[i], m), &m.cards[i].detail, c);
            hline(0.0, r.origin.y + r.size.height, W_PANEL, hl);
        }
        // PROC / 08
        let f = l.foot;
        let ty = f.origin.y + 13.0;
        let w0 = text("PROC / 08", &mf, p.ink3, PAD, ty);
        let mono = font(Face::Mono, 11.0, W::Regular);
        if let Some((name, cpu, mem)) = m.procs.first() {
            let mut x = PAD + w0 + 10.0;
            x += text(
                &short(&name.to_uppercase(), 16),
                &font(Face::Mono, 11.0, W::Medium),
                p.ink,
                x,
                ty - 1.5,
            ) + 8.0;
            x += text(cpu, &mono, p.clay, x, ty - 1.5) + 8.0;
            text(mem, &mono, p.ink2, x, ty - 1.5);
        } else {
            text(DASH, &mono, p.ink2, PAD + w0 + 10.0, ty - 1.5);
        }
        text_r(
            "⋯",
            &font(Face::Sans, 14.0, W::Semibold),
            p.ink2,
            W_PANEL - PAD,
            ty - 4.0,
        );
        if let Some(r) = l.procs {
            hline(0.0, r.origin.y, W_PANEL, hl);
            for (k, (name, cpu, mem)) in m.procs.iter().enumerate() {
                let y = r.origin.y + 8.0 + k as f64 * ROW;
                text(&short(name, 24), &mono, p.ink2, PAD, y);
                text_r(cpu, &mono, p.ink, W_PANEL - PAD - 70.0, y);
                text_r(mem, &mono, p.ink, W_PANEL - PAD, y);
            }
        }
    }

    fn hit(&self, x: f64, y: f64) -> Hit {
        let l = &self.l;
        let inside = |r: &NSRect| {
            x >= r.origin.x
                && x < r.origin.x + r.size.width
                && y >= r.origin.y
                && y < r.origin.y + r.size.height
        };
        if inside(&l.display) {
            return Hit::Summary;
        }
        if inside(&rect(W_PANEL - 40.0, l.foot.origin.y, 40.0, FOOT_H)) {
            return Hit::Options;
        }
        if inside(&l.foot) {
            return Hit::Card(CardId::Procs);
        }
        if inside(&l.cpu) {
            return Hit::Card(CardId::Cpu);
        }
        (0..6)
            .find(|i| inside(&l.cells[*i]))
            .map_or(Hit::None, |i| Hit::Card(CARD_ORDER[i]))
    }

    fn card_rect(&self, id: CardId) -> Option<NSRect> {
        Some(match id {
            CardId::Cpu => self.l.cpu,
            CardId::Procs => self.l.foot,
            other => self.l.cells[CARD_ORDER.iter().position(|c| *c == other)?],
        })
    }

    fn title_mark(&self, id: CardId) -> Option<NSPoint> {
        let r = self.card_rect(id)?;
        Some(NSPoint::new(r.origin.x + PAD, r.origin.y + 25.0))
    }

    fn dirty(&self, a: &DashModel, b: &DashModel) -> Option<Vec<NSRect>> {
        let l = &self.l;
        let mut v = vec![];
        if a.insight.level != b.insight.level || a.insight.basis != b.insight.basis {
            v.push(l.display);
        }
        if a.cpu != b.cpu {
            v.push(l.cpu);
            if let Some(r) = l.cpu_detail {
                v.push(r);
            }
        }
        for i in 0..6 {
            if a.cards[i] != b.cards[i] {
                v.push(l.cells[i]);
                if let Some((di, r)) = l.detail
                    && di == i
                {
                    v.push(r);
                }
            }
        }
        if a.procs != b.procs {
            v.push(l.foot);
            if let Some(r) = l.procs {
                v.push(r);
            }
        }
        Some(v)
    }

    #[allow(clippy::redundant_closure_call)]
    fn attach(&mut self, overlay: &Layer, c: &Ctx) {
        let s = c.scale;
        let mk = |s: f64| -> Option<Parts> {
            let star = Star::new(overlay, s, 6.0)?;
            let voice = Voice::new(overlay, s)?;
            let cpu = Odo::new(overlay, s, font(Face::Mono, 40.0, W::Light), c.p.ink)?;
            let mut odos = vec![];
            for _ in 0..6 {
                odos.push(Odo::new(
                    overlay,
                    s,
                    font(Face::Mono, 24.0, W::Light),
                    c.p.ink,
                )?);
            }
            let cpu_ptr = ca::shape(s)?;
            let gpu_ptr = ca::shape(s)?;
            let ring_track = ca::shape(s)?;
            let ring = ca::shape(s)?;
            let needle = ca::shape(s)?;
            let bat = ca::plain(s)?;
            for l in [&cpu_ptr, &gpu_ptr, &ring_track, &ring, &needle, &bat] {
                ca::add(overlay, l);
            }
            let mut dial = vec![];
            for _ in 0..DIAL_N {
                let t = ca::shape(s)?;
                ca::add(overlay, &t);
                dial.push(t);
            }
            Some(Parts {
                overlay: overlay.clone(),
                star,
                voice,
                cpu,
                odos,
                leds: vec![],
                cpu_ptr,
                gpu_ptr,
                ring,
                ring_track,
                dial,
                dial_lit: usize::MAX,
                needle,
                bat,
                shown: false,
            })
        };
        self.parts = mk(s);
    }

    fn sync(&mut self, m: &DashModel, c: &Ctx, animate: bool) {
        let l = self.l;
        let p = c.p;
        let odo_pos: Vec<NSPoint> = (0..6).map(|i| self.odo_pos(i)).collect();
        let Some(pt) = self.parts.as_mut() else {
            return;
        };
        let loading = super::loading(m);
        // 摘要
        let (vf, nf) = voice_font();
        let a = insight_text(&m.insight.tokens, &vf, p.ink, &nf, p.clay);
        pt.star.place(l.star.x, l.star.y, p.clay);
        let changed = pt.voice.set(&a, l.voice, m.insight.key);
        if changed && animate {
            pt.star.think();
        }
        // CPU
        let cpu_s = if m.cpu.value == DASH {
            "---".to_string()
        } else {
            format!("{:0>3}", m.cpu.value)
        };
        pt.cpu.set(
            &cpu_s,
            PAD,
            l.cpu.origin.y + 30.0,
            p.value(m.cpu.level),
            animate,
        );
        pt.cpu.hide(loading);
        let n: usize = m.cpu.groups.iter().map(|g| g.cores.len()).sum();
        if pt.leds.len() != n {
            for x in pt.leds.drain(..) {
                ca::remove(&x);
            }
            for _ in 0..n {
                if let Some(x) = ca::plain(c.scale) {
                    ca::set_corner_radius(&x, 2.0);
                    ca::add(&pt.overlay, &x);
                    pt.leds.push(x);
                }
            }
        }
        let cores: Vec<u8> = m
            .cpu
            .groups
            .iter()
            .flat_map(|g| g.cores.iter().copied())
            .collect();
        for (i, (led, v)) in pt.leds.iter().zip(&cores).enumerate() {
            let r = led_rect(l.cpu, i, n.max(1));
            let h = r.size.height * f64::from(*v) / 100.0;
            let fr = rect(r.origin.x, r.origin.y + r.size.height - h, r.size.width, h);
            ca::no_actions(|| {
                ca::set_background(
                    led,
                    &p.data(Level::Calm)
                        .a(if *v < 10 { 0.35 } else { 1.0 })
                        .color(),
                );
            });
            set_frame_anim(led, fr, animate);
        }
        // CPU 刻度尺的指针（陶土橙小三角）
        let rr = ruler_rect(l.cpu);
        pointer(&pt.cpu_ptr, rr, m.cpu.total, p.data(m.cpu.level), animate);
        // 6 个表头的数值
        for (i, card) in m.cards.iter().enumerate() {
            let s = if card.value == DASH {
                DASH.to_string()
            } else {
                card.value.clone()
            };
            pt.odos[i].set(&s, odo_pos[i].x, odo_pos[i].y, p.value(card.level), animate);
            pt.odos[i].hide(loading);
        }
        // 内存：实心细环
        let mem = &m.cards[0];
        let rr = ring_rect(l.cells[0]);
        let circle = || {
            let b = NSBezierPath::bezierPath();
            b.appendBezierPathWithArcWithCenter_radius_startAngle_endAngle_clockwise(
                NSPoint::new(rr.size.width / 2.0, rr.size.height / 2.0),
                rr.size.width / 2.0 - 2.0,
                -90.0,
                270.0,
                false,
            );
            b
        };
        ca::no_actions(|| {
            for lay in [&pt.ring_track, &pt.ring] {
                ca::set_frame(lay, rr);
                ca::set_path(lay, &circle());
                ca::set_fill(lay, None);
            }
            ca::set_stroke(&pt.ring_track, Some(&p.inka(0.12).color()), 3.0);
            ca::set_stroke(&pt.ring, Some(&p.data(mem.level).color()), 3.0);
        });
        let f = f64::from(mem.frac());
        if animate {
            ca::with_duration(0.3, || ca::set_stroke_end(&pt.ring, f));
        } else {
            ca::no_actions(|| ca::set_stroke_end(&pt.ring, f));
        }
        // 温度：刻度盘逐格点亮（UI Moments Detent Dial），每格错开 15 ms
        let temp = &m.cards[1];
        let dr = dial_rect(l.cells[1]);
        let tf = f64::from(temp.frac());
        let lit =
            ((tf * (DIAL_N - 1) as f64) + 1e-6).floor() as usize + usize::from(temp.value != DASH);
        let col = p.data(temp.level);
        let (cx, cy, r1) = (DIAL_D / 2.0, DIAL_D / 2.0, DIAL_D / 2.0 - 2.0);
        let r2 = r1 - 7.0;
        let old = if pt.dial_lit == usize::MAX {
            lit
        } else {
            pt.dial_lit
        };
        for (i, t) in pt.dial.iter().enumerate() {
            let a = dial_angle(i as f64 / (DIAL_N - 1) as f64);
            let b = NSBezierPath::bezierPath();
            b.moveToPoint(NSPoint::new(cx + r1 * a.cos(), cy + r1 * a.sin()));
            b.lineToPoint(NSPoint::new(cx + r2 * a.cos(), cy + r2 * a.sin()));
            let on = i < lit;
            ca::no_actions(|| {
                ca::set_frame(t, dr);
                ca::set_path(t, &b);
                ca::set_fill(t, None);
                ca::set_stroke(
                    t,
                    Some(&if on { col } else { p.inka(0.26) }.color()),
                    if i % 5 == 0 { 1.6 } else { 1.1 },
                );
            });
            // 新点亮/熄灭的格子按方向逐个过渡
            if animate && (i < lit) != (i < old) {
                let order = if lit > old { i - old } else { old - 1 - i };
                ca::animate_at(t, "opacity", 0.2, 1.0, 0.12, order as f64 * 0.015, false);
            }
        }
        pt.dial_lit = lit;
        // 指针
        let needle = NSBezierPath::bezierPath();
        needle.moveToPoint(NSPoint::new(DIAL_D / 2.0, DIAL_D / 2.0));
        needle.lineToPoint(NSPoint::new(DIAL_D / 2.0 + (r2 - 4.0), DIAL_D / 2.0));
        needle.appendBezierPathWithOvalInRect(rect(
            DIAL_D / 2.0 - 2.6,
            DIAL_D / 2.0 - 2.6,
            5.2,
            5.2,
        ));
        let ang = dial_angle(tf);
        ca::no_actions(|| {
            // 旋转过的图层不能设 frame：用 bounds + position（中心）。
            ca::set_bounds(&pt.needle, rect(0.0, 0.0, DIAL_D, DIAL_D));
            ca::set_position(
                &pt.needle,
                NSPoint::new(dr.origin.x + DIAL_D / 2.0, dr.origin.y + DIAL_D / 2.0),
            );
            ca::set_path(&pt.needle, &needle);
            ca::set_stroke(&pt.needle, Some(&col.color()), 1.6);
            ca::set_fill(&pt.needle, Some(&col.color()));
        });
        set_rotation(&pt.needle, ang, animate);
        // 电池：横条宽度（回弹）
        let bat = &m.cards[4];
        let br = bar_rect(l.cells[4]);
        ca::no_actions(|| {
            ca::set_corner_radius(&pt.bat, 3.0);
            ca::set_background(&pt.bat, &p.data(bat.level).color());
        });
        let bw =
            (br.size.width * f64::from(bat.frac())).max(if bat.frac() > 0.0 { 6.0 } else { 0.0 });
        set_frame_anim(
            &pt.bat,
            rect(br.origin.x, br.origin.y, bw, br.size.height),
            animate,
        );
        // GPU 刻度尺指针
        pointer(
            &pt.gpu_ptr,
            gruler_rect(l.cells[5]),
            m.cards[5].frac(),
            p.data(m.cards[5].level),
            animate,
        );
        if !pt.shown {
            pt.shown = true;
        }
    }

    fn glass_rects(&self) -> Vec<(NSRect, f64)> {
        let mut v = vec![(self.l.display, 6.0)];
        for r in [self.l.cpu_detail, self.l.detail.map(|d| d.1)]
            .into_iter()
            .flatten()
        {
            v.push((detail_glass(r), 6.0));
        }
        v
    }

    fn opened(&mut self, _m: &DashModel, c: &Ctx) {
        if let Some(pt) = &self.parts
            && c.motion
        {
            pt.voice.stream();
            pt.star.think();
        }
    }

    fn closed(&mut self) {
        if let Some(pt) = &self.parts {
            pt.voice.stop();
            pt.star.stop();
        }
    }
}

fn short(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut o: String = s.chars().take(n - 1).collect();
        o.push('…');
        o
    }
}

/// 一格表头的静态部分（编号、单位、副信息、静态图形）。
fn cell(i: usize, card: &Card, r: NSRect, c: &Ctx, active: bool) {
    let p = c.p;
    let (x, y, w) = (r.origin.x, r.origin.y, r.size.width);
    tag(TAGS[i].0, TAGS[i].1, p, x + PAD, y + 12.0, x + w - PAD);
    if active {
        fill(rect(x + PAD, y + 25.0, 18.0, 1.5), 0.0, p.clay);
    }
    let unit_f = font(Face::Mono, 10.5, W::Regular);
    let big = font(Face::Mono, 24.0, W::Light);
    if card.value == DASH {
        skel(rect(x + PAD, y + 30.0, 60.0, 20.0), p);
    } else {
        let vw: f64 = card
            .value
            .chars()
            .map(|ch| text_w(&ch.to_string(), &big).ceil())
            .sum();
        text(
            card.unit,
            &unit_f,
            p.ink2,
            x + PAD + vw + 3.0,
            y + 28.0 + big.ascender() - unit_f.ascender(),
        );
    }
    let sub_y = y + CELL_H - 12.0 - 12.0;
    let sub_f = font(Face::Mono, 10.5, W::Regular);
    match card.id {
        CardId::Net => {
            // 示波器小窗：发丝网格 + 曲线
            let s = rect(x + PAD, y + 57.0, w - 2.0 * PAD, 16.0);
            for k in 0..=((s.size.width / 12.0) as i32) {
                vline(
                    s.origin.x + k as f64 * 12.0,
                    s.origin.y,
                    s.size.height,
                    p.inka(0.06),
                );
            }
            for k in 0..=2 {
                hline(
                    s.origin.x,
                    s.origin.y + k as f64 * 8.0,
                    s.size.width,
                    p.inka(0.06),
                );
            }
            if let Viz::Hist(h) = &card.viz {
                spark(h, s, p.clay, 1.1);
            }
            text(&card.sub, &sub_f, p.ink2, x + PAD, y + 75.0);
            return;
        }
        CardId::Disk => {
            let n = 20;
            let br = rect(x + PAD, y + 60.0, w - 2.0 * PAD, 8.0);
            let g = 2.0;
            let sw = (br.size.width - g * (n as f64 - 1.0)) / n as f64;
            for k in 0..n {
                let on = (k as f64 + 0.5) / n as f64 <= f64::from(card.frac());
                fill(
                    rect(br.origin.x + k as f64 * (sw + g), br.origin.y, sw, 8.0),
                    1.0,
                    if on { p.ink2 } else { p.inka(0.12) },
                );
            }
        }
        CardId::Battery => fill(bar_rect(r), 3.0, p.inka(0.10)),
        CardId::Gpu => ruler(gruler_rect(r), card.frac(), 34, 5, p, p.data(card.level)),
        CardId::Temp => {
            let dr = dial_rect(r);
            let _ = dr;
        }
        _ => {}
    }
    text(&card.sub, &sub_f, p.ink2, x + PAD, y + 75.0);
    let _ = sub_y;
}

fn detail_block(r: NSRect, summary: &str, rows: &[(String, String)], c: &Ctx) {
    let p = c.p;
    glass(detail_glass(r), 6.0, c);
    text(
        summary,
        &font(Face::Serif, 13.0, W::Regular),
        p.ink,
        PAD,
        r.origin.y + 10.0,
    );
    detail_rows(
        rows,
        c,
        PAD,
        r.origin.y + 32.0,
        W_PANEL - 2.0 * PAD,
        ROW,
        16.0,
    );
}

/// 明细块的玻璃：左右离面板边 10（圆角 6 与外层 16 同心），上下各收 4。
fn detail_glass(r: NSRect) -> NSRect {
    rect(10.0, r.origin.y + 4.0, W_PANEL - 20.0, r.size.height - 8.0)
}

/// 刻度尺下方的小三角指针：x 位置随比例变化（回弹）。
fn pointer(l: &Layer, r: NSRect, frac: f32, t: Tok, animate: bool) {
    let b = NSBezierPath::bezierPath();
    b.moveToPoint(NSPoint::new(3.5, 0.0));
    b.lineToPoint(NSPoint::new(7.0, 5.0));
    b.lineToPoint(NSPoint::new(0.0, 5.0));
    b.closePath();
    let x = r.origin.x + r.size.width * f64::from(frac.clamp(0.0, 1.0)) - 3.5;
    ca::no_actions(|| {
        ca::set_path(l, &b);
        ca::set_fill(l, Some(&t.color()));
        ca::set_stroke(l, None, 0.0);
    });
    set_frame_anim(l, rect(x, r.origin.y + 10.0, 7.0, 5.0), animate);
}

/// 改 frame；`animate` 时用回弹动画从旧位置过去（UI Moments 的回弹）。
fn set_frame_anim(l: &Layer, to: NSRect, animate: bool) {
    // SAFETY: frame 属性读取。
    let from: NSRect = unsafe { objc2::msg_send![&**l, frame] };
    ca::no_actions(|| ca::set_frame(l, to));
    if animate && from.size.width > 0.0 {
        if (from.origin.x - to.origin.x).abs() > 0.1
            || (from.size.width - to.size.width).abs() > 0.1
        {
            ca::animate_at(
                l,
                "position.x",
                from.origin.x + from.size.width / 2.0,
                to.origin.x + to.size.width / 2.0,
                0.28,
                0.0,
                true,
            );
            ca::animate_at(
                l,
                "bounds.size.width",
                from.size.width,
                to.size.width,
                0.28,
                0.0,
                true,
            );
        }
        if (from.origin.y - to.origin.y).abs() > 0.1
            || (from.size.height - to.size.height).abs() > 0.1
        {
            ca::animate_at(
                l,
                "position.y",
                from.origin.y + from.size.height / 2.0,
                to.origin.y + to.size.height / 2.0,
                0.28,
                0.0,
                true,
            );
            ca::animate_at(
                l,
                "bounds.size.height",
                from.size.height,
                to.size.height,
                0.28,
                0.0,
                true,
            );
        }
    }
}

fn set_rotation(l: &Layer, ang: f64, animate: bool) {
    // SAFETY: KVC 读取当前旋转角。
    let cur: f64 = unsafe {
        let v: Option<Retained<objc2_foundation::NSNumber>> = objc2::msg_send![&**l, valueForKeyPath: &*objc2_foundation::NSString::from_str("transform.rotation.z")];
        v.map_or(0.0, |n| n.as_f64())
    };
    ca::no_actions(|| ca::set_kv(l, "transform.rotation.z", ang));
    if animate && (cur - ang).abs() > 1e-3 {
        ca::animate_at(l, "transform.rotation.z", cur, ang, 0.3, 0.0, true);
    }
}

// ================= 桌面窗口 =================

pub const DESK: NSSize = NSSize::new(284.0, 122.0);

#[derive(Default)]
pub struct Desk {
    parts: Option<(Star, Odo, Layer)>,
}

impl DeskRenderer for Desk {
    fn size(&self) -> NSSize {
        DESK
    }

    fn draw(&self, m: &DeskModel, editing: bool, c: &Ctx) {
        let p = c.p;
        let r = rect(0.0, 0.0, DESK.width, DESK.height);
        panel_base(r, 16.0, c);
        stroke(
            r,
            16.0,
            if editing { 2.0 } else { 1.0 },
            if editing { p.clay } else { hair(p) },
        );
        let f = font(Face::Mono, 9.5, W::Medium);
        text("CPU / 01", &f, p.ink3, PAD + 16.0, 12.0);
        p.lamp(m.level).color().setFill();
        NSBezierPath::bezierPathWithOvalInRect(rect(DESK.width - PAD - 6.0, 13.0, 6.0, 6.0)).fill();
        let dw = text_w("0", &font(Face::Mono, 34.0, W::Light)).ceil();
        text(
            "%",
            &font(Face::Mono, 12.0, W::Regular),
            p.ink2,
            PAD + 3.0 * dw + 4.0,
            46.0,
        );
        ruler(
            rect(128.0, 40.0, DESK.width - PAD - 128.0, 9.0),
            m.total,
            29,
            4,
            p,
            p.data(m.cpu_level),
        );
        let top = 74.0;
        hline(0.0, top, DESK.width, hair(p));
        let cw = DESK.width / 4.0;
        let tags = ["MEM", "TEMP", "NET↓", "BAT"];
        let v = font(Face::Mono, 13.0, W::Regular);
        for (i, (_, val, lv, _)) in m.cells.iter().enumerate() {
            let x = i as f64 * cw;
            if i > 0 {
                vline(x, top, DESK.height - top, hair(p));
            }
            text(tags[i], &f, p.ink3, x + 10.0, top + 10.0);
            let s = if i == 2 {
                val.trim_end_matches("/s").to_string()
            } else {
                val.clone()
            };
            text(&s, &v, p.value(*lv), x + 10.0, top + 25.0);
        }
    }

    fn attach(&mut self, overlay: &Layer, c: &Ctx) {
        let s = c.scale;
        self.parts = (|| {
            Some((
                Star::new(overlay, s, 5.0)?,
                Odo::new(overlay, s, font(Face::Mono, 34.0, W::Light), c.p.ink)?,
                ca::shape(s)?,
            ))
        })();
        if let Some((_, _, ptr)) = &self.parts {
            ca::add(overlay, ptr);
        }
    }

    fn sync(&mut self, m: &DeskModel, c: &Ctx, animate: bool) {
        let p = c.p;
        let Some((star, odo, ptr)) = self.parts.as_mut() else {
            return;
        };
        star.place(PAD + 5.0, 16.5, p.clay);
        let s = if m.cpu == DASH {
            "---".to_string()
        } else {
            format!("{:0>3}", m.cpu)
        };
        odo.set(&s, PAD, 30.0, p.value(m.cpu_level), animate);
        pointer(
            ptr,
            rect(128.0, 40.0, DESK.width - PAD - 128.0, 9.0),
            m.total,
            p.data(m.cpu_level),
            animate,
        );
    }

    fn dirty(&self, a: &DeskModel, b: &DeskModel) -> Option<Vec<NSRect>> {
        let mut v = vec![];
        if a.level != b.level || a.total != b.total || a.cpu_level != b.cpu_level {
            v.push(rect(0.0, 0.0, DESK.width, 74.0));
        }
        if a.cells != b.cells {
            v.push(rect(0.0, 74.0, DESK.width, DESK.height - 74.0));
        }
        Some(v)
    }
}
