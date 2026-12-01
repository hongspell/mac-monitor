//! 「场」Field：面板是一块点阵“马赛克”。7 个宽窄交错的区域，区域之间留无点的空隙（不用边框）；
//! 每个区域用点编码自己的数据：CPU 和网络是地形（横轴时间、纵轴量），内存/GPU/存储/电池按比例点亮（从右下角开始），
//! 温度从下往上填；CPU 区底部一排核心点。读数浮在各区左上角，带一层轻微的底。
//! 点阵每次数据更新在视图自己的后备缓冲里画一次（不用几百个图层）；“风吹过”是一层对角线渐变带的一次性平移（约 600 ms）。
//! 对照 docs/design/concepts/index.html 的概念 3。

use objc2_app_kit::NSBezierPath;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::*;
use crate::dash::{CARD_ORDER, CardId, DashModel, DeskModel, Viz};
use crate::format::DASH;
use crate::insight::Level;

pub const W_PANEL: f64 = 340.0;
const PAD: f64 = 14.0;
const ROW: f64 = 17.0;
const PITCH: f64 = 9.0;

/// 区域：(模块, x, y（相对区域起点）, w, h)。CPU 用 None。
const REG: [(Option<usize>, f64, f64, f64, f64); 7] = [
    (None, 14.0, 0.0, 312.0, 132.0),
    (Some(0), 14.0, 142.0, 178.0, 92.0),
    (Some(1), 202.0, 142.0, 124.0, 92.0),
    (Some(2), 14.0, 244.0, 124.0, 92.0),
    (Some(5), 148.0, 244.0, 178.0, 92.0),
    (Some(3), 14.0, 346.0, 178.0, 78.0),
    (Some(4), 202.0, 346.0, 124.0, 78.0),
];
/// 每个区域属于哪一“行”（展开明细插在行的下面）。
const REG_ROW: [usize; 7] = [0, 1, 1, 2, 2, 3, 3];
const FIELD_H: f64 = 424.0;

#[derive(Clone, Copy, PartialEq)]
pub enum Enc {
    Terrain,
    Waffle,
    Fill,
}

/// 一个区域要画的数据。
pub struct RegionData<'a> {
    pub enc: Enc,
    pub frac: f32,
    pub hist: &'a [f32],
    /// 地形的满刻度（CPU 自适应，网络已经归一化）。
    pub top: f32,
    pub hot: bool,
    pub level: Level,
    pub cores: &'a [u8],
}

/// 在 `r` 里画一块点阵；`holes` 里的点淡化（读数下面），`small` 是桌面窗口的小点。
pub fn draw_region(r: NSRect, d: &RegionData, holes: &[NSRect], p: &Palette, small: bool) {
    let pitch = if small { 7.0 } else { PITCH };
    let cols = ((r.size.width / pitch).floor() as usize).max(1);
    let core_row = !d.cores.is_empty() && !small;
    let rows_all = ((r.size.height / pitch).floor() as usize).max(1);
    let rows = rows_all - usize::from(core_row);
    let ox = r.origin.x + (r.size.width - (cols - 1) as f64 * pitch) / 2.0;
    let oy = r.origin.y + (r.size.height - (rows_all - 1) as f64 * pitch) / 2.0;
    // 按颜色/大小分桶，每桶一次 fill（比逐点 fill 快得多）
    let unlit = NSBezierPath::bezierPath();
    let lit = NSBezierPath::bezierPath();
    let hot = NSBezierPath::bezierPath();
    let dim = NSBezierPath::bezierPath();
    let n_lit = (f64::from(d.frac) * (cols * rows) as f64).round() as usize;
    let fill_rows = (f64::from(d.frac) * rows as f64).round() as usize;
    let (ru, rl, rh) = if small {
        (0.85, 1.45, 2.0)
    } else {
        (1.05, 1.75, 2.5)
    };
    for c in 0..cols {
        let (on_n, hot_col) = match d.enc {
            Enc::Terrain => {
                let idx = d.hist.len() as isize - cols as isize + c as isize;
                let hv = if idx >= 0 { d.hist[idx as usize] } else { 0.0 };
                let n = ((hv / d.top.max(0.01)) * rows as f32).round().max(1.0) as usize;
                (n.min(rows), hv >= 0.5)
            }
            _ => (0, false),
        };
        for rr in 0..rows {
            let x = ox + c as f64 * pitch;
            let y = oy + rr as f64 * pitch;
            let from_bottom = rows - 1 - rr;
            let (on, is_hot) = match d.enc {
                Enc::Terrain => {
                    let on = from_bottom < on_n;
                    let tip = on && c == cols - 1 && from_bottom == on_n - 1;
                    (on, on && (hot_col || tip))
                }
                Enc::Waffle => {
                    let idx = from_bottom * cols + (cols - 1 - c);
                    let on = idx < n_lit;
                    (on, on && d.hot)
                }
                Enc::Fill => {
                    let on = from_bottom < fill_rows;
                    (on, on && d.hot && from_bottom + 1 >= (rows * 6) / 10)
                }
            };
            let hole = holes.iter().any(|h| {
                x > h.origin.x - 3.0
                    && x < h.origin.x + h.size.width + 3.0
                    && y > h.origin.y - 3.0
                    && y < h.origin.y + h.size.height + 3.0
            });
            let (path, rad) = if hole {
                (&dim, ru * 0.7)
            } else if is_hot {
                (&hot, rh)
            } else if on {
                (&lit, rl)
            } else {
                (&unlit, ru)
            };
            path.appendBezierPathWithOvalInRect(rect(x - rad, y - rad, rad * 2.0, rad * 2.0));
        }
    }
    p.inka(if p.dark { 0.22 } else { 0.18 }).color().setFill();
    unlit.fill();
    p.inka(0.08).color().setFill();
    dim.fill();
    p.inka(if p.dark { 0.66 } else { 0.58 }).color().setFill();
    lit.fill();
    p.data(if d.level >= Level::Warn {
        d.level
    } else {
        Level::Calm
    })
    .a(0.95)
    .color()
    .setFill();
    hot.fill();
    if core_row {
        let y = oy + (rows_all - 1) as f64 * pitch + 2.0;
        let n = d.cores.len();
        for (i, v) in d.cores.iter().enumerate() {
            let l = f64::from(*v) / 100.0;
            let x = r.origin.x + 8.0 + (i as f64 + 0.5) * (r.size.width - 16.0) / n as f64;
            let rad = 2.2 + 3.0 * l;
            if l >= 0.3 {
                p.clay
            } else {
                p.inka(0.35 + 0.6 * l)
            }
            .color()
            .setFill();
            NSBezierPath::bezierPathWithOvalInRect(rect(x - rad, y - rad, rad * 2.0, rad * 2.0))
                .fill();
        }
    }
}

#[derive(Default, Clone)]
struct Lay {
    h: f64,
    star: NSPoint,
    voice: NSRect,
    basis_y: f64,
    regs: [NSRect; 7],
    pills: [NSRect; 7],
    field: NSRect,
    detail: Option<(Option<usize>, NSRect)>,
    foot: NSRect,
    procs: Option<NSRect>,
}

#[derive(Default)]
pub struct Panel {
    l: Lay,
    parts: Option<Parts>,
}

struct Parts {
    star: Star,
    voice: Voice,
    odos: Vec<Odo>,
    wind_clip: Layer,
    wind: Layer,
}

fn voice_font() -> (Retained<NSFont>, Retained<NSFont>) {
    (
        font(Face::Serif, 15.0, W::Regular),
        font(Face::Digits, 15.0, W::Semibold),
    )
}

const VALUE_SIZE: f64 = 22.0;

fn region_data<'a>(m: &'a DashModel, i: usize) -> RegionData<'a> {
    match REG[i].0 {
        None => RegionData {
            enc: Enc::Terrain,
            frac: m.cpu.total,
            hist: &m.cpu.history,
            top: m.cpu.history.iter().copied().fold(0.25f32, f32::max) * 1.08,
            hot: m.cpu.total >= 0.6,
            level: m.cpu.level,
            cores: m.cpu.groups.first().map_or(&[][..], |_| &[][..]),
        },
        Some(k) => {
            let c = &m.cards[k];
            let (enc, hist): (Enc, &[f32]) = match (&c.viz, CARD_ORDER[k]) {
                (Viz::Hist(h), _) => (Enc::Terrain, h),
                (_, CardId::Temp) => (Enc::Fill, &[]),
                _ => (Enc::Waffle, &[]),
            };
            let hot = match CARD_ORDER[k] {
                CardId::Temp => c.frac() >= 0.64,
                CardId::Gpu => c.frac() >= 0.6,
                CardId::Net => false,
                CardId::Disk | CardId::Battery => c.level >= Level::Warn,
                _ => c.level >= Level::Warn,
            };
            RegionData {
                enc,
                frac: c.frac(),
                hist,
                top: 1.0,
                hot,
                level: c.level,
                cores: &[],
            }
        }
    }
}

impl Panel {
    fn pill_text(m: &DashModel, i: usize) -> (&str, String, &str, String) {
        match REG[i].0 {
            None => {
                let sub = m
                    .cpu
                    .groups
                    .iter()
                    .map(|g| format!("{} {}", g.label, g.avg))
                    .collect::<Vec<_>>()
                    .join(" · ");
                (
                    crate::i18n::t(m.lang, crate::i18n::Key::Cpu),
                    m.cpu.value.clone(),
                    "%",
                    sub,
                )
            }
            Some(k) => {
                let c = &m.cards[k];
                (
                    c.title,
                    c.value.clone(),
                    if c.value == DASH { "" } else { c.unit },
                    c.sub.clone(),
                )
            }
        }
    }
}

impl PanelRenderer for Panel {
    fn width(&self) -> f64 {
        W_PANEL
    }

    fn layout(&mut self, m: &DashModel, ex: Option<CardId>, basis: bool) -> f64 {
        let mut l = Lay::default();
        let (vf, nf) = voice_font();
        let vx = PAD + 30.0;
        let vw = W_PANEL - vx - PAD;
        let a = insight_text(&m.insight.tokens, &vf, LIGHT.ink, &nf, LIGHT.clay);
        let th = text_h(&a, vw).max(22.0) + 3.0;
        l.star = NSPoint::new(PAD + 11.0, 16.0 + 11.0);
        l.voice = rect(vx, 16.0, vw, th);
        l.basis_y = 16.0 + th + 4.0;
        let y0 = 16.0 + th + if basis { 20.0 } else { 0.0 } + 12.0;
        // 展开的区域：明细插在它那一行下面，后面的行整体下移。
        let ex_reg = ex.and_then(|id| match id {
            CardId::Cpu => Some(0),
            CardId::Procs => None,
            other => {
                let k = CARD_ORDER.iter().position(|c| *c == other)?;
                REG.iter().position(|r| r.0 == Some(k))
            }
        });
        let detail_rows = ex_reg.map_or(0, |ri| match REG[ri].0 {
            None => m.cpu.detail.len(),
            Some(k) => m.cards[k].detail.len(),
        });
        let dh = 12.0 + 22.0 + detail_rows.div_ceil(2) as f64 * ROW + 8.0;
        let ex_row = ex_reg.map(|ri| REG_ROW[ri]);
        let row_bottom = |row: usize| {
            REG.iter()
                .zip(REG_ROW)
                .filter(|(_, r)| *r == row)
                .map(|(g, _)| g.2 + g.4)
                .fold(0.0, f64::max)
        };
        for (i, g) in REG.iter().enumerate() {
            let shift = if ex_row.is_some_and(|er| REG_ROW[i] > er) {
                dh + 10.0
            } else {
                0.0
            };
            l.regs[i] = rect(g.1, y0 + g.2 + shift, g.3, g.4);
        }
        if let (Some(ri), Some(er)) = (ex_reg, ex_row) {
            l.detail = Some((
                REG[ri].0,
                rect(PAD, y0 + row_bottom(er) + 10.0, W_PANEL - 2.0 * PAD, dh),
            ));
        }
        let field_h = FIELD_H + if ex_reg.is_some() { dh + 10.0 } else { 0.0 };
        l.field = rect(0.0, y0, W_PANEL, field_h);
        // 读数的底（按文字宽度）
        let k = font(Face::Sans, 10.5, W::Medium);
        let v = font(Face::Digits, VALUE_SIZE, W::Regular);
        let u = font(Face::Sans, 10.5, W::Regular);
        for i in 0..7 {
            let (title, val, unit, sub) = Self::pill_text(m, i);
            let vw = text_w(&val, &v) + 3.0 + text_w(unit, &u);
            let w = text_w(title, &k).max(vw).max(text_w(&sub, &u)) + 18.0;
            let r = l.regs[i];
            l.pills[i] = rect(
                r.origin.x + 6.0,
                r.origin.y + 6.0,
                w.min(r.size.width - 12.0),
                64.0,
            );
        }
        let mut y = y0 + field_h + 4.0;
        l.foot = rect(0.0, y, W_PANEL, 30.0);
        y += 30.0;
        if ex == Some(CardId::Procs) {
            let h = 4.0 + m.procs.len() as f64 * ROW + 8.0;
            l.procs = Some(rect(0.0, y, W_PANEL, h));
            y += h;
        }
        l.h = y + 8.0;
        let h = l.h;
        self.l = l;
        h
    }

    fn draw(&self, m: &DashModel, _ex: Option<CardId>, basis: bool, c: &Ctx) {
        let p = c.p;
        let l = &self.l;
        panel_base(rect(0.0, 0.0, W_PANEL, l.h), 16.0, c);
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
                    l.voice.origin.y + 3.0,
                    l.voice.size.width * 0.9,
                    12.0,
                ),
                p,
            );
        }
        // 点阵
        let cores: Vec<u8> = m
            .cpu
            .groups
            .iter()
            .flat_map(|g| g.cores.iter().copied())
            .collect();
        for i in 0..7 {
            let mut d = region_data(m, i);
            if i == 0 {
                d.cores = &cores;
            }
            draw_region(l.regs[i], &d, &[l.pills[i]], p, false);
        }
        // 读数
        let k = font(Face::Sans, 10.5, W::Medium);
        let u = font(Face::Sans, 10.5, W::Regular);
        let v = font(Face::Digits, VALUE_SIZE, W::Regular);
        for i in 0..7 {
            let pr = l.pills[i];
            // 径向柔光底：从读数中心往外渐隐到 0，没有硬边
            soft_glow(
                rect(
                    pr.origin.x - 10.0,
                    pr.origin.y - 8.0,
                    pr.size.width + 26.0,
                    pr.size.height + 18.0,
                ),
                c,
            );
            let (title, val, unit, sub) = Self::pill_text(m, i);
            text(title, &k, p.ink2, pr.origin.x + 9.0, pr.origin.y + 7.0);
            if loading {
                skel(rect(pr.origin.x + 9.0, pr.origin.y + 22.0, 54.0, 18.0), p);
            } else {
                let vw = text_w(&val, &v);
                text(
                    unit,
                    &u,
                    p.ink2,
                    pr.origin.x + 9.0 + vw + 3.0,
                    pr.origin.y + 22.0 + v.ascender() - u.ascender(),
                );
            }
            text(&sub, &u, p.ink2, pr.origin.x + 9.0, pr.origin.y + 47.0);
        }
        if let Some((reg, r)) = l.detail {
            glass(r, 4.0, c);
            let (id, rows) = match reg {
                None => (CardId::Cpu, &m.cpu.detail),
                Some(k) => (CARD_ORDER[k], &m.cards[k].detail),
            };
            text(
                &detail_summary(id, m),
                &font(Face::Serif, 13.0, W::Regular),
                p.ink,
                r.origin.x + 10.0,
                r.origin.y + 10.0,
            );
            detail_rows(
                rows,
                c,
                r.origin.x + 10.0,
                r.origin.y + 34.0,
                r.size.width - 20.0,
                ROW,
                16.0,
            );
        }
        let f = l.foot;
        let sf = font(Face::Sans, 12.0, W::Regular);
        let mut x = PAD
            + text(
                &format!("{} · ", crate::i18n::t(m.lang, crate::i18n::Key::Processes)),
                &sf,
                p.ink2,
                PAD,
                f.origin.y + 8.0,
            );
        if let Some((name, cpu, _)) = m.procs.first() {
            x += text(
                name,
                &font(Face::Sans, 12.0, W::Medium),
                p.ink,
                x,
                f.origin.y + 8.0,
            ) + 6.0;
            text(cpu, &sf, p.ink2, x, f.origin.y + 8.0);
        }
        text_r(
            "⋯",
            &font(Face::Sans, 14.0, W::Semibold),
            p.ink2,
            W_PANEL - PAD,
            f.origin.y + 5.0,
        );
        if let Some(r) = l.procs {
            let mono = font(Face::Mono, 11.0, W::Regular);
            for (k2, (name, cpu, mem)) in m.procs.iter().enumerate() {
                let y = r.origin.y + 4.0 + k2 as f64 * ROW;
                text(name, &mono, p.ink2, PAD, y);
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
        if inside(&rect(
            0.0,
            0.0,
            W_PANEL,
            l.voice.origin.y + l.voice.size.height + 6.0,
        )) {
            return Hit::Summary;
        }
        if inside(&rect(
            W_PANEL - 40.0,
            l.foot.origin.y,
            40.0,
            l.foot.size.height,
        )) {
            return Hit::Options;
        }
        if inside(&l.foot) {
            return Hit::Card(CardId::Procs);
        }
        for (i, r) in l.regs.iter().enumerate() {
            if inside(r) {
                return Hit::Card(REG[i].0.map_or(CardId::Cpu, |k| CARD_ORDER[k]));
            }
        }
        Hit::None
    }

    fn card_rect(&self, id: CardId) -> Option<NSRect> {
        match id {
            CardId::Procs => Some(self.l.foot),
            CardId::Cpu => Some(self.l.regs[0]),
            other => {
                let k = CARD_ORDER.iter().position(|c| *c == other)?;
                REG.iter()
                    .position(|r| r.0 == Some(k))
                    .map(|i| self.l.regs[i])
            }
        }
    }

    fn title_mark(&self, id: CardId) -> Option<NSPoint> {
        if id == CardId::Procs {
            return Some(NSPoint::new(PAD, self.l.foot.origin.y + 24.0));
        }
        let r = self.card_rect(id)?;
        Some(NSPoint::new(r.origin.x + 15.0, r.origin.y + 20.0))
    }

    fn dirty(&self, _a: &DashModel, _b: &DashModel) -> Option<Vec<NSRect>> {
        // 点阵每次都要整片重画（D-039：一次约 1–2 ms，2 秒一次）。
        Some(vec![
            self.l.field,
            self.l.foot,
            rect(0.0, 0.0, W_PANEL, self.l.field.origin.y),
        ])
    }

    fn attach(&mut self, overlay: &Layer, c: &Ctx) {
        let s = c.scale;
        self.parts = (|| {
            let star = Star::new(overlay, s, 9.0)?;
            let voice = Voice::new(overlay, s)?;
            let mut odos = vec![];
            for _ in 0..7 {
                odos.push(Odo::new(
                    overlay,
                    s,
                    font(Face::Digits, VALUE_SIZE, W::Regular),
                    c.p.ink,
                )?);
            }
            let wind_clip = ca::plain(s)?;
            ca::set_masks_to_bounds(&wind_clip, true);
            let wind = ca::gradient(s)?;
            ca::add(&wind_clip, &wind);
            ca::add(overlay, &wind_clip);
            Some(Parts {
                star,
                voice,
                odos,
                wind_clip,
                wind,
            })
        })();
    }

    fn sync(&mut self, m: &DashModel, c: &Ctx, animate: bool) {
        let p = c.p;
        let l = self.l.clone();
        let Some(pt) = self.parts.as_mut() else {
            return;
        };
        let (vf, nf) = voice_font();
        pt.star.place(l.star.x, l.star.y, p.clay);
        let changed = pt.voice.set(
            &insight_text(&m.insight.tokens, &vf, p.ink, &nf, p.clay),
            l.voice,
            m.insight.key,
        );
        if changed && animate {
            pt.star.think();
        }
        let loading = super::loading(m);
        for (i, reg) in REG.iter().enumerate() {
            let (_, val, _, _) = Panel::pill_text(m, i);
            let lv = match reg.0 {
                None => m.cpu.level,
                Some(k) => m.cards[k].level,
            };
            let pr = l.pills[i];
            pt.odos[i].set(
                &val,
                pr.origin.x + 9.0,
                pr.origin.y + 22.0,
                p.value(lv),
                animate,
            );
            pt.odos[i].hide(loading);
        }
        // 风：一条对角线渐变带，从左上扫到右下，一次（UI Moments Dot Field）。模型位置放在外面，只有动画期间看得见。
        wind_sweep(
            &pt.wind_clip,
            &pt.wind,
            l.field,
            p,
            animate && !loading,
            0.16,
        );
    }

    fn glass_rects(&self) -> Vec<(NSRect, f64)> {
        self.l.detail.map(|d| vec![(d.1, 4.0)]).unwrap_or_default()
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
            ca::remove_all_animations(&pt.wind);
        }
    }
}

/// 风：`clip` 裁到区域 `f`；`wind` 是 2 倍大小的对角线渐变（中间一条陶土橙淡带），
/// 中心从区域左上角平移到右下角（600 ms），之后模型位置停在区域外面。
fn wind_sweep(clip: &Layer, wind: &Layer, f: NSRect, p: &Palette, animate: bool, alpha: f64) {
    let (w, h) = (f.size.width, f.size.height);
    ca::no_actions(|| {
        ca::set_frame(clip, f);
        ca::set_bounds(wind, rect(0.0, 0.0, w * 2.0, h * 2.0));
        ca::set_position(wind, NSPoint::new(-3.0 * w, -3.0 * h));
        let band = p.clay.a(if p.dark { alpha } else { alpha * 0.75 }).color();
        let clear = p.clay.a(0.0).color();
        ca::set_gradient(
            wind,
            &[&clear, &band, &clear],
            (0.0, 0.0),
            (1.0, 1.0),
            false,
        );
    });
    if animate {
        ca::animate_at(wind, "position.x", 0.0, w, 0.6, 0.0, false);
        ca::animate_at(wind, "position.y", 0.0, h, 0.6, 0.0, false);
    }
}

// ================= 桌面窗口 =================

pub const DESK: NSSize = NSSize::new(290.0, 134.0);
const DREG: [(usize, f64, f64, f64, f64); 5] = [
    (9, 10.0, 10.0, 270.0, 66.0),
    (0, 10.0, 84.0, 63.0, 40.0),
    (1, 79.0, 84.0, 63.0, 40.0),
    (2, 148.0, 84.0, 63.0, 40.0),
    (3, 217.0, 84.0, 63.0, 40.0),
];

#[derive(Default)]
pub struct Desk {
    parts: Option<(Star, Odo, Layer, Layer)>,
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
        let cpu_pill = rect(16.0, 16.0, 92.0, 48.0);
        for (k, x, y, w, h) in DREG {
            let rr = rect(x, y, w, h);
            let (d, holes): (RegionData, Vec<NSRect>) = if k == 9 {
                (
                    RegionData {
                        enc: Enc::Terrain,
                        frac: m.total,
                        hist: &m.history,
                        top: m.history.iter().copied().fold(0.25f32, f32::max) * 1.08,
                        hot: false,
                        level: m.cpu_level,
                        cores: &[],
                    },
                    vec![cpu_pill],
                )
            } else {
                let (_, ref val, lv, f) = m.cells[k];
                let _ = val;
                let enc = if k == 2 {
                    Enc::Terrain
                } else if k == 1 {
                    Enc::Fill
                } else {
                    Enc::Waffle
                };
                (
                    RegionData {
                        enc,
                        frac: f,
                        hist: &m.net_hist,
                        top: 1.0,
                        hot: lv >= Level::Warn,
                        level: lv,
                        cores: &[],
                    },
                    vec![rect(x, y + 2.0, 46.0, 30.0)],
                )
            };
            draw_region(rr, &d, &holes, p, true);
        }
        soft_glow(
            rect(
                cpu_pill.origin.x - 8.0,
                cpu_pill.origin.y - 6.0,
                cpu_pill.size.width + 20.0,
                cpu_pill.size.height + 14.0,
            ),
            c,
        );
        text(
            "CPU",
            &font(Face::Sans, 10.5, W::Medium),
            p.ink2,
            cpu_pill.origin.x + 26.0,
            cpu_pill.origin.y + 8.0,
        );
        let k = font(Face::Sans, 10.5, W::Regular);
        let v = font(Face::Digits, 13.0, W::Medium);
        for (i, (label, val, lv, _)) in m.cells.iter().enumerate() {
            let (_, x, y, _, _) = DREG[i + 1];
            text(label, &k, p.ink2, x + 2.0, y + 2.0);
            text(val, &v, p.value(*lv), x + 2.0, y + 16.0);
        }
        if m.cpu != DASH {
            let big = font(Face::Digits, 26.0, W::Regular);
            text(
                "%",
                &font(Face::Sans, 11.0, W::Regular),
                p.ink2,
                cpu_pill.origin.x + 10.0 + text_w(&m.cpu, &big) + 2.0,
                cpu_pill.origin.y + 22.0 + big.ascender() - 11.0,
            );
        }
    }

    fn attach(&mut self, overlay: &Layer, c: &Ctx) {
        let s = c.scale;
        self.parts = (|| {
            let clip = ca::plain(s)?;
            ca::set_masks_to_bounds(&clip, true);
            ca::set_corner_radius(&clip, 18.0);
            let wind = ca::gradient(s)?;
            ca::add(&clip, &wind);
            ca::add(overlay, &clip);
            Some((
                Star::new(overlay, s, 6.0)?,
                Odo::new(overlay, s, font(Face::Digits, 26.0, W::Regular), c.p.ink)?,
                clip,
                wind,
            ))
        })();
    }

    fn sync(&mut self, m: &DeskModel, c: &Ctx, animate: bool) {
        let p = c.p;
        let Some((star, odo, clip, wind)) = self.parts.as_mut() else {
            return;
        };
        star.place(16.0 + 15.0, 16.0 + 13.5, p.clay);
        odo.set(&m.cpu, 26.0, 36.0, p.value(m.cpu_level), animate);
        // 桌面窗口：只在数值变化时扫一次风，不常驻
        wind_sweep(
            clip,
            wind,
            rect(0.0, 0.0, DESK.width, DESK.height),
            p,
            animate,
            0.14,
        );
    }

    fn dirty(&self, _a: &DeskModel, _b: &DeskModel) -> Option<Vec<NSRect>> {
        None
    }
}
