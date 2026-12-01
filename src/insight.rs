//! 智能摘要：面板顶部一行，按本地规则从快照生成（纯函数，不联网、不用模型）。
//! 规则见 docs/design/spec.md 第 4 节。

use crate::format;
use crate::sampler::battery::ChargeState;
use crate::sampler::memory::Pressure;
use crate::sampler::temperature::ThermalLevel;
use crate::store::Snapshot;

/// 严重程度：决定摘要前面状态点的颜色，也决定片段排序。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Level {
    #[default]
    Calm,
    Busy,
    Warn,
    Crit,
}

impl Level {
    /// 摘要行左侧的状态词。
    pub fn headline(self) -> &'static str {
        match self {
            Level::Calm => "运行平稳",
            Level::Busy => "负载较高",
            Level::Warn => "需要注意",
            Level::Crit => "警告",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Insight {
    pub level: Level,
    /// 最多 3 段，用“ · ”连接。
    pub text: String,
}

/// 最多显示几段。
pub const MAX_SEGMENTS: usize = 3;
/// 进程 CPU 至少这么高才算“主要占用”。
pub const TOP_PROC_MIN: f64 = 10.0;
const NAME_MAX: usize = 14;

/// CPU 用最近 3 个点的平均（约 6 秒），避免摘要随单次采样跳动；没有历史时用当前值。
fn cpu_recent(s: &Snapshot) -> Option<f64> {
    let h: Vec<f32> = s.history.cpu.iter().collect();
    if h.is_empty() {
        return s.cpu.as_ref().map(|c| c.total);
    }
    let tail = &h[h.len().saturating_sub(3)..];
    Some(tail.iter().map(|v| f64::from(*v)).sum::<f64>() / tail.len() as f64)
}

fn cpu_segment(v: f64) -> (Level, &'static str) {
    if v < 15.0 {
        (Level::Calm, "CPU 空闲")
    } else if v < 50.0 {
        (Level::Calm, "CPU 适中")
    } else if v < 85.0 {
        (Level::Busy, "CPU 繁忙")
    } else {
        (Level::Warn, "CPU 满载")
    }
}

fn temp_segment(s: &Snapshot) -> Option<(Level, &'static str)> {
    let max = s.thermal.as_ref().map(|t| t.cpu_max);
    match (s.thermal_state, max) {
        (Some(ThermalLevel::Critical), _) => Some((Level::Crit, "温度危急")),
        (Some(ThermalLevel::Serious), _) => Some((Level::Warn, "已降频")),
        (_, Some(t)) if t >= crate::view::TEMP_CRIT_C => Some((Level::Crit, "温度过高")),
        (_, Some(t)) if t >= crate::view::TEMP_WARN_C => Some((Level::Warn, "温度偏高")),
        (Some(ThermalLevel::Fair), _) => Some((Level::Busy, "温度偏高")),
        (_, Some(_)) | (Some(_), None) => Some((Level::Calm, "温度正常")),
        (None, None) => None,
    }
}

/// 只在异常时出现的片段。
fn anomalies(s: &Snapshot) -> Vec<(Level, String)> {
    let mut v = Vec::new();
    if let Some(m) = &s.memory {
        match m.pressure {
            Some(Pressure::Critical) => v.push((Level::Crit, "内存严重不足".to_string())),
            Some(Pressure::Warning) => v.push((Level::Warn, "内存紧张".to_string())),
            _ => {}
        }
        if let Some(sw) = m.swap_used
            && sw >= 2 << 30
        {
            v.push((Level::Busy, format!("交换 {}", format::mem_bytes(sw))));
        }
    }
    if let Some(vol) = s.volumes.as_ref().and_then(|v| v.first())
        && vol.total > 0
    {
        let free = vol.available as f64 / vol.total as f64;
        if free < 0.05 {
            v.push((Level::Crit, "磁盘将满".to_string()));
        } else if free < 0.10 {
            v.push((Level::Warn, "磁盘空间不足".to_string()));
        }
    }
    if let Some(b) = &s.battery
        && b.state == ChargeState::Discharging
    {
        if b.percent < 10.0 {
            v.push((Level::Crit, "电量极低".to_string()));
        } else if b.percent < 20.0 {
            v.push((Level::Warn, "电量低".to_string()));
        }
    }
    v
}

fn short_name(n: &str) -> String {
    if n.chars().count() <= NAME_MAX {
        n.to_string()
    } else {
        let mut s: String = n.chars().take(NAME_MAX - 1).collect();
        s.push('…');
        s
    }
}

pub fn summarize(s: &Snapshot) -> Insight {
    let mut segs = anomalies(s);
    segs.sort_by_key(|s| std::cmp::Reverse(s.0));
    if let Some(c) = cpu_recent(s) {
        let (l, t) = cpu_segment(c);
        segs.push((l, t.to_string()));
    }
    if let Some((l, t)) = temp_segment(s) {
        segs.push((l, t.to_string()));
    }
    if let Some(p) = s.processes.as_ref().and_then(|p| p.first())
        && p.cpu >= TOP_PROC_MIN
    {
        segs.push((Level::Calm, format!("主要占用：{}", short_name(&p.name))));
    }
    segs.truncate(MAX_SEGMENTS);
    if segs.is_empty() {
        return Insight { level: Level::Calm, text: "正在收集数据…".into() };
    }
    let level = segs.iter().map(|s| s.0).max().unwrap_or_default();
    let text = segs.into_iter().map(|s| s.1).collect::<Vec<_>>().join(" · ");
    Insight { level, text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::battery::BatterySnap;
    use crate::sampler::memory::MemSnap;
    use crate::sampler::process::ProcRow;
    use crate::sampler::temperature::{TempSource, ThermalSnap};

    fn base() -> Snapshot {
        let mut s = Snapshot::default();
        for v in [5.0, 6.0, 7.0] {
            s.history.cpu.push(v);
        }
        s.thermal = Some(ThermalSnap {
            source: TempSource::Smc,
            cpu_max: 48.0,
            cpu_avg: 44.0,
            gpu: None,
            ssd: None,
            battery: None,
        });
        s.thermal_state = Some(ThermalLevel::Nominal);
        s
    }

    fn proc(name: &str, cpu: f64) -> ProcRow {
        ProcRow { pid: 1, cpu, rss: 0, name: name.into() }
    }

    #[test]
    fn idle_with_top_process() {
        let mut s = base();
        s.processes = Some(vec![proc("Xcode", 23.0), proc("WindowServer", 8.0)]);
        let i = summarize(&s);
        assert_eq!(i.text, "CPU 空闲 · 温度正常 · 主要占用：Xcode");
        assert_eq!(i.level, Level::Calm);
    }

    #[test]
    fn low_process_not_named() {
        let mut s = base();
        s.processes = Some(vec![proc("Finder", 3.0)]);
        assert_eq!(summarize(&s).text, "CPU 空闲 · 温度正常");
    }

    #[test]
    fn cpu_uses_recent_average() {
        let mut s = base();
        for v in [90.0, 90.0, 90.0] {
            s.history.cpu.push(v);
        }
        let i = summarize(&s);
        assert!(i.text.starts_with("CPU 满载"), "{}", i.text);
        assert_eq!(i.level, Level::Warn);
    }

    #[test]
    fn anomalies_come_first_and_cap_at_three() {
        let mut s = base();
        s.memory = Some(MemSnap {
            total: 16 << 30,
            used: 15 << 30,
            app: 10 << 30,
            wired: 3 << 30,
            compressed: 2 << 30,
            cached: 0,
            free: 0,
            pressure: Some(Pressure::Warning),
            swap_used: Some(3 << 30),
            swap_total: Some(4 << 30),
        });
        s.processes = Some(vec![proc("Xcode", 50.0)]);
        let i = summarize(&s);
        assert_eq!(i.text, "内存紧张 · 交换 3.00 GB · CPU 空闲");
        assert_eq!(i.level, Level::Warn);
    }

    #[test]
    fn thermal_state_beats_temperature() {
        let mut s = base();
        s.thermal_state = Some(ThermalLevel::Serious);
        assert_eq!(summarize(&s).text, "CPU 空闲 · 已降频");
        s.thermal_state = Some(ThermalLevel::Nominal);
        if let Some(t) = s.thermal.as_mut() {
            t.cpu_max = 96.0;
        }
        let i = summarize(&s);
        assert_eq!(i.text, "CPU 空闲 · 温度过高");
        assert_eq!(i.level, Level::Crit);
    }

    #[test]
    fn low_battery_only_when_discharging() {
        let mut s = base();
        s.battery = Some(BatterySnap {
            percent: 15.0,
            state: ChargeState::Charging,
            minutes: None,
            cycles: None,
            health: None,
            voltage: None,
            power: None,
        });
        assert!(!summarize(&s).text.contains("电量"));
        if let Some(b) = s.battery.as_mut() {
            b.state = ChargeState::Discharging;
        }
        assert!(summarize(&s).text.starts_with("电量低"));
    }

    #[test]
    fn long_names_truncated_and_empty_snapshot() {
        assert_eq!(short_name("com.apple.WebKit.WebContent"), "com.apple.Web…");
        assert_eq!(summarize(&Snapshot::default()).text, "正在收集数据…");
    }
}
