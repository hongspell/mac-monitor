//! 「来信」Correspondence：面板是你的 Mac 写给你的一封短信。星芒 + 衬线体的对话，下面是排版驱动的“账目”
//! （没有卡片框，用留白和细点线分隔），结尾附言和署名。对照 docs/design/concepts/index.html 的概念 1。

use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::*;
use crate::dash::{CARD_ORDER, Card, CardId, DashModel, DeskModel, Viz};
use crate::format::DASH;
use crate::i18n::{Key, t, tf};

pub const W_PANEL: f64 = 340.0;
const PAD: f64 = 22.0;
const ROW_H: f64 = 44.0;
const VAL_X: f64 = PAD + 72.0;
const G_W: f64 = 96.0;
const DROW: f64 = 17.0;
/// 账目的顺序：CPU、内存、温度、网络、存储、电池、GPU。
const ORDER: [Option<usize>; 7] = [None, Some(0), Some(1), Some(2), Some(3), Some(4), Some(5)];

#[derive(Default, Clone)]
struct Lay {
    h: f64,
    star: NSPoint,
    voice: NSRect,
    basis_y: f64,
    rule_y: f64,
    rows: [NSRect; 7],
    detail: Option<(usize, NSRect)>,
    ps: NSRect,
    procs: Option<NSRect>,
    sign_y: f64,
}

#[derive(Default)]
pub struct Panel {
    l: Lay,
    parts: Option<(Star, Voice, Vec<Odo>)>,
}

fn voice_font() -> (Retained<NSFont>, Retained<NSFont>) {
    (
        font(Face::Serif, 16.0, W::Regular),
        font(Face::Digits, 16.0, W::Semibold),
    )
}

fn row_card(m: &DashModel, i: usize) -> Option<&Card> {
    ORDER[i].map(|k| &m.cards[k])
}

fn row_id(i: usize) -> CardId {
    ORDER[i].map_or(CardId::Cpu, |k| CARD_ORDER[k])
}

fn ps_text(m: &DashModel) -> String {
    match m.procs.first() {
        Some((n, c, mem)) => format!(
            "{} {}",
            t(m.lang, Key::PostScript),
            tf(m.lang, Key::BusiestFmt, &[n, c, mem])
        ),
        None => format!("{} {}", t(m.lang, Key::PostScript), DASH),
    }
}

/// 摘要区的一层极淡的同材质底：离面板边 10，圆角 6（与外层 16 同心）。
fn summary_glass(l: &Lay) -> NSRect {
    rect(
        10.0,
        l.voice.origin.y - 10.0,
        W_PANEL - 20.0,
        l.rule_y - 6.0 - (l.voice.origin.y - 10.0),
    )
}

impl PanelRenderer for Panel {
    fn width(&self) -> f64 {
        W_PANEL
    }

    fn layout(&mut self, m: &DashModel, ex: Option<CardId>, basis: bool) -> f64 {
        let mut l = Lay::default();
        let (vf, nf) = voice_font();
        let vw = W_PANEL - 2.0 * PAD;
        let th = text_h(
            &insight_text(&m.insight.tokens, &vf, LIGHT.ink, &nf, LIGHT.clay),
            vw,
        )
        .max(24.0)
            + 3.0;
        l.star = NSPoint::new(PAD + 8.0, 26.0);
        l.voice = rect(PAD, 46.0, vw, th);
        l.basis_y = 46.0 + th + 6.0;
        let mut y = 46.0 + th + if basis { 24.0 } else { 0.0 } + 14.0;
        l.rule_y = y;
        y += 4.0;
        let ex_row = ex.and_then(|id| (0..7).find(|i| row_id(*i) == id));
        for i in 0..7 {
            l.rows[i] = rect(PAD, y, W_PANEL - 2.0 * PAD, ROW_H);
            y += ROW_H;
            if ex_row == Some(i) {
                let n = row_card(m, i).map_or(m.cpu.detail.len(), |c| c.detail.len());
                let h = 10.0 + 22.0 + n.div_ceil(2) as f64 * DROW + 8.0;
                l.detail = Some((i, rect(PAD, y, W_PANEL - 2.0 * PAD, h)));
                y += h + 4.0;
            }
        }
        let ps = astr(
            &ps_text(m),
            &font(Face::Serif, 13.5, W::Regular),
            LIGHT.ink2,
        );
        let ph = text_h(&ps, W_PANEL - 2.0 * PAD);
        l.ps = rect(PAD, y + 8.0, W_PANEL - 2.0 * PAD, ph);
        y += 8.0 + ph;
        if ex == Some(CardId::Procs) {
            let h = 6.0 + m.procs.len() as f64 * DROW + 4.0;
            l.procs = Some(rect(PAD, y, W_PANEL - 2.0 * PAD, h));
            y += h;
        }
        l.sign_y = y + 6.0;
        l.h = y + 6.0 + 16.0 + 14.0;
        let h = l.h;
        self.l = l;
        h
    }

    fn draw(&self, m: &DashModel, _ex: Option<CardId>, basis: bool, c: &Ctx) {
        let p = c.p;
        let l = &self.l;
        panel_base(rect(0.0, 0.0, W_PANEL, l.h), 16.0, c);
        glass(summary_glass(l), 6.0, c);
        let head = format!(
            "{} · {}",
            t(m.lang, Key::FromMac),
            if m.lang == crate::i18n::Lang::Zh {
                "刚刚"
            } else {
                "just now"
            }
        );
        text(
            &head.to_uppercase(),
            &font(Face::Sans, 10.5, W::Medium),
            p.ink3,
            PAD + 24.0,
            20.0,
        );
        text_r(
            "⋯",
            &font(Face::Sans, 15.0, W::Semibold),
            p.ink2,
            W_PANEL - PAD,
            16.0,
        );
        if basis {
            text(
                &format!("{} · {}", t(m.lang, Key::Basis), m.insight.basis),
                &font(Face::Mono, 9.5, W::Regular),
                p.ink3,
                PAD,
                l.basis_y,
            );
        }
        let loading = super::loading(m);
        if loading {
            for k in 0..3 {
                skel(
                    rect(
                        PAD,
                        l.voice.origin.y + 4.0 + k as f64 * 24.0,
                        (W_PANEL - 2.0 * PAD) * [0.92, 0.8, 0.56][k],
                        13.0,
                    ),
                    p,
                );
            }
        }
        hline(PAD, l.rule_y, W_PANEL - 2.0 * PAD, p.inka(0.14));
        let lab = font(Face::Sans, 11.0, W::Medium);
        let unit = font(Face::Sans, 12.0, W::Regular);
        let note = font(Face::Serif, 12.5, W::Regular);
        let big = font(Face::Digits, 21.0, W::Light);
        for i in 0..7 {
            let r = l.rows[i];
            let (title, value, u, sub, lv, viz): (
                &str,
                &str,
                &str,
                String,
                crate::insight::Level,
                Viz,
            ) = match row_card(m, i) {
                Some(cd) => (
                    cd.title,
                    &cd.value,
                    cd.unit,
                    cd.sub.clone(),
                    cd.level,
                    cd.viz.clone(),
                ),
                None => (
                    t(m.lang, Key::Cpu),
                    &m.cpu.value,
                    "%",
                    m.cpu
                        .groups
                        .iter()
                        .map(|g| format!("{} {}", g.label, g.avg))
                        .collect::<Vec<_>>()
                        .join(" · "),
                    m.cpu.level,
                    Viz::Hist(m.cpu.history.clone()),
                ),
            };
            text(
                &title.to_uppercase(),
                &lab,
                p.ink2,
                r.origin.x,
                r.origin.y + 11.0,
            );
            if value == DASH {
                skel(rect(VAL_X, r.origin.y + 8.0, 80.0, 18.0), p);
            } else {
                let vw: f64 = text_w(value, &big);
                text(
                    u,
                    &unit,
                    p.ink2,
                    VAL_X + vw + 3.0,
                    r.origin.y + 8.0 + big.ascender() - unit.ascender(),
                );
            }
            text(&sub, &note, p.ink2, VAL_X, r.origin.y + 29.0);
            let g = rect(W_PANEL - PAD - G_W, r.origin.y + 10.0, G_W, 16.0);
            match viz {
                Viz::Hist(h) => spark(&h, g, p.data(lv), 1.3),
                Viz::Frac(f) => {
                    if row_id(i) == CardId::Battery {
                        fill(
                            rect(g.origin.x, g.origin.y + 6.0, G_W, 5.0),
                            2.5,
                            p.inka(0.12),
                        );
                        fill(
                            rect(
                                g.origin.x,
                                g.origin.y + 6.0,
                                (G_W * f64::from(f)).max(5.0),
                                5.0,
                            ),
                            2.5,
                            p.data(lv),
                        );
                    } else {
                        ruler(
                            rect(g.origin.x, g.origin.y + 2.0, G_W, 9.0),
                            f,
                            25,
                            6,
                            p,
                            p.data(lv),
                        );
                        let x = g.origin.x + G_W * f64::from(f);
                        p.data(lv).color().setFill();
                        let tri = objc2_app_kit::NSBezierPath::bezierPath();
                        tri.moveToPoint(NSPoint::new(x, g.origin.y + 12.0));
                        tri.lineToPoint(NSPoint::new(x + 3.5, g.origin.y + 17.0));
                        tri.lineToPoint(NSPoint::new(x - 3.5, g.origin.y + 17.0));
                        tri.closePath();
                        tri.fill();
                    }
                }
                Viz::None => {}
            }
            if i < 6 {
                // 细点线分隔
                let y = r.origin.y + ROW_H - 0.5;
                let mut x = r.origin.x;
                while x < r.origin.x + r.size.width {
                    fill(rect(x, y, 1.0, 1.0), 0.0, p.inka(0.16));
                    x += 3.0;
                }
            }
        }
        if let Some((i, r)) = l.detail {
            glass(r, 6.0, c);
            let rows = row_card(m, i).map_or(&m.cpu.detail, |cd| &cd.detail);
            text(
                &detail_summary(row_id(i), m),
                &font(Face::Serif, 13.0, W::Regular),
                p.ink,
                r.origin.x + 10.0,
                r.origin.y + 9.0,
            );
            detail_rows(
                rows,
                c,
                r.origin.x + 10.0,
                r.origin.y + 32.0,
                r.size.width - 20.0,
                DROW,
                14.0,
            );
        }
        text_box(
            &astr(&ps_text(m), &font(Face::Serif, 13.5, W::Regular), p.ink2),
            l.ps,
        );
        if let Some(r) = l.procs {
            let mono = font(Face::Mono, 11.0, W::Regular);
            for (k, (name, cpu, mem)) in m.procs.iter().enumerate() {
                let y = r.origin.y + 6.0 + k as f64 * DROW;
                text(name, &mono, p.ink2, r.origin.x, y);
                text_r(cpu, &mono, p.ink, r.origin.x + r.size.width - 70.0, y);
                text_r(mem, &mono, p.ink, r.origin.x + r.size.width, y);
            }
        }
        text_r(
            t(m.lang, Key::Signature),
            &font(Face::Serif, 13.0, W::Regular),
            p.ink3,
            W_PANEL - PAD,
            l.sign_y,
        );
    }

    fn hit(&self, x: f64, y: f64) -> Hit {
        let l = &self.l;
        let inside = |r: &NSRect| {
            x >= r.origin.x
                && x < r.origin.x + r.size.width
                && y >= r.origin.y
                && y < r.origin.y + r.size.height
        };
        if inside(&rect(W_PANEL - PAD - 24.0, 8.0, 34.0, 28.0)) {
            return Hit::Options;
        }
        if inside(&rect(0.0, 36.0, W_PANEL, l.rule_y - 36.0)) {
            return Hit::Summary;
        }
        if inside(&l.ps) {
            return Hit::Card(CardId::Procs);
        }
        (0..7)
            .find(|i| inside(&l.rows[*i]))
            .map_or(Hit::None, |i| Hit::Card(row_id(i)))
    }

    fn card_rect(&self, id: CardId) -> Option<NSRect> {
        if id == CardId::Procs {
            return Some(self.l.ps);
        }
        (0..7).find(|i| row_id(*i) == id).map(|i| {
            let r = self.l.rows[i];
            rect(
                r.origin.x - 8.0,
                r.origin.y,
                r.size.width + 16.0,
                r.size.height,
            )
        })
    }

    fn title_mark(&self, id: CardId) -> Option<NSPoint> {
        if id == CardId::Procs {
            return None;
        }
        (0..7)
            .find(|i| row_id(*i) == id)
            .map(|i| NSPoint::new(self.l.rows[i].origin.x, self.l.rows[i].origin.y + 26.0))
    }

    fn dirty(&self, a: &DashModel, b: &DashModel) -> Option<Vec<NSRect>> {
        let l = &self.l;
        let mut v = vec![];
        if a.insight.basis != b.insight.basis {
            v.push(rect(0.0, l.basis_y, W_PANEL, 14.0));
        }
        for (i, ord) in ORDER.iter().enumerate() {
            let changed = match *ord {
                None => a.cpu != b.cpu,
                Some(k) => a.cards[k] != b.cards[k],
            };
            if changed {
                v.push(l.rows[i]);
                if let Some((di, r)) = l.detail
                    && di == i
                {
                    v.push(r);
                }
            }
        }
        if a.procs != b.procs {
            v.push(rect(0.0, l.ps.origin.y, W_PANEL, l.h - l.ps.origin.y));
        }
        Some(v)
    }

    fn attach(&mut self, overlay: &Layer, c: &Ctx) {
        let s = c.scale;
        self.parts = (|| {
            let mut odos = vec![];
            for _ in 0..7 {
                odos.push(Odo::new(
                    overlay,
                    s,
                    font(Face::Digits, 21.0, W::Light),
                    c.p.ink,
                )?);
            }
            Some((Star::new(overlay, s, 8.0)?, Voice::new(overlay, s)?, odos))
        })();
    }

    fn sync(&mut self, m: &DashModel, c: &Ctx, animate: bool) {
        let p = c.p;
        let l = self.l.clone();
        let Some((star, voice, odos)) = self.parts.as_mut() else {
            return;
        };
        star.place(l.star.x, l.star.y, p.clay);
        let (vf, nf) = voice_font();
        if voice.set(
            &insight_text(&m.insight.tokens, &vf, p.ink, &nf, p.clay),
            l.voice,
            m.insight.key,
        ) && animate
        {
            star.think();
        }
        let loading = super::loading(m);
        for (i, odo) in odos.iter_mut().enumerate() {
            let (v, lv) = match row_card(m, i) {
                Some(cd) => (cd.value.clone(), cd.level),
                None => (m.cpu.value.clone(), m.cpu.level),
            };
            odo.set(&v, VAL_X, l.rows[i].origin.y + 8.0, p.value(lv), animate);
            odo.hide(loading || v == DASH);
        }
    }

    fn glass_rects(&self) -> Vec<(NSRect, f64)> {
        let mut v = vec![(summary_glass(&self.l), 6.0)];
        if let Some((_, r)) = self.l.detail {
            v.push((r, 6.0));
        }
        v
    }

    fn opened(&mut self, _m: &DashModel, c: &Ctx) {
        if let Some((star, voice, _)) = &self.parts
            && c.motion
        {
            voice.stream();
            star.think();
        }
    }

    fn closed(&mut self) {
        if let Some((star, voice, _)) = &self.parts {
            voice.stop();
            star.stop();
        }
    }
}

// ================= 桌面窗口 =================

pub const DESK: NSSize = NSSize::new(290.0, 128.0);

#[derive(Default)]
pub struct Desk {
    parts: Option<(Star, Odo)>,
}

impl DeskRenderer for Desk {
    fn size(&self) -> NSSize {
        DESK
    }

    fn draw(&self, m: &DeskModel, editing: bool, c: &Ctx) {
        let p = c.p;
        let r = rect(0.0, 0.0, DESK.width, DESK.height);
        panel_base(r, 18.0, c);
        if editing {
            stroke(r, 18.0, 2.0, p.clay);
        }
        let head = match m.level {
            crate::insight::Level::Calm => Key::HeadCalm,
            crate::insight::Level::Busy => Key::HeadBusy,
            crate::insight::Level::Warn => Key::HeadWarn,
            crate::insight::Level::Crit => Key::HeadCrit,
        };
        let dot = if m.lang == crate::i18n::Lang::Zh {
            "。"
        } else {
            "."
        };
        text(
            &format!("{}{dot}", t(m.lang, head)),
            &font(Face::Serif, 16.0, W::Regular),
            p.ink,
            18.0 + 22.0,
            14.0,
        );
        text(
            "CPU",
            &font(Face::Sans, 11.0, W::Medium),
            p.ink2,
            18.0,
            48.0,
        );
        if m.cpu != DASH {
            let big = font(Face::Digits, 30.0, W::Light);
            text(
                "%",
                &font(Face::Sans, 12.0, W::Regular),
                p.ink2,
                50.0 + text_w(&m.cpu, &big) + 2.0,
                38.0 + big.ascender() - 12.0,
            );
        }
        spark(
            &m.history,
            rect(DESK.width - 18.0 - 120.0, 38.0, 120.0, 26.0),
            p.data(m.cpu_level),
            1.3,
        );
        let y = 80.0;
        let mut x = 18.0;
        while x < DESK.width - 18.0 {
            fill(rect(x, y, 1.0, 1.0), 0.0, p.inka(0.18));
            x += 3.0;
        }
        let cw = (DESK.width - 36.0) / 4.0;
        let k = font(Face::Sans, 11.0, W::Regular);
        let v = font(Face::Digits, 13.0, W::Medium);
        for (i, (label, val, lv, _)) in m.cells.iter().enumerate() {
            let x = 18.0 + i as f64 * cw;
            text(label, &k, p.ink2, x, y + 10.0);
            text(val, &v, p.value(*lv), x, y + 26.0);
        }
    }

    fn attach(&mut self, overlay: &Layer, c: &Ctx) {
        let s = c.scale;
        self.parts = (|| {
            Some((
                Star::new(overlay, s, 7.0)?,
                Odo::new(overlay, s, font(Face::Digits, 30.0, W::Light), c.p.ink)?,
            ))
        })();
    }

    fn sync(&mut self, m: &DeskModel, c: &Ctx, animate: bool) {
        let p = c.p;
        let Some((star, odo)) = self.parts.as_mut() else {
            return;
        };
        star.place(18.0 + 9.0, 14.0 + 10.0, p.clay);
        odo.set(&m.cpu, 50.0, 38.0, p.value(m.cpu_level), animate);
        odo.hide(m.cpu == DASH);
    }

    fn dirty(&self, a: &DeskModel, b: &DeskModel) -> Option<Vec<NSRect>> {
        let mut v = vec![];
        if a.level != b.level
            || a.lang != b.lang
            || a.history != b.history
            || a.cpu_level != b.cpu_level
        {
            v.push(rect(0.0, 0.0, DESK.width, 78.0));
        }
        if a.cells != b.cells {
            v.push(rect(0.0, 78.0, DESK.width, DESK.height - 78.0));
        }
        Some(v)
    }
}
