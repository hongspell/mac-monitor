//! 新版界面（docs/design/spec.md）的显示模型：每张卡片 1 个主数值 + 1 个仪表或趋势，明细折叠。
//! 纯函数，从快照生成；界面只在模型变化时重绘。

use crate::format::{self, DASH};
use crate::insight::{self, Insight, Level};
use crate::sampler::battery::ChargeState;
use crate::sampler::cpu::CoreKind;
use crate::sampler::memory::Pressure;
use crate::sampler::temperature::TempSource;
use crate::store::Snapshot;
use crate::view::{TEMP_CRIT_C, TEMP_WARN_C, pressure_name, thermal_name};

/// 卡片里的图形。
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Viz {
    #[default]
    None,
    /// 环形仪表，0–1。
    Ring(f32),
    /// 细条，0–1。
    Bar(f32),
    /// 迷你曲线，0–1，从旧到新。
    Spark(Vec<f32>),
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Card {
    pub title: &'static str,
    /// 主数值（等宽字体、大号）。
    pub value: String,
    /// 主数值后面的小单位，如 “%”“°C”。
    pub unit: &'static str,
    /// 一行副信息。
    pub sub: String,
    pub viz: Viz,
    pub level: Level,
    /// 展开后的明细：“名称 值”。
    pub detail: Vec<(String, String)>,
}

/// 一组核（性能核或能效核）的汇总：平均值 + 每核一个热力格（0–100）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CoreGroup {
    pub label: &'static str,
    pub avg: String,
    pub cells: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CpuCard {
    pub value: String,
    pub level: Level,
    pub history: Vec<f32>,
    pub groups: Vec<CoreGroup>,
    pub detail: Vec<(String, String)>,
}

/// 可展开的卡片。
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

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DashModel {
    pub insight: Insight,
    pub cpu: CpuCard,
    /// 2 列网格里的 6 张小卡片，顺序：内存、温度、网络、存储、电池、GPU。
    pub cards: [Card; 6],
    /// 进程前 5：名字、CPU、内存。折叠时只显示第一行（“主要进程”）。
    pub procs: Vec<(String, String, String)>,
}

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

fn frac(part: u64, total: u64) -> f32 {
    if total == 0 { 0.0 } else { (part as f64 / total as f64).clamp(0.0, 1.0) as f32 }
}

/// 归一化到 0–1，满刻度取最近值的最大值（至少 `floor`），让小流量也看得出起伏。
fn normalize(h: impl Iterator<Item = f32>, floor: f32) -> Vec<f32> {
    let v: Vec<f32> = h.collect();
    let max = v.iter().copied().fold(floor, f32::max);
    v.iter().map(|x| (x / max).clamp(0.0, 1.0)).collect()
}

/// 每核热力格的量化：0–100 取 5 档（0、25、50、75、100），档位不变就不重绘。
pub fn heat_step(busy: f64) -> u8 {
    match busy {
        b if b >= 85.0 => 100,
        b if b >= 60.0 => 75,
        b if b >= 30.0 => 50,
        b if b >= 10.0 => 25,
        _ => 0,
    }
}

fn cpu_card(s: &Snapshot) -> CpuCard {
    let mut c = CpuCard { history: s.history.cpu.iter().map(|v| (v / 100.0).clamp(0.0, 1.0)).collect(), ..Default::default() };
    match &s.cpu {
        Some(cpu) => {
            c.value = num(Some(cpu.total));
            c.level = level_pct(cpu.total, 50.0, 85.0, 101.0);
            for (k, label, avg) in
                [(CoreKind::Perf, "性能核", cpu.perf_avg), (CoreKind::Eff, "能效核", cpu.eff_avg)]
            {
                let cells: Vec<u8> = cpu
                    .cores
                    .iter()
                    .zip(&cpu.kinds)
                    .filter(|(_, kk)| **kk == k)
                    .map(|(u, _)| heat_step(u.busy()))
                    .collect();
                if !cells.is_empty() {
                    c.groups.push(CoreGroup { label, avg: format::percent(avg), cells });
                }
            }
            c.detail = vec![
                ("用户".into(), format::percent(Some(cpu.user))),
                ("系统".into(), format::percent(Some(cpu.system))),
                ("负载".into(), format::load(cpu.load)),
            ];
        }
        None => c.value = DASH.into(),
    }
    c
}

fn mem_card(s: &Snapshot) -> Card {
    // 内存
    match &s.memory {
        Some(mm) => {
            let pct = frac(mm.used, mm.total);
            let lv = match mm.pressure {
                Some(Pressure::Critical) => Level::Crit,
                Some(Pressure::Warning) => Level::Warn,
                _ => Level::Calm,
            };
            let swap = match (mm.swap_used, mm.swap_total) {
                (Some(u), Some(t)) if t > 0 => format!("{} / {}", format::mem_bytes(u), format::mem_bytes(t)),
                (Some(_), Some(_)) => "未使用".into(),
                _ => DASH.into(),
            };
            Card {
                title: "内存",
                value: num(Some(f64::from(pct) * 100.0)),
                unit: "%",
                sub: format!("已用 {}", format::mem_bytes(mm.used)),
                viz: Viz::Ring(pct),
                level: lv,
                detail: vec![
                    ("总量".into(), format::mem_bytes(mm.total)),
                    ("App".into(), format::mem_bytes(mm.app)),
                    ("联动".into(), format::mem_bytes(mm.wired)),
                    ("被压缩".into(), format::mem_bytes(mm.compressed)),
                    ("已缓存".into(), format::mem_bytes(mm.cached)),
                    ("交换".into(), swap),
                    ("压力".into(), pressure_name(mm.pressure).into()),
                    ("可用".into(), format::mem_bytes(mm.total.saturating_sub(mm.used))),
                ],
            }
        }
        None => Card { title: "内存", value: DASH.into(), viz: Viz::Ring(0.0), ..Default::default() },
    }
}

fn temp_card(s: &Snapshot) -> Card {
    // 温度：主数值是 CPU 最高温度，仪表按 0–110 °C。
    let t = s.thermal.as_ref();
    let tmax = t.map(|t| t.cpu_max);
    Card {
        title: if t.map(|t| t.source) == Some(TempSource::HidSoc) { "SoC 温度" } else { "温度" },
        value: num(tmax),
        unit: "°C",
        sub: format!("热状态 {}", thermal_name(s.thermal_state)),
        viz: Viz::Ring(tmax.map_or(0.0, |v| (v / 110.0).clamp(0.0, 1.0) as f32)),
        level: tmax.map_or(Level::Calm, |v| level_pct(v, 70.0, TEMP_WARN_C, TEMP_CRIT_C)),
        detail: vec![
            ("CPU 平均".into(), format::temp(t.map(|t| t.cpu_avg))),
            ("GPU".into(), format::temp(t.and_then(|t| t.gpu))),
            ("SSD".into(), format::temp(t.and_then(|t| t.ssd))),
            ("电池".into(), format::temp(t.and_then(|t| t.battery))),
        ],
    }
}

fn net_card(s: &Snapshot) -> Card {
    // 网络：主数值下载，副信息上传，趋势是下载曲线。
    let net = s.network.as_ref();
    let (rx, rx_unit) = format::rate_compact(net.map(|n| n.rx_rate));
    let (tx, tx_unit) = format::rate_compact(net.map(|n| n.tx_rate));
    Card {
        title: "网络",
        value: rx,
        unit: rx_unit,
        sub: if tx == DASH { format!("↑ {DASH}") } else { format!("↑ {tx} {tx_unit}") },
        viz: Viz::Spark(normalize(s.history.net_rx.iter(), 50_000.0)),
        level: Level::Calm,
        detail: vec![("接口".into(), net.map_or_else(|| DASH.to_string(), |n| n.interfaces.join(" ")))],
    }
}

fn disk_card(s: &Snapshot) -> Card {
    // 存储：主数值是启动卷可用空间，细条是已用比例。
    match s.volumes.as_ref().and_then(|v| v.first()) {
        Some(v) => {
            let used = frac(v.used, v.total);
            let mut detail: Vec<(String, String)> = s
                .volumes
                .iter()
                .flatten()
                .map(|v| (v.name.clone(), format!("可用 {} / {}", format::disk_bytes(v.available), format::disk_bytes(v.total))))
                .collect();
            let io = s.disk_io.as_ref();
            detail.push(("读取".into(), format::rate(io.map(|d| d.read_rate))));
            detail.push(("写入".into(), format::rate(io.map(|d| d.write_rate))));
            Card {
                title: "存储",
                value: format::disk_bytes(v.available),
                unit: "",
                sub: format!("可用 · 共 {}", format::disk_bytes(v.total)),
                viz: Viz::Bar(used),
                level: level_pct(f64::from(used) * 100.0, 80.0, 90.0, 95.0),
                detail,
            }
        }
        None => Card { title: "存储", value: DASH.into(), viz: Viz::Bar(0.0), ..Default::default() },
    }
}

fn bat_card(s: &Snapshot) -> Card {
    // 电池
    match &s.battery {
        Some(b) => {
            let sub = match (b.state, b.minutes) {
                (ChargeState::Charging, Some(mi)) => format!("充电中 · {} 充满", format::hm(mi)),
                (ChargeState::Charging, None) => "充电中".into(),
                (ChargeState::OnAc, _) => "已接电源".into(),
                (ChargeState::Discharging, Some(mi)) => format!("剩余 {}", format::hm(mi)),
                (ChargeState::Discharging, None) => "使用电池".into(),
            };
            let low = b.state == ChargeState::Discharging;
            Card {
                title: "电池",
                value: num(Some(b.percent)),
                unit: "%",
                sub,
                viz: Viz::Bar((b.percent / 100.0).clamp(0.0, 1.0) as f32),
                level: if low && b.percent < 10.0 {
                    Level::Crit
                } else if low && b.percent < 20.0 {
                    Level::Warn
                } else {
                    Level::Calm
                },
                detail: vec![
                    ("健康".into(), b.health.map_or_else(|| DASH.to_string(), |h| format!("{}%", h.round() as i64))),
                    ("循环".into(), b.cycles.map_or_else(|| DASH.to_string(), |c| c.to_string())),
                    ("功率".into(), format::watts(b.power)),
                    ("电压".into(), b.voltage.map_or_else(|| DASH.to_string(), |v| format!("{v:.2} V"))),
                ],
            }
        }
        None => Card { title: "电池", value: DASH.into(), viz: Viz::Bar(0.0), ..Default::default() },
    }
}

fn gpu_card(s: &Snapshot) -> Card {
    // GPU（副信息带整机功耗）
    Card {
        title: "GPU",
        value: num(s.gpu),
        unit: "%",
        sub: format!("整机 {}", format::watts(s.power)),
        viz: Viz::Bar(s.gpu.map_or(0.0, |g| (g / 100.0).clamp(0.0, 1.0) as f32)),
        level: s.gpu.map_or(Level::Calm, |g| level_pct(g, 50.0, 85.0, 101.0)),
        detail: vec![],
    }
}

pub fn dash(s: &Snapshot) -> DashModel {
    DashModel {
        insight: insight::summarize(s),
        cpu: cpu_card(s),
        cards: [mem_card(s), temp_card(s), net_card(s), disk_card(s), bat_card(s), gpu_card(s)],
        procs: s.processes.as_ref().map(|p| crate::view::proc_rows(p)).unwrap_or_default(),
    }
}

/// 两份面板模型之间要重绘的区域。CPU 曲线单独算（实时界面里它是图层，不用重绘内容视图）。
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Dirty {
    pub summary: bool,
    pub cpu: bool,
    pub cpu_history: bool,
    pub tiles: [bool; 6],
    pub procs: bool,
}

impl Dirty {
    /// 内容视图有没有要重绘的地方（不算 CPU 曲线）。
    pub fn any_content(&self) -> bool {
        self.summary || self.cpu || self.procs || self.tiles.iter().any(|t| *t)
    }
}

pub fn dirty(a: &DashModel, b: &DashModel) -> Dirty {
    let mut tiles = [false; 6];
    for (i, t) in tiles.iter_mut().enumerate() {
        *t = a.cards[i] != b.cards[i];
    }
    Dirty {
        summary: a.insight != b.insight,
        cpu: a.cpu.value != b.cpu.value || a.cpu.level != b.cpu.level || a.cpu.groups != b.cpu.groups || a.cpu.detail != b.cpu.detail,
        cpu_history: a.cpu.history != b.cpu.history,
        tiles,
        procs: a.procs != b.procs,
    }
}

/// 桌面窗口的变化：上半的数值、曲线（图层，不用重绘）、下半 4 格。
pub fn desk_dirty(a: &DeskModel, b: &DeskModel) -> (bool, bool, bool) {
    (a.cpu != b.cpu || a.cpu_level != b.cpu_level, a.history != b.history, a.cells != b.cells)
}

/// 桌面窗口：CPU 主数值 + 曲线，下面 4 个小格（内存、温度、网络、电池）。存储变化慢，只放在面板里。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeskModel {
    pub cpu: String,
    pub cpu_level: Level,
    pub history: Vec<f32>,
    pub cells: [(&'static str, String, Level); 4],
}

/// 只算桌面窗口要的 4 张卡（每次刷新都要算，不建整个面板模型）。
pub fn desk(s: &Snapshot) -> DeskModel {
    let (mem, temp, net, bat) = (&mem_card(s), &temp_card(s), &net_card(s), &bat_card(s));
    let cpu = s.cpu.as_ref();
    DeskModel {
        cpu: num(cpu.map(|c| c.total)),
        cpu_level: cpu.map_or(Level::Calm, |c| level_pct(c.total, 50.0, 85.0, 101.0)),
        history: s.history.cpu.iter().map(|v| (v / 100.0).clamp(0.0, 1.0)).collect(),
        cells: [
            ("内存", format!("{}{}", mem.value, mem.unit), mem.level),
            ("温度", if temp.value == DASH { DASH.into() } else { format!("{}°", temp.value) }, temp.level),
            ("下载", format!("{}{}", net.value, net.unit), net.level),
            ("电池", format!("{}{}", bat.value, if bat.value == DASH { "" } else { bat.unit }), bat.level),
        ],
    }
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
    let cores = busy.iter().map(|b| CoreUsage { user: b * 0.7, system: b * 0.3 }).collect();
    s.cpu = Some(summarize(cores, &kinds, Some([2.14, 2.31, 2.48])));
    // 60 点：低位起伏，中间一次编译尖峰。
    for i in 0..60 {
        let x = i as f32;
        let base = 8.0 + 4.0 * (x * 0.35).sin() + 2.0 * (x * 1.3).cos();
        let spike = if (34..42).contains(&i) { 38.0 - 4.0 * (x - 37.5).abs() } else { 0.0 };
        s.history.cpu.push((base + spike.max(0.0)).max(1.0));
        let rx = 40_000.0 + 30_000.0 * (x * 0.5).sin().abs() + if (20..26).contains(&i) { 900_000.0 } else { 0.0 };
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
    s.network = Some(NetSnap { rx_rate: 1_240_000.0, tx_rate: 86_000.0, interfaces: vec!["en0".into()] });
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
    });
    s.disk_io = Some(DiskIoSnap { read_rate: 210_000.0, write_rate: 1_450_000.0 });
    s.processes = Some(vec![
        ProcRow { pid: 1, cpu: 23.4, rss: 1_830 << 20, name: "Xcode".into() },
        ProcRow { pid: 2, cpu: 8.1, rss: 310 << 20, name: "WindowServer".into() },
        ProcRow { pid: 3, cpu: 4.6, rss: 690 << 20, name: "Safari".into() },
        ProcRow { pid: 4, cpu: 2.2, rss: 120 << 20, name: "Music".into() },
        ProcRow { pid: 5, cpu: 1.0, rss: 18 << 20, name: "mac-monitor".into() },
    ]);
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typical_snapshot_model() {
        let m = dash(&typical_snapshot());
        assert_eq!(m.insight.text, "CPU 空闲 · 温度正常 · 主要占用：Xcode");
        assert_eq!(m.cpu.groups.len(), 2);
        assert_eq!(m.cpu.groups[0].label, "性能核");
        assert_eq!(m.cpu.groups[0].cells.len(), 4);
        assert_eq!(m.cpu.groups[1].cells.len(), 6);
        assert_eq!(m.cards[0].value, "62");
        assert_eq!(m.cards[1].value, "48");
        assert_eq!((m.cards[2].value.as_str(), m.cards[2].unit), ("1.2", "M/s"));
        assert_eq!(m.cards[2].sub, "↑ 86 K/s");
        assert_eq!(m.cards[3].value, "313 GB");
        assert_eq!(m.cards[4].sub, "剩余 10:02");
        assert_eq!(m.procs.len(), 5);
        let d = desk(&typical_snapshot());
        assert_eq!(d.cells[1].1, "48°");
        assert_eq!(d.cells[2].1, "1.2M/s");
    }

    #[test]
    fn empty_snapshot_dashes() {
        let m = dash(&Snapshot::default());
        assert_eq!(m.cpu.value, DASH);
        assert!(m.cards.iter().all(|c| c.value == DASH || c.title == "网络" && c.value == DASH));
        let d = desk(&Snapshot::default());
        assert_eq!(d.cells[1].1, DASH);
        assert_eq!(d.cells[3].1, DASH);
    }

    #[test]
    fn dirty_only_changed() {
        let a = dash(&typical_snapshot());
        let mut b = a.clone();
        assert!(!dirty(&a, &b).any_content());
        b.cpu.history.push(0.5);
        let d = dirty(&a, &b);
        assert!(d.cpu_history && !d.cpu && !d.any_content());
        b.cards[2].sub = "↑ 1 K/s".into();
        b.procs.clear();
        let d = dirty(&a, &b);
        assert_eq!(d.tiles, [false, false, true, false, false, false]);
        assert!(d.procs && !d.summary);
        let da = desk(&typical_snapshot());
        let mut db = da.clone();
        assert_eq!(desk_dirty(&da, &db), (false, false, false));
        db.cells[0].1 = "1%".into();
        assert_eq!(desk_dirty(&da, &db), (false, false, true));
        db.history.push(0.1);
        assert_eq!(desk_dirty(&da, &db), (false, true, true));
    }

    #[test]
    fn core_groups_from_runtime_kinds() {
        use crate::sampler::cpu::{CoreUsage, summarize};
        // 核心数在运行时从采集结果读取，不写死 4/6：这里 1 个性能核、3 个能效核。
        let mut s = Snapshot::default();
        let cores = vec![CoreUsage { user: 90.0, system: 0.0 }; 4];
        s.cpu = Some(summarize(cores, &[CoreKind::Eff, CoreKind::Perf, CoreKind::Eff, CoreKind::Eff], None));
        let m = dash(&s);
        assert_eq!(m.cpu.groups.len(), 2);
        assert_eq!((m.cpu.groups[0].label, m.cpu.groups[0].cells.len()), ("性能核", 1));
        assert_eq!((m.cpu.groups[1].label, m.cpu.groups[1].cells.len()), ("能效核", 3));
        assert_eq!(m.cpu.groups[1].cells, vec![100, 100, 100]);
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
        });
        assert_eq!(dash(&s).cards[4].sub, "充电中 · 0:45 充满");
        if let Some(b) = s.battery.as_mut() {
            b.state = ChargeState::OnAc;
        }
        assert_eq!(dash(&s).cards[4].sub, "已接电源");
        if let Some(t) = s.thermal.as_mut() {
            t.source = TempSource::HidSoc;
        }
        assert_eq!(dash(&s).cards[1].title, "SoC 温度");
    }

    #[test]
    fn heat_steps() {
        assert_eq!([0.0, 9.9, 10.0, 45.0, 60.0, 90.0].map(heat_step), [0, 0, 25, 50, 75, 100]);
    }

    #[test]
    fn normalize_has_floor() {
        assert_eq!(normalize([0.0f32, 25.0].into_iter(), 100.0), vec![0.0, 0.25]);
        assert_eq!(normalize([0.0f32, 400.0].into_iter(), 100.0), vec![0.0, 1.0]);
    }
}
