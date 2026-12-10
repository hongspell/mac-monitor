//! 三套界面风格共用的显示模型：每个模块 1 个主数值 + 1 个图形所需的数据，明细折叠。
//! 纯函数，从快照和语言生成；界面只在模型变化时重绘。数值都量化到显示精度。

use crate::format::{self, DASH};
use crate::i18n::{Key, Lang, t, tf};
use crate::insight::{self, Insight, Level};
use crate::modules::{Mods, Module};
use crate::sampler::battery::ChargeState;
use crate::sampler::cpu::CoreKind;
use crate::sampler::memory::Pressure;
use crate::sampler::temperature::{TempSource, ThermalLevel};
use crate::store::Snapshot;

/// 模块的图形数据。
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Viz {
    #[default]
    None,
    /// 比例 0–1（环、刻度、点阵、细条都用它）。
    Frac(f32),
    /// 历史 0–1，从旧到新。
    Hist(Vec<f32>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardId {
    Cpu,
    Memory,
    Temp,
    Net,
    Disk,
    Battery,
    Gpu,
    Procs,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Card {
    pub id: CardId,
    pub title: &'static str,
    /// 主数值（等宽数字）。
    pub value: String,
    /// 主数值后面的小单位，如 “%”“°C”“GB”“M/s”。
    pub unit: &'static str,
    /// 一行副信息。
    pub sub: String,
    /// 曲线的尺度（只有画历史曲线的卡片有）：时间跨度，如“2 分钟”。空 = 没有曲线或还没有点。
    pub span: String,
    /// 曲线的峰值，如“1.2 MB/s”。
    pub peak: String,
    pub viz: Viz,
    pub level: Level,
    /// 展开后的明细：“名称 值”。
    pub detail: Vec<(String, String)>,
}

impl Card {
    fn empty(id: CardId, title: &'static str) -> Card {
        Card {
            id,
            title,
            value: DASH.into(),
            unit: "",
            sub: String::new(),
            span: String::new(),
            peak: String::new(),
            viz: Viz::None,
            level: Level::Calm,
            detail: vec![],
        }
    }
    pub fn frac(&self) -> f32 {
        match &self.viz {
            Viz::Frac(f) => *f,
            _ => 0.0,
        }
    }

    /// 折叠时画出来的部分是否相同（不看 `detail`：明细几乎每次采样都变，而它只在展开时才画）。
    /// 渲染器算脏矩形用；展开着的那张卡另外比较 `detail`。
    pub fn same_face(&self, o: &Card) -> bool {
        self.id == o.id
            && self.title == o.title
            && self.value == o.value
            && self.unit == o.unit
            && self.sub == o.sub
            && self.span == o.span
            && self.peak == o.peak
            && self.viz == o.viz
            && self.level == o.level
    }
}

/// 一组核（性能核或能效核）：平均值 + 每核占用（0–100，按 5 量化）。核数在运行时从采集结果读取。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CoreGroup {
    pub label: &'static str,
    pub avg: String,
    pub cores: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuCard {
    pub value: String,
    pub level: Level,
    /// 当前总占用 0–1（量化到 1%）。
    pub total: f32,
    pub history: Vec<f32>,
    /// 历史曲线的时间跨度，如“2 分钟”；没有点时为空。
    pub span: String,
    pub groups: Vec<CoreGroup>,
    pub detail: Vec<(String, String)>,
}

impl CpuCard {
    /// 折叠时画出来的部分是否相同。`history`：这套风格画不画 CPU 曲线
    /// （历史每次采样都变，不画它的风格不该因此重画）。
    pub fn same_face(&self, o: &CpuCard, history: bool) -> bool {
        self.value == o.value
            && self.level == o.level
            && self.total == o.total
            && self.groups == o.groups
            && (!history || (self.history == o.history && self.span == o.span))
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DashModel {
    pub lang: Lang,
    pub insight: Insight,
    pub cpu: CpuCard,
    /// 6 个模块，顺序：内存、温度、网络、存储、电池、GPU。
    pub cards: [Card; 6],
    /// 进程前 5：名字、CPU、内存。
    pub procs: Vec<(String, String, String)>,
    /// 面板底部动作条的说明行：“已开机 2 天 18 小时”；还没有数据时为空。
    pub uptime: String,
    /// “保持亮屏”是否开着。界面线程的状态，不来自采集：`dash` 总是填 false，面板宿主视图换模型时补上。
    pub awake: bool,
    /// 面板顶上画不画文字摘要。也是界面这边的设置：`dash` 总是填 true，宿主视图换模型时按设置改。
    /// “来信”风格整篇就是这段文字，不看这个开关。
    pub summary: bool,
}

impl DashModel {
    /// 整个面板念出来的文字（无障碍）：摘要一句，然后每个模块“名称 数值单位，副信息”。面板是自绘的，旁白读不到。
    pub fn spoken(&self) -> String {
        let mut out: Vec<String> = Vec::new();
        let summary: String = self
            .insight
            .tokens
            .iter()
            .map(|t| match t {
                insight::Tok::Text(s) => s.clone(),
                insight::Tok::Num { text, unit } => format!("{text}{unit}"),
            })
            .collect();
        if !summary.is_empty() {
            out.push(summary);
        }
        out.push(format!(
            "CPU {}{}",
            self.cpu.value,
            if self.cpu.value == DASH { "" } else { "%" }
        ));
        for c in &self.cards {
            let unit = if c.value == DASH { "" } else { c.unit };
            let mut s = format!(
                "{} {}{}{unit}",
                c.title,
                c.value,
                if unit.len() > 1 { " " } else { "" }
            );
            if !c.sub.is_empty() {
                s.push_str(", ");
                s.push_str(&c.sub);
            }
            out.push(s);
        }
        for (name, cpu, mem) in &self.procs {
            out.push(format!("{name} {cpu}, {mem}"));
        }
        out.join(". ")
    }
}

impl DeskModel {
    /// 桌面窗口念出来的文字（无障碍）。
    pub fn spoken(&self) -> String {
        self.metrics
            .iter()
            .map(|m| format!("{} {}", m.label, m.joined()))
            .collect::<Vec<_>>()
            .join(", ")
    }
}

impl Default for DashModel {
    fn default() -> Self {
        dash(&Snapshot::default(), Lang::En)
    }
}

pub const CARD_ORDER: [CardId; 6] = [
    CardId::Memory,
    CardId::Temp,
    CardId::Net,
    CardId::Disk,
    CardId::Battery,
    CardId::Gpu,
];

fn level_pct(v: f64, busy: f64, warn: f64, crit: f64) -> Level {
    if v >= crit {
        Level::Crit
    } else if v >= warn {
        Level::Warn
    } else if v >= busy {
        Level::Busy
    } else {
        Level::Calm
    }
}

fn num(v: Option<f64>) -> String {
    match v {
        Some(x) if x.is_finite() => format!("{}", x.clamp(0.0, 999.0).round() as i64),
        _ => DASH.into(),
    }
}

/// 比例，量化到 1%（变化不到 1% 不重绘）。
fn q(f: f64) -> f32 {
    ((f.clamp(0.0, 1.0) * 100.0).round() / 100.0) as f32
}

fn frac(part: u64, total: u64) -> f32 {
    if total == 0 {
        0.0
    } else {
        q(part as f64 / total as f64)
    }
}

/// 归一化到 0–1，满刻度取最近值的最大值（至少 `floor`），让小流量也看得出起伏；量化到 1%。
fn normalize(h: impl Iterator<Item = f32>, floor: f32) -> Vec<f32> {
    let v: Vec<f32> = h.collect();
    let max = v.iter().copied().fold(floor, f32::max);
    v.iter().map(|x| q(f64::from(x / max))).collect()
}

/// 曲线的时间跨度：`points` 个格子 × 每格 2 秒（store::SLOT）。不足 2 分钟写秒数，满了写“2 分钟”；没有点时为空。
pub fn span_label(points: usize, l: Lang) -> String {
    let secs = points as u64 * crate::store::SLOT.as_secs();
    if secs == 0 {
        String::new()
    } else if secs < 120 {
        tf(l, Key::SecsShortFmt, &[&secs.to_string()])
    } else {
        tf(l, Key::MinsShortFmt, &[&(secs / 60).to_string()])
    }
}

fn core5(busy: f64) -> u8 {
    ((busy.clamp(0.0, 100.0) / 5.0).round() * 5.0) as u8
}

pub fn thermal_name(lang: Lang, t: Option<ThermalLevel>) -> &'static str {
    match t {
        Some(ThermalLevel::Nominal) => crate::i18n::t(lang, Key::ThNominal),
        Some(ThermalLevel::Fair) => crate::i18n::t(lang, Key::ThFair),
        Some(ThermalLevel::Serious) => crate::i18n::t(lang, Key::ThSerious),
        Some(ThermalLevel::Critical) => crate::i18n::t(lang, Key::ThCritical),
        None => DASH,
    }
}

pub fn pressure_name(lang: Lang, p: Option<Pressure>) -> &'static str {
    match p {
        Some(Pressure::Normal) => t(lang, Key::PrNormal),
        Some(Pressure::Warning) => t(lang, Key::PrWarning),
        Some(Pressure::Critical) => t(lang, Key::PrCritical),
        None => DASH,
    }
}

fn cpu_card(s: &Snapshot, l: Lang) -> CpuCard {
    let mut c = CpuCard {
        span: span_label(s.history.cpu.series().len(), l),
        history: s
            .history
            .cpu
            .series()
            .into_iter()
            .map(|v| q(f64::from(v / 100.0)))
            .collect(),
        ..Default::default()
    };
    match &s.cpu {
        Some(cpu) => {
            c.value = num(Some(cpu.total));
            c.total = q(cpu.total / 100.0);
            c.level = level_pct(
                cpu.total,
                50.0,
                crate::view::USAGE_WARN,
                crate::view::USAGE_CRIT,
            );
            for (k, label, avg) in [
                (CoreKind::Perf, Key::PCores, cpu.perf_avg),
                (CoreKind::Eff, Key::ECores, cpu.eff_avg),
            ] {
                let cores: Vec<u8> = cpu
                    .cores
                    .iter()
                    .zip(&cpu.kinds)
                    .filter(|(_, kk)| **kk == k)
                    .map(|(u, _)| core5(u.busy()))
                    .collect();
                if !cores.is_empty() {
                    c.groups.push(CoreGroup {
                        label: t(l, label),
                        avg: format::percent(avg),
                        cores,
                    });
                }
            }
            c.detail = vec![
                (t(l, Key::User).into(), format::percent(Some(cpu.user))),
                (t(l, Key::System).into(), format::percent(Some(cpu.system))),
                (t(l, Key::Load).into(), format::load(cpu.load)),
            ];
            if let Some(up) = cpu.uptime {
                c.detail
                    .push((t(l, Key::Uptime).into(), crate::view::uptime_text(up, l)));
            }
        }
        None => c.value = DASH.into(),
    }
    c
}

fn mem_card(s: &Snapshot, l: Lang) -> Card {
    let Some(mm) = &s.memory else {
        return Card {
            viz: Viz::Frac(0.0),
            ..Card::empty(CardId::Memory, t(l, Key::Memory))
        };
    };
    let pct = frac(mm.used, mm.total);
    let swap = match (mm.swap_used, mm.swap_total) {
        (Some(u), Some(tt)) if tt > 0 => {
            format!("{} / {}", format::mem_bytes(u), format::mem_bytes(tt))
        }
        (Some(_), Some(_)) => t(l, Key::Unused).into(),
        _ => DASH.into(),
    };
    Card {
        id: CardId::Memory,
        span: String::new(),
        peak: String::new(),
        title: t(l, Key::Memory),
        value: num(Some(f64::from(pct) * 100.0)),
        unit: "%",
        sub: tf(l, Key::UsedFmt, &[&format::mem_bytes(mm.used)]),
        viz: Viz::Frac(pct),
        // 系统报的压力和占用百分比，取更严重的（和菜单栏同一套线）。
        level: match mm.pressure {
            Some(Pressure::Critical) => Level::Crit,
            Some(Pressure::Warning) => Level::Warn,
            _ => Level::Calm,
        }
        .max(level_pct(
            f64::from(pct) * 100.0,
            101.0,
            crate::view::USAGE_WARN,
            crate::view::USAGE_CRIT,
        )),
        detail: vec![
            (t(l, Key::Total).into(), format::mem_bytes(mm.total)),
            (t(l, Key::App).into(), format::mem_bytes(mm.app)),
            (t(l, Key::Wired).into(), format::mem_bytes(mm.wired)),
            (
                t(l, Key::Compressed).into(),
                format::mem_bytes(mm.compressed),
            ),
            (t(l, Key::Cached).into(), format::mem_bytes(mm.cached)),
            (t(l, Key::Swap).into(), swap),
            (
                t(l, Key::Pressure).into(),
                pressure_name(l, mm.pressure).into(),
            ),
            (
                t(l, Key::Available).into(),
                format::mem_bytes(mm.total.saturating_sub(mm.used)),
            ),
        ],
    }
}

fn temp_card(s: &Snapshot, l: Lang) -> Card {
    let th = s.thermal.as_ref();
    let tmax = th.map(|t| t.cpu_max);
    let soc = th.map(|t| t.source) == Some(TempSource::HidSoc);
    Card {
        id: CardId::Temp,
        span: String::new(),
        peak: String::new(),
        title: if soc { "SoC" } else { t(l, Key::Temp) },
        value: num(tmax),
        unit: "°C",
        sub: thermal_name(l, s.thermal_state).into(),
        viz: Viz::Frac(tmax.map_or(0.0, |v| q(v / 110.0))),
        level: tmax
            .map_or(Level::Calm, |v| {
                level_pct(
                    v,
                    70.0_f64.min(s.limits.temp_warn - 10.0),
                    s.limits.temp_warn,
                    s.limits.temp_crit(),
                )
            })
            .max(match s.thermal_state {
                Some(ThermalLevel::Critical) => Level::Crit,
                Some(ThermalLevel::Serious) => Level::Warn,
                _ => Level::Calm,
            }),
        detail: vec![
            (
                t(l, Key::CpuAvg).into(),
                format::temp(th.map(|t| t.cpu_avg)),
            ),
            ("GPU".into(), format::temp(th.and_then(|t| t.gpu))),
            ("SSD".into(), format::temp(th.and_then(|t| t.ssd))),
            (
                t(l, Key::Battery).into(),
                format::temp(th.and_then(|t| t.battery)),
            ),
        ],
    }
}

fn net_card(s: &Snapshot, l: Lang) -> Card {
    let net = s.network.as_ref();
    let (rx, rx_unit) = format::rate_compact(net.map(|n| n.rx_rate));
    let (tx, tx_unit) = format::rate_compact(net.map(|n| n.tx_rate));
    // 曲线的尺度：跨度 = 格数 × 2 秒；峰值 = 曲线上最高的那个点（曲线按它归一化，不标就看不出量级）。
    let series = s.history.net_rx.series();
    let span = span_label(series.len(), l);
    let peak = if series.is_empty() {
        String::new()
    } else {
        format::rate(Some(f64::from(series.iter().copied().fold(0.0, f32::max))))
    };
    Card {
        id: CardId::Net,
        title: t(l, Key::Network),
        value: rx.clone(),
        unit: rx_unit,
        sub: if tx == DASH {
            format!("↑ {DASH}")
        } else {
            format!("↑ {tx} {tx_unit}")
        },
        span: span.clone(),
        peak: peak.clone(),
        viz: Viz::Hist(normalize(series.iter().copied(), 50_000.0)),
        level: Level::Calm,
        detail: vec![
            (
                t(l, Key::Down).into(),
                if rx == DASH {
                    DASH.into()
                } else {
                    format!("{rx} {rx_unit}")
                },
            ),
            (
                t(l, Key::Up).into(),
                if tx == DASH {
                    DASH.into()
                } else {
                    format!("{tx} {tx_unit}")
                },
            ),
            (
                t(l, Key::Interface).into(),
                net.map_or_else(|| DASH.to_string(), |n| n.interfaces.join(" ")),
            ),
            (
                t(l, Key::Peak).into(),
                if peak.is_empty() {
                    DASH.into()
                } else {
                    peak.clone()
                },
            ),
            (
                t(l, Key::ChartSpan).into(),
                if span.is_empty() {
                    DASH.into()
                } else {
                    tf(l, Key::LastFmt, &[&span])
                },
            ),
        ],
    }
}

fn disk_card(s: &Snapshot, l: Lang) -> Card {
    let Some(v) = s.volumes.as_ref().and_then(|v| v.first()) else {
        return Card {
            viz: Viz::Frac(0.0),
            ..Card::empty(CardId::Disk, t(l, Key::Storage))
        };
    };
    let used = frac(v.used, v.total);
    let mut detail: Vec<(String, String)> = s
        .volumes
        .iter()
        .flatten()
        .map(|v| {
            (
                v.name.clone(),
                format!(
                    "{} / {}",
                    format::disk_bytes(v.available),
                    format::disk_bytes(v.total)
                ),
            )
        })
        .collect();
    let io = s.disk_io.as_ref();
    detail.push((
        t(l, Key::Read).into(),
        format::rate(io.map(|d| d.read_rate)),
    ));
    detail.push((
        t(l, Key::Write).into(),
        format::rate(io.map(|d| d.write_rate)),
    ));
    // 和内存卡片同一套读法：大数字和图形都是“已用”，可用空间放在副信息里。
    // 原来大数字是“可用 313 GB”、图形却画“已用 37%”，两个方向相反。
    Card {
        id: CardId::Disk,
        span: String::new(),
        peak: String::new(),
        title: t(l, Key::Storage),
        value: num(Some(f64::from(used) * 100.0)),
        unit: "%",
        sub: tf(
            l,
            Key::FreeOfFmt,
            &[
                &format::disk_bytes(v.available),
                &format::disk_bytes(v.total),
            ],
        ),
        viz: Viz::Frac(used),
        level: level_pct(f64::from(used) * 100.0, 80.0, 90.0, 95.0),
        detail,
    }
}

fn bat_card(s: &Snapshot, l: Lang) -> Card {
    let Some(b) = &s.battery else {
        return Card {
            viz: Viz::Frac(0.0),
            ..Card::empty(CardId::Battery, t(l, Key::Battery))
        };
    };
    let sub = match (b.state, b.minutes) {
        (ChargeState::Charging, Some(mi)) => tf(l, Key::ChargingFullFmt, &[&format::hm(mi)]),
        (ChargeState::Charging, None) => t(l, Key::Charging).into(),
        (ChargeState::OnAc, _) => t(l, Key::OnAc).into(),
        (ChargeState::Discharging, Some(mi)) => tf(l, Key::LeftFmt, &[&format::hm(mi)]),
        (ChargeState::Discharging, None) => t(l, Key::OnBattery).into(),
    };
    let low = b.state == ChargeState::Discharging;
    Card {
        id: CardId::Battery,
        span: String::new(),
        peak: String::new(),
        title: t(l, Key::Battery),
        value: num(Some(b.percent)),
        unit: "%",
        sub,
        viz: Viz::Frac(q(b.percent / 100.0)),
        level: if low && b.percent < 10.0 {
            Level::Crit
        } else if low && b.percent < 20.0 {
            Level::Warn
        } else {
            Level::Calm
        },
        detail: vec![
            (
                t(l, Key::Health).into(),
                b.health
                    .map_or_else(|| DASH.to_string(), |h| format!("{}%", h.round() as i64)),
            ),
            (
                t(l, Key::Cycles).into(),
                b.cycles.map_or_else(|| DASH.to_string(), |c| c.to_string()),
            ),
            (
                t(l, Key::LowPower).into(),
                t(l, if b.low_power { Key::On } else { Key::Off }).into(),
            ),
            (t(l, Key::Power).into(), format::watts(b.power)),
            (
                t(l, Key::Voltage).into(),
                b.voltage
                    .map_or_else(|| DASH.to_string(), |v| format!("{v:.2} V")),
            ),
        ],
    }
}

fn gpu_card(s: &Snapshot, l: Lang) -> Card {
    Card {
        id: CardId::Gpu,
        span: String::new(),
        peak: String::new(),
        title: t(l, Key::Gpu),
        value: num(s.gpu),
        unit: "%",
        sub: tf(l, Key::SystemPowerFmt, &[&format::watts(s.power)]),
        viz: Viz::Frac(s.gpu.map_or(0.0, |g| q(g / 100.0))),
        level: s
            .gpu
            .map_or(Level::Calm, |g| level_pct(g, 50.0, 85.0, 101.0)),
        detail: vec![(t(l, Key::Power).into(), format::watts(s.power))],
    }
}

pub fn dash(s: &Snapshot, l: Lang) -> DashModel {
    DashModel {
        lang: l,
        insight: insight::summarize(s, l),
        cpu: cpu_card(s, l),
        cards: [
            mem_card(s, l),
            temp_card(s, l),
            net_card(s, l),
            disk_card(s, l),
            bat_card(s, l),
            gpu_card(s, l),
        ],
        procs: s
            .processes
            .as_ref()
            .map(|p| crate::view::proc_rows(p))
            .unwrap_or_default(),
        uptime: s
            .cpu
            .as_ref()
            .and_then(|c| c.uptime)
            .map(|u| tf(l, Key::UptimeMenuFmt, &[&crate::view::uptime_text(u, l)]))
            .unwrap_or_default(),
        awake: false,
        summary: true,
    }
}

/// 桌面窗口里的一个模块：标签、主数值、单位、一行副信息、级别、比例（刻度/点阵用）、历史（曲线用）。
#[derive(Debug, Clone, PartialEq)]
pub struct Metric {
    pub module: Module,
    /// 本地化的模块名（“内存”/“Memory”）；“仪器”风格用 `module.tag()`。
    pub label: &'static str,
    pub value: String,
    pub unit: &'static str,
    pub sub: String,
    pub level: Level,
    pub frac: f32,
    /// 0–1，从旧到新；只有 CPU 和网络有。
    pub hist: Vec<f32>,
}

impl Metric {
    pub fn has_value(&self) -> bool {
        self.value != DASH
    }
    /// 数值和单位连写（“62%”“48°”“1.2M/s”），没有值时是“—”。
    pub fn joined(&self) -> String {
        if self.has_value() {
            format!("{}{}", self.value, self.unit)
        } else {
            DASH.into()
        }
    }
}

/// 桌面窗口：按设置选出的模块（固定顺序），排版由 ui::theme::widget 决定。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeskModel {
    pub lang: Lang,
    /// 智能摘要的级别（“来信”风格用它的状态词）。
    pub level: Level,
    pub metrics: Vec<Metric>,
}

impl DeskModel {
    pub fn get(&self, m: Module) -> Option<&Metric> {
        self.metrics.iter().find(|x| x.module == m)
    }
}

fn card_metric(m: Module, c: Card, hist: Vec<f32>) -> Metric {
    let has = c.value != DASH;
    Metric {
        module: m,
        label: c.title,
        frac: c.frac(),
        unit: if has { c.unit } else { "" },
        value: c.value,
        sub: c.sub,
        level: c.level,
        hist,
    }
}

/// 只算桌面窗口要的模块（每次刷新都要算，不建整个面板模型）。
pub fn desk(s: &Snapshot, l: Lang, mods: Mods) -> DeskModel {
    let metrics = mods
        .iter()
        .map(|m| match m {
            Module::Cpu => {
                let c = cpu_card(s, l);
                Metric {
                    module: m,
                    label: t(l, Key::Cpu),
                    unit: if c.value == DASH { "" } else { "%" },
                    sub: c
                        .groups
                        .iter()
                        .map(|g| format!("{} {}", g.label, g.avg))
                        .collect::<Vec<_>>()
                        .join(" · "),
                    value: c.value,
                    level: c.level,
                    frac: c.total,
                    hist: c.history,
                }
            }
            Module::Mem => card_metric(m, mem_card(s, l), vec![]),
            Module::Temp => {
                let mut x = card_metric(m, temp_card(s, l), vec![]);
                if x.has_value() {
                    x.unit = "°";
                }
                x
            }
            Module::Gpu => card_metric(m, gpu_card(s, l), vec![]),
            Module::Net => {
                let c = net_card(s, l);
                let h = match &c.viz {
                    Viz::Hist(h) => h.clone(),
                    _ => vec![],
                };
                let mut x = card_metric(m, c, h);
                x.frac = x.hist.last().copied().unwrap_or(0.0);
                x
            }
            Module::Bat => card_metric(m, bat_card(s, l), vec![]),
            Module::Disk => card_metric(m, disk_card(s, l), vec![]),
            Module::Power => {
                let w = s.power.filter(|p| p.is_finite());
                Metric {
                    module: m,
                    label: t(l, Key::Power),
                    value: w.map_or_else(|| DASH.to_string(), |w| format!("{w:.1}")),
                    unit: if w.is_some() { "W" } else { "" },
                    sub: tf(
                        l,
                        Key::GpuSubFmt,
                        &[&s.gpu
                            .map_or_else(|| DASH.to_string(), |g| format!("{}%", g.round()))],
                    ),
                    level: Level::Calm,
                    // 30 W 满刻度（M4 Air 满载约 25 W）。
                    frac: w.map_or(0.0, |w| q(w / 30.0)),
                    hist: vec![],
                }
            }
        })
        .collect();
    DeskModel {
        lang: l,
        level: insight::summarize(s, l).level,
        metrics,
    }
}

/// 材质测量用：在典型快照上做第 `n` 次小幅随机变化（确定性的伪随机，不读传感器）。
pub fn jitter_snapshot(n: u64) -> Snapshot {
    let mut s = typical_snapshot();
    let mut x = n
        .wrapping_mul(6364136223846793005)
        .wrapping_add(1442695040888963407);
    let mut rnd = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        (x % 10_000) as f64 / 10_000.0 * 2.0 - 1.0
    };
    if let Some(c) = s.cpu.as_mut() {
        c.total = (c.total + rnd() * 6.0).clamp(1.0, 100.0);
        for u in c.cores.iter_mut() {
            u.user = (u.user + rnd() * 8.0).clamp(0.0, 90.0);
        }
    }
    let hist: Vec<f32> = s.history.cpu.iter().collect();
    s.history.cpu = Default::default();
    for (i, v) in hist.iter().enumerate() {
        let k = (i as u64 + n) as usize % hist.len().max(1);
        s.history.cpu.push(hist.get(k).copied().unwrap_or(*v));
    }
    if let Some(m) = s.memory.as_mut() {
        m.used = (m.used as f64 * (1.0 + rnd() * 0.02)) as u64;
    }
    if let Some(net) = s.network.as_mut() {
        net.rx_rate *= 1.0 + rnd() * 0.5;
        net.tx_rate *= 1.0 + rnd() * 0.5;
    }
    if let Some(t) = s.thermal.as_mut() {
        t.cpu_max += rnd() * 2.0;
    }
    if let Some(b) = s.battery.as_mut() {
        b.percent -= (n % 7) as f64 * 0.2;
    }
    s.gpu = s.gpu.map(|g| (g + rnd() * 4.0).clamp(0.0, 100.0));
    s
}

/// 预览用的典型快照（M4 Air 上一次空闲使用时的读数，取整）。
pub fn typical_snapshot() -> Snapshot {
    use crate::sampler::battery::BatterySnap;
    use crate::sampler::cpu::{CoreUsage, summarize};
    use crate::sampler::disk::VolumeSnap;
    use crate::sampler::diskio::DiskIoSnap;
    use crate::sampler::memory::MemSnap;
    use crate::sampler::network::NetSnap;
    use crate::sampler::process::ProcRow;
    use crate::sampler::temperature::{ThermalLevel, ThermalSnap};

    let mut s = Snapshot::default();
    let busy = [22.0, 14.0, 9.0, 31.0, 6.0, 4.0, 3.0, 8.0, 2.0, 5.0];
    let kinds = [
        CoreKind::Perf,
        CoreKind::Perf,
        CoreKind::Perf,
        CoreKind::Perf,
        CoreKind::Eff,
        CoreKind::Eff,
        CoreKind::Eff,
        CoreKind::Eff,
        CoreKind::Eff,
        CoreKind::Eff,
    ];
    let cores = busy
        .iter()
        .map(|b| CoreUsage {
            user: b * 0.7,
            system: b * 0.3,
        })
        .collect();
    let mut cpu = summarize(cores, &kinds, Some([2.14, 2.31, 2.48]));
    cpu.uptime = Some(2 * 86_400 + 18 * 3600 + 27 * 60);
    s.cpu = Some(cpu);
    // 60 点：低位起伏，中间一次编译尖峰。
    for i in 0..60 {
        let x = i as f32;
        let base = 8.0 + 4.0 * (x * 0.35).sin() + 2.0 * (x * 1.3).cos();
        let spike = if (34..42).contains(&i) {
            38.0 - 4.0 * (x - 37.5).abs()
        } else {
            0.0
        };
        s.history.cpu.push((base + spike.max(0.0)).max(1.0));
        let rx = 40_000.0
            + 30_000.0 * (x * 0.5).sin().abs()
            + if (20..26).contains(&i) {
                900_000.0
            } else {
                0.0
            };
        s.history.net_rx.push(rx);
    }
    s.memory = Some(MemSnap {
        total: 16 << 30,
        used: 10_630_000_000,
        app: 6_120_000_000,
        wired: 2_480_000_000,
        compressed: 2_030_000_000,
        cached: 4_400_000_000,
        free: 900_000_000,
        pressure: Some(Pressure::Normal),
        swap_used: Some(0),
        swap_total: Some(0),
    });
    s.volumes = Some(vec![VolumeSnap {
        name: "Macintosh HD".into(),
        path: "/".into(),
        total: 494_380_000_000,
        available: 312_600_000_000,
        used: 181_780_000_000,
    }]);
    s.network = Some(NetSnap {
        rx_rate: 1_240_000.0,
        tx_rate: 86_000.0,
        interfaces: vec!["en0".into()],
    });
    s.thermal = Some(ThermalSnap {
        source: TempSource::Smc,
        cpu_max: 48.4,
        cpu_avg: 44.1,
        gpu: Some(39.0),
        ssd: Some(36.2),
        battery: Some(30.1),
    });
    s.thermal_state = Some(ThermalLevel::Nominal);
    s.gpu = Some(6.0);
    s.power = Some(6.2);
    s.battery = Some(BatterySnap {
        percent: 74.0,
        state: ChargeState::Discharging,
        minutes: Some(602),
        cycles: Some(227),
        health: Some(91.8),
        voltage: Some(12.09),
        power: Some(-4.5),
        low_power: false,
    });
    s.disk_io = Some(DiskIoSnap {
        read_rate: 210_000.0,
        write_rate: 1_450_000.0,
    });
    s.processes = Some(vec![
        ProcRow {
            pid: 1,
            cpu: 23.4,
            rss: 1_830 << 20,
            name: "Xcode".into(),
        },
        ProcRow {
            pid: 2,
            cpu: 8.1,
            rss: 310 << 20,
            name: "WindowServer".into(),
        },
        ProcRow {
            pid: 3,
            cpu: 4.6,
            rss: 690 << 20,
            name: "Safari".into(),
        },
        ProcRow {
            pid: 4,
            cpu: 2.2,
            rss: 120 << 20,
            name: "Music".into(),
        },
        ProcRow {
            pid: 5,
            cpu: 1.0,
            rss: 18 << 20,
            name: "mac-monitor".into(),
        },
    ]);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spoken_text_covers_summary_and_every_module() {
        let m = dash(&typical_snapshot(), Lang::En);
        let s = m.spoken();
        assert!(s.starts_with("All calm. Xcode is the busiest app"), "{s}");
        for part in [
            "CPU 10%",
            "Memory 62%, 9.90 GB used",
            "Temp 48 °C, Nominal",
            "Network 1.2 MB/s, ↑ 86 KB/s",
            "Storage 37%, 313 GB free / 494 GB",
            "Battery 74%",
            "GPU 6%",
            "Xcode 23.4%",
        ] {
            assert!(s.contains(part), "缺 {part}：{s}");
        }
        let d = desk(&typical_snapshot(), Lang::En, Mods::desk_default());
        assert!(
            d.spoken().starts_with("CPU 10%, Memory 62%"),
            "{}",
            d.spoken()
        );
        // 没有数据时不带单位。
        assert!(
            dash(&Snapshot::default(), Lang::En)
                .spoken()
                .contains("CPU —. Memory —")
        );
    }

    #[test]
    fn same_face_ignores_what_is_not_drawn_when_collapsed() {
        let a = dash(&typical_snapshot(), Lang::En);
        let mut b = a.clone();
        b.cards[0].detail[0].1 = "changed".into();
        b.cpu.detail[0].1 = "changed".into();
        b.cpu.history.push(0.5);
        assert!(a.cards[0].same_face(&b.cards[0]));
        assert!(a.cpu.same_face(&b.cpu, false));
        assert!(!a.cpu.same_face(&b.cpu, true), "画曲线的风格要看历史");
        // 画出来的每一项变了都要算变。
        let mut c = a.clone();
        c.cards[0].sub = "x".into();
        c.cards[1].value = "49".into();
        c.cards[2].viz = Viz::Hist(vec![0.1]);
        c.cards[3].level = Level::Warn;
        for i in 0..4 {
            assert!(!a.cards[i].same_face(&c.cards[i]), "{i}");
        }
        let mut d = a.clone();
        d.cpu.groups[0].cores[0] = 95;
        assert!(!a.cpu.same_face(&d.cpu, false));
    }

    #[test]
    fn span_label_counts_two_second_slots() {
        assert_eq!(span_label(0, Lang::En), "");
        assert_eq!(span_label(1, Lang::En), "2 s");
        assert_eq!(span_label(45, Lang::Zh), "90 秒");
        assert_eq!(span_label(59, Lang::En), "118 s");
        assert_eq!(span_label(60, Lang::En), "2 min");
        assert_eq!(span_label(60, Lang::Zh), "2 分钟");
        // 没有历史时卡片上不标尺度，明细里是“—”。
        let m = dash(&Snapshot::default(), Lang::En);
        assert_eq!(
            (m.cards[2].span.as_str(), m.cards[2].peak.as_str()),
            ("", "")
        );
        assert!(
            m.cards[2]
                .detail
                .contains(&("Peak".to_string(), DASH.to_string()))
        );
        // 尺度变了要算“面”变了（渲染器按它决定重画）。
        let a = dash(&typical_snapshot(), Lang::En);
        let mut b = a.clone();
        b.cards[2].peak = "2.0 MB/s".into();
        assert!(!a.cards[2].same_face(&b.cards[2]));
        let mut c = a.clone();
        c.cpu.span = "90 s".into();
        assert!(a.cpu.same_face(&c.cpu, false) && !a.cpu.same_face(&c.cpu, true));
    }

    #[test]
    fn typical_snapshot_model_both_languages() {
        let m = dash(&typical_snapshot(), Lang::Zh);
        assert_eq!(
            m.insight.text(),
            "一切平稳。Xcode 用得最多，CPU 只用了 10%，温度 48°，不用担心。"
        );
        assert_eq!(m.cpu.groups.len(), 2);
        assert_eq!(m.cpu.groups[0].label, "性能核");
        assert_eq!(m.cpu.groups[0].cores.len(), 4);
        assert_eq!(m.cpu.groups[1].cores.len(), 6);
        assert_eq!(m.cards[0].value, "62");
        assert_eq!(m.cards[0].sub, "已用 9.90 GB");
        assert_eq!(m.cards[1].value, "48");
        assert_eq!(
            (m.cards[2].value.as_str(), m.cards[2].unit),
            ("1.2", "MB/s")
        );
        assert_eq!(m.cards[2].sub, "↑ 86 KB/s");
        // 曲线的尺度：典型快照有 60 个点 = 2 分钟，峰值是那次 0.9 MB/s 的下载。
        assert_eq!(
            (m.cards[2].span.as_str(), m.cards[2].peak.as_str()),
            ("2 分钟", "970 KB/s")
        );
        assert_eq!(m.cpu.span, "2 分钟");
        assert!(
            m.cards[2]
                .detail
                .contains(&("曲线".to_string(), "最近 2 分钟".to_string()))
        );
        // 存储：大数字和图形都是已用（37%），可用空间在副信息里。
        assert_eq!((m.cards[3].value.as_str(), m.cards[3].unit), ("37", "%"));
        assert_eq!(m.cards[3].sub, "可用 313 GB / 494 GB");
        assert_eq!(m.cards[3].viz, Viz::Frac(0.37));
        assert_eq!(m.cards[4].sub, "剩余 10:02");
        assert_eq!(m.procs.len(), 5);
        let e = dash(&typical_snapshot(), Lang::En);
        assert_eq!(e.cards[0].sub, "9.90 GB used");
        assert_eq!(e.cards[4].sub, "10:02 left");
        assert_eq!(e.cards[3].sub, "313 GB free / 494 GB");
        let d = desk(&typical_snapshot(), Lang::En, Mods(0xFF));
        assert_eq!(d.metrics.len(), 8);
        let temp = d.get(Module::Temp).map(Metric::joined);
        assert_eq!(temp.as_deref(), Some("48°"));
        let net = d.get(Module::Net).map(Metric::joined);
        assert_eq!(net.as_deref(), Some("1.2MB/s"));
        assert_eq!(
            d.get(Module::Power).map(Metric::joined).as_deref(),
            Some("6.2W")
        );
        assert_eq!(d.metrics[0].module, Module::Cpu, "固定顺序");
        let only = desk(&typical_snapshot(), Lang::En, Mods::of(&[Module::Disk]));
        assert_eq!(only.metrics.len(), 1);
    }

    #[test]
    fn empty_snapshot_dashes() {
        let m = dash(&Snapshot::default(), Lang::En);
        assert_eq!(m.cpu.value, DASH);
        assert!(m.cards.iter().all(|c| c.value == DASH), "{:?}", m.cards);
        let d = desk(&Snapshot::default(), Lang::Zh, Mods(0xFF));
        assert!(
            d.metrics.iter().all(|m| m.joined() == DASH),
            "{:?}",
            d.metrics
        );
    }

    #[test]
    fn core_groups_from_runtime_kinds() {
        use crate::sampler::cpu::{CoreUsage, summarize};
        // 核心数在运行时从采集结果读取，不写死 4/6：这里 1 个性能核、3 个能效核。
        let mut s = Snapshot::default();
        let cores = vec![
            CoreUsage {
                user: 92.0,
                system: 0.0
            };
            4
        ];
        s.cpu = Some(summarize(
            cores,
            &[CoreKind::Eff, CoreKind::Perf, CoreKind::Eff, CoreKind::Eff],
            None,
        ));
        let m = dash(&s, Lang::En);
        assert_eq!(m.cpu.groups.len(), 2);
        assert_eq!(
            (m.cpu.groups[0].label, m.cpu.groups[0].cores.len()),
            ("P-cores", 1)
        );
        assert_eq!(
            (m.cpu.groups[1].label, m.cpu.groups[1].cores.len()),
            ("E-cores", 3)
        );
        assert_eq!(m.cpu.groups[1].cores, vec![90, 90, 90]);
    }

    #[test]
    fn battery_states_and_soc_label() {
        use crate::sampler::battery::BatterySnap;
        let mut s = typical_snapshot();
        s.battery = Some(BatterySnap {
            percent: 74.0,
            state: ChargeState::Charging,
            minutes: Some(45),
            cycles: None,
            health: None,
            voltage: None,
            power: Some(20.0),
            low_power: false,
        });
        assert_eq!(dash(&s, Lang::Zh).cards[4].sub, "充电中 · 0:45 充满");
        assert_eq!(dash(&s, Lang::En).cards[4].sub, "Charging · full in 0:45");
        if let Some(b) = s.battery.as_mut() {
            b.state = ChargeState::OnAc;
        }
        assert_eq!(dash(&s, Lang::Zh).cards[4].sub, "已接电源");
        if let Some(t) = s.thermal.as_mut() {
            t.source = TempSource::HidSoc;
        }
        assert_eq!(dash(&s, Lang::Zh).cards[1].title, "SoC");
    }

    #[test]
    fn quantization() {
        assert_eq!([0.0, 2.4, 2.6, 97.0, 100.0].map(core5), [0, 0, 5, 95, 100]);
        assert_eq!(
            normalize([0.0f32, 25.0].into_iter(), 100.0),
            vec![0.0, 0.25]
        );
        assert_eq!(
            normalize([0.0f32, 400.0].into_iter(), 100.0),
            vec![0.0, 1.0]
        );
        assert_eq!(q(0.1234), 0.12);
    }
}
