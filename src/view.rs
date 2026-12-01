//! 把快照变成界面要显示的文字和比例（纯函数）。
//! 界面只在这些值变化时才重绘，所以这里的量化精度就是“显示精度”。

use crate::format::{self, DASH};
use crate::sampler::battery::{BatterySnap, ChargeState};
use crate::sampler::cpu::CoreKind;
use crate::sampler::memory::Pressure;
use crate::sampler::process::ProcRow;
use crate::sampler::temperature::{TempSource, ThermalLevel};
use crate::store::Snapshot;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CoreGroup {
    pub title: String,
    /// 每核占用，0–200（即 0.5% 精度）。
    pub cores: Vec<u16>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VolumeRow {
    pub name: String,
    pub detail: String,
    pub frac: u16,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PanelModel {
    pub cpu_total: String,
    pub cpu_detail: String,
    pub load: String,
    pub groups: Vec<CoreGroup>,
    /// 最近 60 个点，0–100 取整。
    pub cpu_history: Vec<u8>,
    pub mem_total: String,
    /// App、联动、被压缩各占总内存的比例，0–200。
    pub mem_parts: [u16; 3],
    pub mem_legend: [String; 3],
    pub mem_extra: String,
    pub pressure: String,
    pub volumes: Vec<VolumeRow>,
    pub disk_io: String,
    pub net_rx: String,
    pub net_tx: String,
    /// 温度区：标题右侧的来源说明，以及 4 个“名称 值”格子。
    pub temp_note: String,
    pub temps: [(String, String); 4],
    pub thermal_state: String,
    pub gpu: String,
    pub gpu_frac: u16,
    pub power: String,
    pub battery: String,
    pub battery_frac: u16,
    pub battery_detail: String,
    /// 进程前 5：名字、CPU、内存。
    pub procs: Vec<(String, String, String)>,
}

/// 菜单栏文字的告警级别（阈值变色，不发通知，D-031）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Alert {
    #[default]
    Normal,
    Warn,
    Critical,
}

pub const TEMP_WARN_C: f64 = 85.0;
pub const TEMP_CRIT_C: f64 = 95.0;

/// CPU 温度、内存压力、热状态三者取最严重的。
pub fn alert(s: &Snapshot) -> Alert {
    let t = match s.thermal.as_ref().map(|t| t.cpu_max) {
        Some(c) if c >= TEMP_CRIT_C => Alert::Critical,
        Some(c) if c >= TEMP_WARN_C => Alert::Warn,
        _ => Alert::Normal,
    };
    let m = match s.memory.as_ref().and_then(|m| m.pressure) {
        Some(Pressure::Critical) => Alert::Critical,
        Some(Pressure::Warning) => Alert::Warn,
        _ => Alert::Normal,
    };
    let th = match s.thermal_state {
        Some(ThermalLevel::Critical) => Alert::Critical,
        Some(ThermalLevel::Serious) => Alert::Warn,
        _ => Alert::Normal,
    };
    t.max(m).max(th)
}

/// 面板分区：CPU、内存、存储、网络、温度、GPU 和功耗、电池、进程。
pub const PANEL_SECTIONS: usize = 8;

/// 两份面板模型之间内容变了的分区。只重绘这些分区，重绘面积小，Core Animation 每次分配的缓冲也小。
pub fn panel_dirty_sections(a: &PanelModel, b: &PanelModel) -> [bool; PANEL_SECTIONS] {
    [
        a.cpu_total != b.cpu_total
            || a.cpu_detail != b.cpu_detail
            || a.load != b.load
            || a.groups != b.groups
            || a.cpu_history != b.cpu_history,
        a.mem_total != b.mem_total
            || a.mem_parts != b.mem_parts
            || a.mem_legend != b.mem_legend
            || a.mem_extra != b.mem_extra
            || a.pressure != b.pressure,
        a.volumes != b.volumes || a.disk_io != b.disk_io,
        a.net_rx != b.net_rx || a.net_tx != b.net_tx,
        a.temp_note != b.temp_note || a.temps != b.temps || a.thermal_state != b.thermal_state,
        a.gpu != b.gpu || a.gpu_frac != b.gpu_frac || a.power != b.power,
        a.battery != b.battery || a.battery_frac != b.battery_frac || a.battery_detail != b.battery_detail,
        a.procs != b.procs,
    ]
}

/// 桌面窗口：6 行“名称 值”，CPU 行带迷你曲线。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DesktopModel {
    pub rows: [(String, String); 6],
    pub cpu_history: Vec<u8>,
}

fn pct(x: f64) -> u16 {
    (x.clamp(0.0, 100.0) * 2.0).round() as u16
}

fn kind_title(k: CoreKind) -> &'static str {
    match k {
        CoreKind::Perf => "性能核",
        CoreKind::Eff => "能效核",
        CoreKind::Unknown => "核心",
    }
}

pub fn pressure_name(p: Option<Pressure>) -> &'static str {
    match p {
        Some(Pressure::Normal) => "正常",
        Some(Pressure::Warning) => "警告",
        Some(Pressure::Critical) => "严重",
        None => DASH,
    }
}

pub fn thermal_name(t: Option<ThermalLevel>) -> &'static str {
    match t {
        Some(ThermalLevel::Nominal) => "正常",
        Some(ThermalLevel::Fair) => "偏高",
        Some(ThermalLevel::Serious) => "严重（降频）",
        Some(ThermalLevel::Critical) => "危急",
        None => DASH,
    }
}

fn charge_text(b: &BatterySnap) -> String {
    match (b.state, b.minutes) {
        (ChargeState::Charging, Some(m)) => format!("充电中，{} 充满", format::hm(m)),
        (ChargeState::Charging, None) => "充电中".into(),
        (ChargeState::OnAc, _) => "已接电源".into(),
        (ChargeState::Discharging, Some(m)) => format!("使用电池，剩余 {}", format::hm(m)),
        (ChargeState::Discharging, None) => "使用电池".into(),
    }
}

/// CPU 温度的标签：SMC 是核心温度；备用来源只能叫“SoC”。
fn cpu_temp_label(src: TempSource) -> &'static str {
    match src {
        TempSource::Smc => "CPU",
        TempSource::HidSoc => "SoC",
    }
}

pub fn panel(s: &Snapshot) -> PanelModel {
    let mut m = PanelModel::default();

    match &s.cpu {
        Some(c) => {
            m.cpu_total = format::percent(Some(c.total));
            m.cpu_detail = format!("用户 {}  系统 {}", format::percent(Some(c.user)), format::percent(Some(c.system)));
            for k in [CoreKind::Perf, CoreKind::Eff, CoreKind::Unknown] {
                let cores: Vec<u16> =
                    c.cores.iter().zip(&c.kinds).filter(|(_, kk)| **kk == k).map(|(u, _)| pct(u.busy())).collect();
                if cores.is_empty() {
                    continue;
                }
                let avg = match k {
                    CoreKind::Perf => c.perf_avg,
                    CoreKind::Eff => c.eff_avg,
                    CoreKind::Unknown => None,
                };
                let title = match avg {
                    Some(a) => format!("{} ×{}  平均 {}", kind_title(k), cores.len(), format::percent(Some(a))),
                    None => format!("{} ×{}", kind_title(k), cores.len()),
                };
                m.groups.push(CoreGroup { title, cores });
            }
        }
        None => {
            m.cpu_total = DASH.into();
            m.cpu_detail = format!("用户 {DASH}  系统 {DASH}");
        }
    }
    m.load = format!("负载 {}", format::load(s.cpu.as_ref().and_then(|c| c.load)));
    m.cpu_history = s.history.cpu.iter().map(|v| v.clamp(0.0, 100.0).round() as u8).collect();

    match &s.memory {
        Some(mem) => {
            m.mem_total = format!("{} / {}", format::mem_bytes(mem.used), format::mem_bytes(mem.total));
            m.mem_parts = [
                format::fraction(mem.app, mem.total),
                format::fraction(mem.wired, mem.total),
                format::fraction(mem.compressed, mem.total),
            ];
            m.mem_legend = [
                format!("App {}", format::mem_bytes(mem.app)),
                format!("联动 {}", format::mem_bytes(mem.wired)),
                format!("被压缩 {}", format::mem_bytes(mem.compressed)),
            ];
            let swap = match (mem.swap_used, mem.swap_total) {
                (Some(u), Some(t)) => format!("{} / {}", format::mem_bytes(u), format::mem_bytes(t)),
                _ => DASH.into(),
            };
            m.mem_extra = format!("已缓存 {}   交换 {}", format::mem_bytes(mem.cached), swap);
            m.pressure = format!("压力 {}", pressure_name(mem.pressure));
        }
        None => {
            m.mem_total = DASH.into();
            m.mem_legend = [format!("App {DASH}"), format!("联动 {DASH}"), format!("被压缩 {DASH}")];
            m.mem_extra = format!("已缓存 {DASH}   交换 {DASH}");
            m.pressure = format!("压力 {DASH}");
        }
    }

    m.volumes = match &s.volumes {
        Some(v) => v
            .iter()
            .map(|v| VolumeRow {
                name: v.name.clone(),
                detail: format!(
                    "已用 {} / {}  可用 {}",
                    format::disk_bytes(v.used),
                    format::disk_bytes(v.total),
                    format::disk_bytes(v.available)
                ),
                frac: format::fraction(v.used, v.total),
            })
            .collect(),
        None => vec![VolumeRow { name: DASH.into(), detail: String::new(), frac: 0 }],
    };

    let io = s.disk_io.as_ref();
    m.disk_io = format!(
        "读 {}   写 {}",
        format::rate(io.map(|d| d.read_rate)),
        format::rate(io.map(|d| d.write_rate))
    );

    let net = s.network.as_ref();
    m.net_rx = format!("↓ {}", format::rate(net.map(|n| n.rx_rate)));
    m.net_tx = format!("↑ {}", format::rate(net.map(|n| n.tx_rate)));

    let t = s.thermal.as_ref();
    let (label, note) = match t.map(|t| t.source) {
        Some(TempSource::HidSoc) => ("SoC 最高", "IOHID 备用来源"),
        _ => ("CPU 最高", ""),
    };
    m.temp_note = note.into();
    m.temps = [
        (label.into(), format::temp(t.map(|t| t.cpu_max))),
        ("平均".into(), format::temp(t.map(|t| t.cpu_avg))),
        ("GPU".into(), format::temp(t.and_then(|t| t.gpu))),
        ("SSD".into(), format::temp(t.and_then(|t| t.ssd))),
    ];
    m.thermal_state = format!(
        "热状态 {}   电池 {}",
        thermal_name(s.thermal_state),
        format::temp(t.and_then(|t| t.battery))
    );

    m.gpu = format::percent(s.gpu);
    m.gpu_frac = s.gpu.map_or(0, pct);
    m.power = format!("整机功耗 {}", format::watts(s.power));

    match &s.battery {
        Some(b) => {
            m.battery = format!("{}  {}", format::percent(Some(b.percent)), charge_text(b));
            m.battery_frac = pct(b.percent);
            let cycles = b.cycles.map_or_else(|| DASH.to_string(), |c| c.to_string());
            let health = b.health.map_or_else(|| DASH.to_string(), |h| format!("{}%", h.round() as i64));
            let volts = b.voltage.map_or_else(|| DASH.to_string(), |v| format!("{v:.2} V"));
            let watts = match b.power {
                Some(p) if p > 0.05 => format!("+{}", format::watts(Some(p))),
                other => format::watts(other.map(|p| if p.abs() < 0.05 { 0.0 } else { p })),
            };
            m.battery_detail = format!("循环 {cycles}  健康 {health}  {volts}  {watts}");
        }
        None => {
            m.battery = DASH.into();
            m.battery_detail = String::new();
        }
    }
    m.procs = match &s.processes {
        Some(p) => proc_rows(p),
        None => vec![(DASH.into(), String::new(), String::new())],
    };
    m
}

pub fn menu_title(s: &Snapshot, items: format::MenuItems) -> String {
    format::menu_title_with(s.cpu.as_ref().map(|c| c.total), s.thermal.as_ref().map(|t| t.cpu_max), items)
}

pub fn proc_rows(p: &[ProcRow]) -> Vec<(String, String, String)> {
    p.iter()
        .map(|r| (r.name.clone(), format!("{:.1}%", r.cpu), format::mem_bytes(r.rss)))
        .collect()
}

/// 桌面窗口的显示模型（量化到显示精度，变了才重绘）。
pub fn desktop(s: &Snapshot) -> DesktopModel {
    let cpu = format::percent(s.cpu.as_ref().map(|c| c.total));
    let mem = match &s.memory {
        Some(m) => format!("{} / {}", format::mem_bytes(m.used), format::mem_bytes(m.total)),
        None => DASH.into(),
    };
    // 桌面上只放启动卷。
    let disk = match s.volumes.as_ref().and_then(|v| v.first()) {
        Some(v) => format!("可用 {} / {}", format::disk_bytes(v.available), format::disk_bytes(v.total)),
        None => DASH.into(),
    };
    let net = s.network.as_ref();
    let net = format!(
        "↓ {}  ↑ {}",
        format::rate(net.map(|n| n.rx_rate)),
        format::rate(net.map(|n| n.tx_rate))
    );
    let temp = match &s.thermal {
        Some(t) => format!("{} {}", cpu_temp_label(t.source), format::temp(Some(t.cpu_max))),
        None => DASH.into(),
    };
    let bat = match &s.battery {
        Some(b) => format!("{}  {}", format::percent(Some(b.percent)), short_charge(b)),
        None => DASH.into(),
    };
    DesktopModel {
        rows: [
            ("CPU".into(), cpu),
            ("内存".into(), mem),
            ("存储".into(), disk),
            ("网络".into(), net),
            ("温度".into(), temp),
            ("电池".into(), bat),
        ],
        cpu_history: s.history.cpu.iter().map(|v| v.clamp(0.0, 100.0).round() as u8).collect(),
    }
}

/// 两份桌面模型之间要重绘的行（CPU 曲线变化算第 0 行）。只重绘这些行，省掉其余行的排版。
pub fn desktop_dirty_rows(old: &DesktopModel, new: &DesktopModel) -> Vec<usize> {
    (0..new.rows.len())
        .filter(|&i| old.rows[i] != new.rows[i] || (i == 0 && old.cpu_history != new.cpu_history))
        .collect()
}

fn short_charge(b: &BatterySnap) -> String {
    match (b.state, b.minutes) {
        (ChargeState::Charging, _) => "充电中".into(),
        (ChargeState::OnAc, _) => "已接电源".into(),
        (ChargeState::Discharging, Some(m)) => format!("剩余 {}", format::hm(m)),
        (ChargeState::Discharging, None) => "使用电池".into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::cpu::{CoreUsage, summarize};
    use crate::sampler::memory::MemSnap;

    #[test]
    fn empty_snapshot_shows_dashes() {
        let m = panel(&Snapshot::default());
        assert_eq!(m.cpu_total, DASH);
        assert_eq!(m.mem_total, DASH);
        assert_eq!(m.net_rx, "↓ —");
        assert_eq!(m.pressure, "压力 —");
        assert!(m.groups.is_empty());
        assert_eq!(menu_title(&Snapshot::default(), Default::default()), crate::format::menu_title(None, None));
        assert_eq!(m.procs.len(), 1);
        assert_eq!(m.temps[0].1, DASH);
        assert_eq!(m.gpu, DASH);
        assert_eq!(m.battery, DASH);
        let d = desktop(&Snapshot::default());
        assert!(d.rows.iter().all(|(_, v)| v == DASH || v.contains(DASH)), "{d:?}");
    }

    #[test]
    fn groups_perf_before_eff() {
        let mut s = Snapshot::default();
        let cores = vec![
            CoreUsage { user: 10.0, system: 0.0 },
            CoreUsage { user: 30.0, system: 0.0 },
            CoreUsage { user: 80.0, system: 20.0 },
        ];
        s.cpu = Some(summarize(cores, &[CoreKind::Eff, CoreKind::Eff, CoreKind::Perf], Some([1.0, 2.0, 3.0])));
        let m = panel(&s);
        assert_eq!(m.groups.len(), 2);
        assert_eq!(m.groups[0].title, "性能核 ×1  平均 100%");
        assert_eq!(m.groups[0].cores, vec![200]);
        assert_eq!(m.groups[1].title, "能效核 ×2  平均 20%");
        assert_eq!(m.groups[1].cores, vec![20, 60]);
        assert_eq!(m.cpu_total, "47%");
        assert_eq!(m.load, "负载 1.00  2.00  3.00");
    }

    fn thermal(src: TempSource) -> crate::sampler::temperature::ThermalSnap {
        crate::sampler::temperature::ThermalSnap {
            source: src,
            cpu_max: 61.6,
            cpu_avg: 55.2,
            gpu: None,
            ssd: Some(38.4),
            battery: Some(30.0),
        }
    }

    #[test]
    fn temperatures_and_sources() {
        let mut s = Snapshot::default();
        s.thermal = Some(thermal(TempSource::Smc));
        s.thermal_state = Some(ThermalLevel::Nominal);
        let m = panel(&s);
        assert_eq!(m.temps[0], ("CPU 最高".to_string(), "62 °C".to_string()));
        assert_eq!(m.temps[2].1, DASH, "GPU 空闲时是占位值，显示“—”");
        assert_eq!(m.temps[3].1, "38 °C");
        assert_eq!(m.thermal_state, "热状态 正常   电池 30 °C");
        assert!(menu_title(&s, Default::default()).ends_with("62°"));
        assert_eq!(desktop(&s).rows[4].1, "CPU 62 °C");
        s.thermal = Some(thermal(TempSource::HidSoc));
        assert_eq!(panel(&s).temps[0].0, "SoC 最高");
        assert_eq!(desktop(&s).rows[4].1, "SoC 62 °C");
    }

    #[test]
    fn panel_dirty_sections_only_changed() {
        let a = PanelModel::default();
        let mut b = a.clone();
        assert_eq!(panel_dirty_sections(&a, &b), [false; PANEL_SECTIONS]);
        b.net_rx = "↓ 1 KB/s".into();
        b.cpu_history.push(3);
        assert_eq!(panel_dirty_sections(&a, &b), [true, false, false, true, false, false, false, false]);
        let mut c = a.clone();
        c.battery_detail = "x".into();
        c.disk_io = "y".into();
        assert_eq!(panel_dirty_sections(&a, &c), [false, false, true, false, false, false, true, false]);
    }

    #[test]
    fn desktop_dirty_rows_only_changed() {
        let a = DesktopModel::default();
        let mut b = a.clone();
        assert!(desktop_dirty_rows(&a, &b).is_empty());
        b.rows[3].1 = "↓ 1 KB/s".into();
        b.rows[5].1 = "90%".into();
        assert_eq!(desktop_dirty_rows(&a, &b), vec![3, 5]);
        let mut c = a.clone();
        c.cpu_history.push(12);
        assert_eq!(desktop_dirty_rows(&a, &c), vec![0]);
    }

    #[test]
    fn alert_levels() {
        let mut s = Snapshot::default();
        assert_eq!(alert(&s), Alert::Normal);
        s.thermal = Some(thermal(TempSource::Smc));
        assert_eq!(alert(&s), Alert::Normal);
        if let Some(t) = s.thermal.as_mut() {
            t.cpu_max = 86.0;
        }
        assert_eq!(alert(&s), Alert::Warn);
        s.thermal_state = Some(ThermalLevel::Critical);
        assert_eq!(alert(&s), Alert::Critical, "取最严重的");
        s.thermal_state = Some(ThermalLevel::Fair);
        if let Some(t) = s.thermal.as_mut() {
            t.cpu_max = 95.0;
        }
        assert_eq!(alert(&s), Alert::Critical);
    }

    #[test]
    fn process_rows() {
        let mut s = Snapshot::default();
        s.processes = Some(vec![ProcRow { pid: 1, cpu: 12.34, rss: 300 << 20, name: "WindowServer".into() }]);
        assert_eq!(panel(&s).procs, vec![("WindowServer".to_string(), "12.3%".to_string(), "300 MB".to_string())]);
    }

    #[test]
    fn battery_texts() {
        let mut s = Snapshot::default();
        s.battery = Some(BatterySnap {
            percent: 74.0,
            state: ChargeState::Discharging,
            minutes: Some(602),
            cycles: Some(227),
            health: Some(91.79),
            voltage: Some(12.095),
            power: Some(-4.475),
        });
        let m = panel(&s);
        assert_eq!(m.battery, "74%  使用电池，剩余 10:02");
        assert_eq!(m.battery_frac, 148);
        assert_eq!(m.battery_detail, "循环 227  健康 92%  12.10 V  -4.5 W");
        assert_eq!(desktop(&s).rows[5].1, "74%  剩余 10:02");
        if let Some(b) = s.battery.as_mut() {
            b.state = ChargeState::Charging;
            b.power = Some(20.0);
            b.minutes = Some(45);
        }
        let m = panel(&s);
        assert_eq!(m.battery, "74%  充电中，0:45 充满");
        assert!(m.battery_detail.ends_with("+20.0 W"));
    }

    #[test]
    fn small_change_below_display_precision_is_equal() {
        let mut a = Snapshot::default();
        a.memory = Some(MemSnap {
            total: 16 << 30,
            used: 8 << 30,
            app: 5 << 30,
            wired: 2 << 30,
            compressed: 1 << 30,
            cached: 3 << 30,
            free: 8 << 30,
            pressure: Some(Pressure::Normal),
            swap_used: Some(0),
            swap_total: Some(0),
        });
        let mut b = a.clone();
        if let Some(m) = b.memory.as_mut() {
            m.app += 4096;
            m.used += 4096;
        }
        assert_eq!(panel(&a), panel(&b));
        if let Some(m) = b.memory.as_mut() {
            m.used += 1 << 30;
        }
        assert_ne!(panel(&a), panel(&b));
    }
}
