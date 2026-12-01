//! 界面共用的纯函数：告警级别、名称、菜单栏文字、进程行。
//! 面板和桌面窗口的显示模型在 dash.rs（新版界面，docs/design/spec.md）。

use crate::format;
use crate::sampler::memory::Pressure;
use crate::sampler::process::ProcRow;
use crate::sampler::temperature::ThermalLevel;
use crate::store::Snapshot;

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

/// 菜单栏要显示的值（取整后比较，变了才推送）；具体文字和样式由当前界面风格决定。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct MenuVals {
    pub cpu: Option<i64>,
    pub temp: Option<i64>,
    pub items: format::MenuItems,
}

pub fn menu_vals(s: &Snapshot, items: format::MenuItems) -> MenuVals {
    let r = |v: Option<f64>| {
        v.filter(|x| x.is_finite())
            .map(|x| x.clamp(0.0, 999.0).round() as i64)
    };
    MenuVals {
        cpu: r(s.cpu.as_ref().map(|c| c.total.min(100.0))),
        temp: r(s.thermal.as_ref().map(|t| t.cpu_max)),
        items,
    }
}

pub fn proc_rows(p: &[ProcRow]) -> Vec<(String, String, String)> {
    p.iter()
        .map(|r| {
            (
                r.name.clone(),
                format!("{:.1}%", r.cpu),
                format::mem_bytes(r.rss),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::temperature::TempSource;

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
        let s = Snapshot {
            processes: Some(vec![ProcRow {
                pid: 1,
                cpu: 12.34,
                rss: 300 << 20,
                name: "WindowServer".into(),
            }]),
            ..Default::default()
        };
        assert_eq!(
            proc_rows(s.processes.as_deref().unwrap_or(&[])),
            vec![(
                "WindowServer".to_string(),
                "12.3%".to_string(),
                "300 MB".to_string()
            )]
        );
    }
}
