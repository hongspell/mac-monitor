//! 桌面窗口的共用排版引擎（D-043）：4 种排版 × 任意模块组合，三套风格都走这里。
//! `plan` 是纯函数：给排版、模块和风格的尺寸，算出窗口大小和每个模块的格子（可单元测试）；
//! 风格只负责“在这个格子里怎么画”（主读数 / 小格 / 行），不再各自手写 12 种布局。
//! 动画只在“卡片”的主读数上（里程表数字 + 指针/风），其他排版是纯静态绘制，数值变化时只重画变了的格子。

use objc2_app_kit::NSBezierPath;
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::*;
use crate::dash::{DeskModel, Metric};
use crate::format::DASH;
use crate::insight::Level;
use crate::modules::{Mods, Module};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// 大号主读数 + 一行小格（0.1 的默认样子）。
    #[default]
    Card,
    /// 单行横条。
    Strip,
    /// 竖排列表。
    Column,
    /// 两列网格（2×2、2×3、2×4）。
    Grid,
}

impl Layout {
    pub const ALL: [Layout; 4] = [Layout::Card, Layout::Strip, Layout::Column, Layout::Grid];
    pub fn from_u8(v: u8) -> Layout {
        Layout::ALL.get(usize::from(v)).copied().unwrap_or_default()
    }
    pub fn to_u8(self) -> u8 {
        self as u8
    }
    pub fn key(self) -> crate::i18n::Key {
        use crate::i18n::Key;
        match self {
            Layout::Card => Key::LayoutCard,
            Layout::Strip => Key::LayoutStrip,
            Layout::Column => Key::LayoutColumn,
            Layout::Grid => Key::LayoutGrid,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Layout::Card => "card",
            Layout::Strip => "strip",
            Layout::Column => "column",
            Layout::Grid => "grid",
        }
    }
}

/// 格子的种类：决定风格怎么画。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    Hero,
    Cell,
    Row,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    pub module: Module,
    pub r: NSRect,
    pub slot: Slot,
    /// 在本排版里的序号（第一个格子不画左边的分隔线）。
    pub index: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    pub layout: Layout,
    pub size: NSSize,
    pub items: Vec<Item>,
}

/// 每套风格的尺寸。
#[derive(Debug, Clone, Copy)]
pub struct Geo {
    pub radius: f64,
    pub card_w: f64,
    pub hero_h: f64,
    pub cell_h: f64,
    /// “卡片”下面一格的最小宽度（模块多时窗口变宽）。
    pub min_cell_w: f64,
    pub strip: (f64, f64),
    pub row: (f64, f64),
    /// 竖列上下的留白。
    pub row_pad: f64,
    pub grid: (f64, f64),
}

pub const GEO_INSTRUMENT: Geo = Geo {
    radius: 16.0,
    card_w: 284.0,
    hero_h: 74.0,
    cell_h: 48.0,
    min_cell_w: 64.0,
    strip: (76.0, 58.0),
    row: (212.0, 28.0),
    row_pad: 6.0,
    grid: (136.0, 64.0),
};
pub const GEO_FIELD: Geo = Geo {
    radius: 18.0,
    card_w: 290.0,
    hero_h: 78.0,
    cell_h: 56.0,
    min_cell_w: 66.0,
    strip: (76.0, 60.0),
    row: (214.0, 30.0),
    row_pad: 8.0,
    grid: (140.0, 66.0),
};
pub const GEO_LETTER: Geo = Geo {
    radius: 18.0,
    card_w: 290.0,
    hero_h: 78.0,
    cell_h: 50.0,
    min_cell_w: 64.0,
    strip: (78.0, 58.0),
    row: (220.0, 28.0),
    row_pad: 10.0,
    grid: (140.0, 80.0),
};

pub fn geo(s: Style) -> Geo {
    match s {
        Style::Instrument => GEO_INSTRUMENT,
        Style::Field => GEO_FIELD,
        Style::Correspondence => GEO_LETTER,
    }
}

/// 排版：窗口尺寸和每个模块的格子。`mods` 为空时按默认模块（设置保证至少一个）。
pub fn plan(layout: Layout, mods: Mods, g: &Geo) -> Plan {
    let mods = if mods.is_empty() {
        Mods::desk_default()
    } else {
        mods
    };
    let list: Vec<Module> = mods.iter().collect();
    let n = list.len();
    let mut items = Vec::with_capacity(n);
    let size = match layout {
        Layout::Card => {
            let rest = n - 1;
            let w = g.card_w.max(rest as f64 * g.min_cell_w).round();
            items.push(Item {
                module: list[0],
                r: rect(0.0, 0.0, w, g.hero_h),
                slot: Slot::Hero,
                index: 0,
            });
            for (i, m) in list[1..].iter().enumerate() {
                // 整数边界：分隔线落在整点上，最后一格吃掉余数。
                let x0 = (i as f64 * w / rest as f64).round();
                let x1 = ((i + 1) as f64 * w / rest as f64).round();
                items.push(Item {
                    module: *m,
                    r: rect(x0, g.hero_h, x1 - x0, g.cell_h),
                    slot: Slot::Cell,
                    index: i,
                });
            }
            NSSize::new(w, g.hero_h + if rest > 0 { g.cell_h } else { 0.0 })
        }
        Layout::Strip => {
            let (cw, ch) = g.strip;
            for (i, m) in list.iter().enumerate() {
                items.push(Item {
                    module: *m,
                    r: rect(i as f64 * cw, 0.0, cw, ch),
                    slot: Slot::Cell,
                    index: i,
                });
            }
            NSSize::new(n as f64 * cw, ch)
        }
        Layout::Column => {
            let (rw, rh) = g.row;
            for (i, m) in list.iter().enumerate() {
                items.push(Item {
                    module: *m,
                    r: rect(0.0, g.row_pad + i as f64 * rh, rw, rh),
                    slot: Slot::Row,
                    index: i,
                });
            }
            NSSize::new(rw, n as f64 * rh + 2.0 * g.row_pad)
        }
        Layout::Grid => {
            let (gw, gh) = g.grid;
            let cols = if n == 1 { 1 } else { 2 };
            let rows = n.div_ceil(cols);
            for (i, m) in list.iter().enumerate() {
                items.push(Item {
                    module: *m,
                    r: rect((i % cols) as f64 * gw, (i / cols) as f64 * gh, gw, gh),
                    slot: Slot::Cell,
                    index: i,
                });
            }
            NSSize::new(cols as f64 * gw, rows as f64 * gh)
        }
    };
    Plan {
        layout,
        size,
        items,
    }
}

// ================= 渲染器 =================

/// 主读数的动画部件（只有“卡片”排版有）。
struct HeroParts {
    star: Star,
    odo: Odo,
    /// “仪器”的刻度指针。
    ptr: Option<Layer>,
    /// “场”的风（裁剪容器 + 渐变）。
    wind: Option<(Layer, Layer)>,
}

pub struct Widget {
    style: Style,
    plan: Plan,
    g: Geo,
    parts: Option<HeroParts>,
}

impl Widget {
    pub fn new(style: Style, layout: Layout, mods: Mods) -> Widget {
        let g = geo(style);
        Widget {
            style,
            plan: plan(layout, mods, &g),
            g,
            parts: None,
        }
    }

    fn hero_font(&self) -> Retained<NSFont> {
        match self.style {
            Style::Instrument => font(Face::Mono, 34.0, W::Light),
            Style::Field => font(Face::Digits, 26.0, W::Regular),
            Style::Correspondence => font(Face::Digits, 30.0, W::Light),
        }
    }

    /// 主读数的里程表文字：“仪器”把百分比补成 3 位（0.1 的样子）。
    fn hero_text(&self, m: &Metric) -> String {
        if !m.has_value() {
            return if self.style == Style::Instrument {
                "---".into()
            } else {
                DASH.into()
            };
        }
        if self.style == Style::Instrument && m.unit == "%" && m.value.len() < 3 {
            format!("{:0>3}", m.value)
        } else {
            m.value.clone()
        }
    }

    /// 主读数数字的左上角。
    fn hero_origin(&self, r: NSRect) -> NSPoint {
        match self.style {
            Style::Instrument => NSPoint::new(r.origin.x + 14.0, r.origin.y + 30.0),
            Style::Field => NSPoint::new(r.origin.x + 26.0, r.origin.y + 36.0),
            Style::Correspondence => NSPoint::new(r.origin.x + 50.0, r.origin.y + 38.0),
        }
    }

    fn ruler_rect(&self, r: NSRect) -> NSRect {
        rect(128.0, r.origin.y + 40.0, r.size.width - 14.0 - 128.0, 9.0)
    }

    fn hero_item(&self) -> Option<Item> {
        self.plan
            .items
            .first()
            .copied()
            .filter(|i| i.slot == Slot::Hero)
    }
}

fn hair(p: &Palette) -> Tok {
    p.inka(if p.dark { 0.16 } else { 0.14 })
}

/// 小格里的数值写法：网速去掉 “/s”（格子窄）。
fn cell_value(m: &Metric) -> String {
    let s = m.joined();
    if m.module == Module::Net {
        s.trim_end_matches("/s").to_string()
    } else {
        s
    }
}

/// 数字后面的小单位：先画数字再画单位（单位小一号、次要色）。
fn value_unit(m: &Metric, vf: &NSFont, uf: &NSFont, vt: Tok, ut: Tok, x: f64, y: f64) -> f64 {
    if !m.has_value() {
        return text(DASH, vf, ut, x, y);
    }
    let unit = if m.module == Module::Net {
        m.unit.trim_end_matches("/s")
    } else {
        m.unit
    };
    let w = text(&m.value, vf, vt, x, y);
    // 单位和数字基线对齐；“°”是上标，和数字顶端对齐。
    let dy = if unit == "°" {
        (vf.ascender() - vf.capHeight()) - (uf.ascender() - uf.capHeight())
    } else {
        vf.ascender() - uf.ascender()
    };
    w + 1.0 + text(unit, uf, ut, x + w + 1.0, y + dy)
}

/// 按基线画（行里标签和数值字体不同，按基线对齐）。返回宽度。
fn text_bl(s: &str, f: &NSFont, t: Tok, x: f64, baseline: f64) -> f64 {
    text(s, f, t, x, baseline - f.ascender())
}

fn text_bl_r(s: &str, f: &NSFont, t: Tok, right: f64, baseline: f64) -> f64 {
    text_r(s, f, t, right, baseline - f.ascender())
}

/// 比例小刻度条（“仪器”的小格和行用）。
fn mini_ruler(r: NSRect, m: &Metric, p: &Palette) {
    if m.module == Module::Net && m.hist.len() > 1 {
        spark(&m.hist, r, p.data(m.level).a(0.9), 1.0);
        return;
    }
    let n = ((r.size.width / 5.0).floor() as usize).clamp(4, 40);
    ruler(r, m.frac, n, 4, p, p.data(m.level));
}

/// “场”的点阵编码。
fn field_enc(m: &Metric) -> super::field::Enc {
    use super::field::Enc;
    if m.hist.len() > 1 {
        Enc::Terrain
    } else if m.module == Module::Temp {
        Enc::Fill
    } else {
        Enc::Waffle
    }
}

fn field_region(r: NSRect, m: &Metric, holes: &[NSRect], p: &Palette) {
    let top = if m.module == Module::Cpu {
        m.hist.iter().copied().fold(0.25f32, f32::max) * 1.08
    } else {
        1.0
    };
    super::field::draw_region(
        r,
        &super::field::RegionData {
            enc: field_enc(m),
            frac: m.frac,
            hist: &m.hist,
            top,
            hot: m.level >= Level::Warn,
            level: m.level,
            cores: &[],
        },
        holes,
        p,
        true,
    );
}

impl Widget {
    fn draw_frame(&self, editing: bool, c: &Ctx) {
        let p = c.p;
        let s = self.plan.size;
        let r = rect(0.0, 0.0, s.width, s.height);
        panel_base(r, self.g.radius, c);
        match self.style {
            Style::Instrument => stroke(
                r,
                self.g.radius,
                if editing { 2.0 } else { 1.0 },
                if editing { p.clay } else { hair(p) },
            ),
            _ if editing => stroke(r, self.g.radius, 2.0, p.clay),
            _ => {}
        }
    }

    fn draw_hero(&self, it: &Item, m: &Metric, dm: &DeskModel, c: &Ctx) {
        let p = c.p;
        let r = it.r;
        let hf = self.hero_font();
        let o = self.hero_origin(r);
        // 主读数后面的单位：位置按数字宽度算（和里程表一致：数字等宽）。
        let digits = self.hero_text(m);
        let dw = text_w("0", &hf).ceil();
        let num_w: f64 = digits
            .chars()
            .map(|ch| {
                if ch.is_ascii_digit() {
                    dw
                } else {
                    text_w(&ch.to_string(), &hf).ceil()
                }
            })
            .sum();
        let unit = if m.module == Module::Net {
            m.unit.trim_end_matches("/s")
        } else {
            m.unit
        };
        match self.style {
            Style::Instrument => {
                let f = font(Face::Mono, 9.5, W::Medium);
                text(
                    &format!("{} / 01", m.module.tag()),
                    &f,
                    p.ink3,
                    r.origin.x + 30.0,
                    r.origin.y + 12.0,
                );
                p.lamp(dm.level).color().setFill();
                NSBezierPath::bezierPathWithOvalInRect(rect(
                    r.origin.x + r.size.width - 20.0,
                    r.origin.y + 13.0,
                    6.0,
                    6.0,
                ))
                .fill();
                if m.has_value() {
                    text(
                        unit,
                        &font(Face::Mono, 12.0, W::Regular),
                        p.ink2,
                        o.x + num_w + 4.0,
                        o.y + 16.0,
                    );
                }
                let rr = self.ruler_rect(r);
                if m.hist.len() > 1 && m.module == Module::Net {
                    spark(
                        &m.hist,
                        rect(rr.origin.x, rr.origin.y - 14.0, rr.size.width, 22.0),
                        p.data(m.level),
                        1.2,
                    );
                } else {
                    ruler(rr, m.frac, 29, 4, p, p.data(m.level));
                }
            }
            Style::Field => {
                let pill = rect(r.origin.x + 16.0, r.origin.y + 16.0, 92.0, 48.0);
                field_region(
                    rect(
                        r.origin.x + 10.0,
                        r.origin.y + 10.0,
                        r.size.width - 20.0,
                        r.size.height - 12.0,
                    ),
                    m,
                    &[pill],
                    p,
                );
                soft_glow(
                    rect(
                        pill.origin.x - 8.0,
                        pill.origin.y - 6.0,
                        pill.size.width + 20.0,
                        pill.size.height + 14.0,
                    ),
                    c,
                );
                text(
                    m.label,
                    &font(Face::Sans, 10.5, W::Medium),
                    p.ink2,
                    pill.origin.x + 26.0,
                    pill.origin.y + 8.0,
                );
                if m.has_value() {
                    text(
                        unit,
                        &font(Face::Sans, 11.0, W::Regular),
                        p.ink2,
                        o.x + num_w + 2.0,
                        o.y + hf.ascender() - 11.0,
                    );
                }
            }
            Style::Correspondence => {
                let head = match dm.level {
                    Level::Calm => crate::i18n::Key::HeadCalm,
                    Level::Busy => crate::i18n::Key::HeadBusy,
                    Level::Warn => crate::i18n::Key::HeadWarn,
                    Level::Crit => crate::i18n::Key::HeadCrit,
                };
                let dot = if dm.lang == crate::i18n::Lang::Zh {
                    "。"
                } else {
                    "."
                };
                text(
                    &format!("{}{dot}", crate::i18n::t(dm.lang, head)),
                    &font(Face::Serif, 16.0, W::Regular),
                    p.ink,
                    r.origin.x + 40.0,
                    r.origin.y + 14.0,
                );
                text(
                    m.label,
                    &font(Face::Sans, 11.0, W::Medium),
                    p.ink2,
                    r.origin.x + 18.0,
                    r.origin.y + 48.0,
                );
                if m.has_value() {
                    text(
                        unit,
                        &font(Face::Sans, 12.0, W::Regular),
                        p.ink2,
                        o.x + num_w + 2.0,
                        o.y + hf.ascender() - 12.0,
                    );
                }
                let sr = rect(
                    r.origin.x + r.size.width - 138.0,
                    r.origin.y + 38.0,
                    120.0,
                    26.0,
                );
                if m.hist.len() > 1 {
                    spark(&m.hist, sr, p.data(m.level), 1.3);
                } else {
                    let bar = rect(sr.origin.x, sr.origin.y + 16.0, sr.size.width, 3.0);
                    fill(bar, 1.5, p.inka(0.12));
                    fill(
                        rect(
                            bar.origin.x,
                            bar.origin.y,
                            bar.size.width * f64::from(m.frac.clamp(0.0, 1.0)),
                            3.0,
                        ),
                        1.5,
                        p.data(m.level),
                    );
                }
                // 点线分隔（和 0.1 一样）
                let y = r.origin.y + r.size.height + 2.0;
                let mut x = 18.0;
                while x < self.plan.size.width - 18.0 {
                    fill(rect(x, y, 1.0, 1.0), 0.0, p.inka(0.18));
                    x += 3.0;
                }
            }
        }
    }

    fn draw_cell(&self, it: &Item, m: &Metric, c: &Ctx) {
        let p = c.p;
        let r = it.r;
        let big = self.plan.layout == Layout::Grid;
        let card = self.plan.layout == Layout::Card;
        match self.style {
            Style::Instrument => {
                let f = font(Face::Mono, 9.5, W::Medium);
                if card && it.index == 0 {
                    hline(0.0, r.origin.y, self.plan.size.width, hair(p));
                }
                if it.index > 0 && !(big && it.r.origin.x == 0.0) {
                    vline(r.origin.x, r.origin.y, r.size.height, hair(p));
                }
                if big && r.origin.y > 0.0 {
                    hline(r.origin.x, r.origin.y, r.size.width, hair(p));
                }
                text(
                    m.module.tag(),
                    &f,
                    p.ink3,
                    r.origin.x + 10.0,
                    r.origin.y + 10.0,
                );
                let vs = if big {
                    20.0
                } else if card {
                    13.0
                } else {
                    15.0
                };
                let vf = font(Face::Mono, vs, if big { W::Light } else { W::Regular });
                if card {
                    text(
                        &cell_value(m),
                        &vf,
                        p.value(m.level),
                        r.origin.x + 10.0,
                        r.origin.y + 25.0,
                    );
                } else {
                    value_unit(
                        m,
                        &vf,
                        &font(Face::Mono, 9.5, W::Regular),
                        p.value(m.level),
                        p.ink2,
                        r.origin.x + 10.0,
                        r.origin.y + 23.0,
                    );
                    mini_ruler(
                        rect(
                            r.origin.x + 10.0,
                            r.origin.y + r.size.height - 15.0,
                            r.size.width - 20.0,
                            9.0,
                        ),
                        m,
                        p,
                    );
                }
            }
            Style::Field => {
                let inset = rect(
                    r.origin.x + 6.0,
                    r.origin.y + 6.0,
                    r.size.width - 12.0,
                    r.size.height - 10.0,
                );
                let hole = rect(
                    inset.origin.x,
                    inset.origin.y + 2.0,
                    if big { 72.0 } else { 46.0 },
                    if big { 40.0 } else { 30.0 },
                );
                field_region(inset, m, &[hole], p);
                let k = font(Face::Sans, 10.5, W::Regular);
                text(
                    m.label,
                    &k,
                    p.ink2,
                    inset.origin.x + 2.0,
                    inset.origin.y + 2.0,
                );
                let vf = font(Face::Digits, if big { 20.0 } else { 13.0 }, W::Medium);
                value_unit(
                    m,
                    &vf,
                    &font(Face::Sans, if big { 11.0 } else { 9.5 }, W::Regular),
                    p.value(m.level),
                    p.ink2,
                    inset.origin.x + 2.0,
                    inset.origin.y + 16.0,
                );
            }
            Style::Correspondence => {
                let x = r.origin.x + if card { 18.0 } else { 14.0 };
                let k = font(Face::Sans, 11.0, W::Regular);
                text(m.label, &k, p.ink2, x, r.origin.y + 10.0);
                let vf = font(
                    Face::Digits,
                    if big { 22.0 } else { 14.0 },
                    if big { W::Light } else { W::Medium },
                );
                value_unit(
                    m,
                    &vf,
                    &font(Face::Sans, if big { 12.0 } else { 10.0 }, W::Regular),
                    p.value(m.level),
                    p.ink2,
                    x,
                    r.origin.y + 26.0,
                );
                let sf = font(Face::Serif, 11.0, W::Regular);
                if !card && big && !m.sub.is_empty() && text_w(&m.sub, &sf) <= r.size.width - 24.0 {
                    text(&m.sub, &sf, p.ink3, x, r.origin.y + r.size.height - 22.0);
                }
            }
        }
    }

    fn draw_row(&self, it: &Item, m: &Metric, c: &Ctx) {
        let p = c.p;
        let r = it.r;
        let mid = r.origin.y + r.size.height / 2.0;
        match self.style {
            Style::Instrument => {
                if it.index > 0 {
                    hline(10.0, r.origin.y, r.size.width - 20.0, hair(p));
                }
                let f = font(Face::Mono, 9.5, W::Medium);
                text_bl(m.module.tag(), &f, p.ink3, r.origin.x + 12.0, mid + 4.0);
                let vf = font(Face::Mono, 12.0, W::Regular);
                let v = cell_value(m);
                let vw = text_w(&v, &vf);
                text_bl_r(
                    &v,
                    &vf,
                    p.value(m.level),
                    r.origin.x + r.size.width - 12.0,
                    mid + 4.0,
                );
                let x0 = r.origin.x + 52.0;
                let x1 = r.origin.x + r.size.width - 12.0 - vw.max(44.0) - 10.0;
                if x1 > x0 + 20.0 {
                    mini_ruler(rect(x0, mid - 4.0, x1 - x0, 9.0), m, p);
                }
            }
            Style::Field => {
                let k = font(Face::Sans, 11.0, W::Regular);
                text_bl(m.label, &k, p.ink2, r.origin.x + 14.0, mid + 4.0);
                let vf = font(Face::Digits, 13.0, W::Medium);
                let v = cell_value(m);
                let vw = text_w(&v, &vf);
                text_bl_r(
                    &v,
                    &vf,
                    p.value(m.level),
                    r.origin.x + r.size.width - 14.0,
                    mid + 4.0,
                );
                let x0 = r.origin.x + 74.0;
                let x1 = r.origin.x + r.size.width - 14.0 - vw.max(44.0) - 8.0;
                if x1 > x0 + 14.0 {
                    field_region(rect(x0, mid - 7.0, x1 - x0, 14.0), m, &[], p);
                }
            }
            Style::Correspondence => {
                let k = font(Face::Serif, 13.0, W::Regular);
                let lw = text_bl(m.label, &k, p.ink2, r.origin.x + 18.0, mid + 4.0);
                let vf = font(Face::Digits, 13.0, W::Medium);
                let v = cell_value(m);
                let vw = text_w(&v, &vf);
                let right = r.origin.x + r.size.width - 18.0;
                text_bl_r(&v, &vf, p.value(m.level), right, mid + 4.0);
                // 点线引导（目录式），从标签走到数值。
                let mut x = (r.origin.x + 18.0 + lw + 6.0).ceil();
                while x < right - vw - 6.0 {
                    fill(rect(x, mid + 3.0, 1.0, 1.0), 0.0, p.inka(0.22));
                    x += 3.0;
                }
            }
        }
    }
}

impl DeskRenderer for Widget {
    fn size(&self) -> NSSize {
        self.plan.size
    }

    fn draw(&self, m: &DeskModel, editing: bool, c: &Ctx) {
        self.draw_frame(editing, c);
        for it in &self.plan.items {
            let Some(metric) = m.get(it.module) else {
                continue;
            };
            match it.slot {
                Slot::Hero => self.draw_hero(it, metric, m, c),
                Slot::Cell => self.draw_cell(it, metric, c),
                Slot::Row => self.draw_row(it, metric, c),
            }
        }
    }

    fn attach(&mut self, overlay: &Layer, c: &Ctx) {
        let Some(hero) = self.hero_item() else {
            self.parts = None;
            return;
        };
        let s = c.scale;
        let r = hero.r;
        let style = self.style;
        let hf = self.hero_font();
        let radius = self.g.radius;
        let size = self.plan.size;
        self.parts = (|| {
            let wind = if style == Style::Field {
                let clip = ca::plain(s)?;
                ca::set_masks_to_bounds(&clip, true);
                ca::set_corner_radius(&clip, radius);
                let w = ca::gradient(s)?;
                ca::add(&clip, &w);
                ca::add(overlay, &clip);
                Some((clip, w))
            } else {
                None
            };
            let star_r = match style {
                Style::Instrument => 5.0,
                Style::Field => 6.0,
                Style::Correspondence => 7.0,
            };
            let parts = HeroParts {
                star: Star::new(overlay, s, star_r)?,
                odo: Odo::new(overlay, s, hf, c.p.ink)?,
                ptr: if style == Style::Instrument {
                    let l = ca::shape(s)?;
                    ca::add(overlay, &l);
                    Some(l)
                } else {
                    None
                },
                wind,
            };
            let _ = (r, size);
            Some(parts)
        })();
    }

    fn sync(&mut self, m: &DeskModel, c: &Ctx, animate: bool) {
        let p = c.p;
        let Some(hero) = self.hero_item() else {
            return;
        };
        let Some(metric) = m.get(hero.module).cloned() else {
            return;
        };
        let s = self.hero_text(&metric);
        let o = self.hero_origin(hero.r);
        let rr = self.ruler_rect(hero.r);
        let style = self.style;
        let size = self.plan.size;
        let Some(parts) = self.parts.as_mut() else {
            return;
        };
        let r = hero.r;
        match style {
            Style::Instrument => parts
                .star
                .place(r.origin.x + 19.0, r.origin.y + 16.5, p.clay),
            Style::Field => parts
                .star
                .place(r.origin.x + 31.0, r.origin.y + 29.5, p.clay),
            Style::Correspondence => parts
                .star
                .place(r.origin.x + 27.0, r.origin.y + 24.0, p.clay),
        }
        parts.odo.set(&s, o.x, o.y, p.value(metric.level), animate);
        parts
            .odo
            .hide(style != Style::Instrument && !metric.has_value());
        if let Some(ptr) = &parts.ptr {
            let show = !(metric.module == Module::Net && metric.hist.len() > 1);
            ca::no_actions(|| ca::set_hidden(ptr, !show));
            super::instrument::pointer(ptr, rr, metric.frac, p.data(metric.level), animate);
        }
        if let Some((clip, wind)) = &parts.wind {
            super::field::wind_sweep(
                clip,
                wind,
                rect(0.0, 0.0, size.width, size.height),
                p,
                animate,
                0.14,
            );
        }
    }

    /// 只重画变了的格子；摘要级别变了重画主读数（指示灯、状态词）。
    fn dirty(&self, a: &DeskModel, b: &DeskModel) -> Option<Vec<NSRect>> {
        if a.metrics.len() != b.metrics.len() || a.lang != b.lang {
            return None;
        }
        let mut v = vec![];
        for it in &self.plan.items {
            let changed = a.get(it.module) != b.get(it.module)
                || (it.slot == Slot::Hero && a.level != b.level);
            if changed {
                // “场”的风和点阵、“来信”的点线会画到格子外 2 pt。
                v.push(rect(
                    it.r.origin.x - 2.0,
                    it.r.origin.y - 2.0,
                    it.r.size.width + 4.0,
                    it.r.size.height + 4.0,
                ));
            }
        }
        Some(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all() -> Mods {
        Mods(0xFF)
    }

    #[test]
    fn card_is_the_old_default_size() {
        let p = plan(Layout::Card, Mods::desk_default(), &GEO_INSTRUMENT);
        assert_eq!(p.size, NSSize::new(284.0, 122.0), "默认和 0.1 一样大");
        assert_eq!(p.items[0].slot, Slot::Hero);
        assert_eq!(p.items[0].module, Module::Cpu);
        assert_eq!(p.items.len(), 5);
        // 4 个小格铺满宽度，边界是整数。
        let cells: Vec<_> = p.items[1..].iter().map(|i| i.r).collect();
        assert_eq!(cells[0].origin.x, 0.0);
        assert_eq!(cells[3].origin.x + cells[3].size.width, 284.0);
        assert!(cells.iter().all(|r| r.origin.x.fract() == 0.0));
    }

    #[test]
    fn layouts_grow_with_modules() {
        for g in [GEO_INSTRUMENT, GEO_FIELD, GEO_LETTER] {
            let s = plan(Layout::Strip, all(), &g);
            assert_eq!(s.size.width, 8.0 * g.strip.0);
            let c = plan(Layout::Column, all(), &g);
            assert_eq!(c.size.height, 8.0 * g.row.1 + 2.0 * g.row_pad);
            let gr = plan(
                Layout::Grid,
                Mods::of(&[Module::Cpu, Module::Mem, Module::Temp, Module::Gpu]),
                &g,
            );
            assert_eq!(gr.size, NSSize::new(2.0 * g.grid.0, 2.0 * g.grid.1), "2×2");
            let g6 = plan(Layout::Grid, Mods(0b11_1111), &g);
            assert_eq!(g6.size.height, 3.0 * g.grid.1, "2×3");
            let one = plan(Layout::Grid, Mods::of(&[Module::Disk]), &g);
            assert_eq!(one.size, NSSize::new(g.grid.0, g.grid.1));
            let card8 = plan(Layout::Card, all(), &g);
            assert!(card8.size.width >= 7.0 * g.min_cell_w);
            // 格子不重叠、都在窗口里。
            for p in [&s, &c, &gr, &g6, &card8] {
                for (i, a) in p.items.iter().enumerate() {
                    assert!(
                        a.r.origin.x >= 0.0 && a.r.origin.x + a.r.size.width <= p.size.width + 1e-9
                    );
                    assert!(
                        a.r.origin.y >= 0.0
                            && a.r.origin.y + a.r.size.height <= p.size.height + 1e-9
                    );
                    for b in &p.items[i + 1..] {
                        let ox = a.r.origin.x < b.r.origin.x + b.r.size.width
                            && b.r.origin.x < a.r.origin.x + a.r.size.width;
                        let oy = a.r.origin.y < b.r.origin.y + b.r.size.height
                            && b.r.origin.y < a.r.origin.y + a.r.size.height;
                        assert!(!(ox && oy), "{:?} {:?} 重叠", a, b);
                    }
                }
            }
        }
    }

    #[test]
    fn single_module_card_has_only_hero() {
        let p = plan(Layout::Card, Mods::of(&[Module::Temp]), &GEO_FIELD);
        assert_eq!(p.items.len(), 1);
        assert_eq!(p.size.height, GEO_FIELD.hero_h);
        assert_eq!(Layout::from_u8(9), Layout::Card);
        assert_eq!(Layout::from_u8(3), Layout::Grid);
    }
}
