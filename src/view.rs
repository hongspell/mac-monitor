//! 把快照变成界面要显示的文字和比例（纯函数）。
//! 界面只在这些值变化时才重绘，所以这里的量化精度就是“显示精度”。

use crate::format::{self, DASH};
use crate::sampler::cpu::CoreKind;
use crate::sampler::memory::Pressure;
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
    pub net_rx: String,
    pub net_tx: String,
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

    let net = s.network.as_ref();
    m.net_rx = format!("↓ {}", format::rate(net.map(|n| n.rx_rate)));
    m.net_tx = format!("↑ {}", format::rate(net.map(|n| n.tx_rate)));
    m
}

pub fn menu_title(s: &Snapshot) -> String {
    format::menu_title(s.cpu.as_ref().map(|c| c.total))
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
        assert_eq!(menu_title(&Snapshot::default()), crate::format::menu_title(None));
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
