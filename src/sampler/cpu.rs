//! CPU 使用率：两次 tick 计数的差。核类型来自 IORegistry，读不到再用 sysctl perflevel。

use std::time::{Duration, Instant};

use serde::Serialize;

use crate::ffi::iokit;
use crate::ffi::mach::{self, CoreTicks};
use crate::ffi::sysctl;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CoreKind {
    Perf,
    Eff,
    Unknown,
}

/// 单核一次采样的结果，百分比 0–100。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct CoreUsage {
    pub user: f64,
    pub system: f64,
}

impl CoreUsage {
    pub fn busy(&self) -> f64 {
        self.user + self.system
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CpuSnap {
    /// 全部核的平均占用（活动监视器底部“用户 + 系统”的口径），0–100。
    pub total: f64,
    pub user: f64,
    pub system: f64,
    pub cores: Vec<CoreUsage>,
    pub kinds: Vec<CoreKind>,
    pub perf_avg: Option<f64>,
    pub eff_avg: Option<f64>,
    pub load: Option<[f64; 3]>,
    /// 已开机秒数；`summarize` 不填，由采集器补上。
    pub uptime: Option<u64>,
}

/// 一个核两次采样之间的使用率。nice 计入用户态（与 top 一致）。
/// 任一计数倒退（睡眠唤醒、核心重置）或没有经过任何 tick 时返回 None。
pub fn core_usage(prev: &CoreTicks, cur: &CoreTicks) -> Option<CoreUsage> {
    let d = |i: usize| cur[i].checked_sub(prev[i]).map(u64::from);
    let user = d(0)? + d(3)?;
    let system = d(1)?;
    let idle = d(2)?;
    let total = user + system + idle;
    if total == 0 {
        return None;
    }
    let t = total as f64;
    Some(CoreUsage {
        user: user as f64 * 100.0 / t,
        system: system as f64 * 100.0 / t,
    })
}

/// 所有核的使用率；核数变化或任何一个核无效时返回 None（丢弃这个差值样本）。
pub fn usage(prev: &[CoreTicks], cur: &[CoreTicks]) -> Option<Vec<CoreUsage>> {
    if prev.len() != cur.len() || cur.is_empty() {
        return None;
    }
    prev.iter()
        .zip(cur)
        .map(|(p, c)| core_usage(p, c))
        .collect()
}

fn mean(v: impl Iterator<Item = f64>) -> Option<f64> {
    let (s, n) = v.fold((0.0, 0usize), |(s, n), x| (s + x, n + 1));
    (n > 0).then(|| s / n as f64)
}

pub fn summarize(cores: Vec<CoreUsage>, kinds: &[CoreKind], load: Option<[f64; 3]>) -> CpuSnap {
    let kind_of = |i: usize| kinds.get(i).copied().unwrap_or(CoreKind::Unknown);
    let avg_of = |k: CoreKind| {
        mean(
            cores
                .iter()
                .enumerate()
                .filter(|(i, _)| kind_of(*i) == k)
                .map(|(_, c)| c.busy()),
        )
    };
    CpuSnap {
        total: mean(cores.iter().map(CoreUsage::busy)).unwrap_or(0.0),
        user: mean(cores.iter().map(|c| c.user)).unwrap_or(0.0),
        system: mean(cores.iter().map(|c| c.system)).unwrap_or(0.0),
        perf_avg: avg_of(CoreKind::Perf),
        eff_avg: avg_of(CoreKind::Eff),
        kinds: (0..cores.len()).map(kind_of).collect(),
        cores,
        load,
        uptime: None,
    }
}

/// 把 IORegistry 的 (logical-cpu-id, cluster-type) 列表整理成按 CPU 编号排列的核类型。
pub fn kinds_from_registry(nodes: &[(usize, u8)], ncpu: usize) -> Option<Vec<CoreKind>> {
    if nodes.is_empty() {
        return None;
    }
    let mut out = vec![CoreKind::Unknown; ncpu];
    for &(id, t) in nodes {
        let k = match t {
            b'P' => CoreKind::Perf,
            b'E' => CoreKind::Eff,
            _ => CoreKind::Unknown,
        };
        *out.get_mut(id)? = k;
    }
    out.iter().all(|k| *k != CoreKind::Unknown).then_some(out)
}

fn kinds_from_iokit(ncpu: usize) -> Option<Vec<CoreKind>> {
    let cpus = iokit::entry_from_path("IODeviceTree:/cpus")?;
    let nodes: Vec<(usize, u8)> = cpus
        .children("IODeviceTree")
        .iter()
        .filter_map(|c| {
            let id = c.property_i64("logical-cpu-id")?;
            let t = *c.property_bytes("cluster-type")?.first()?;
            Some((usize::try_from(id).ok()?, t))
        })
        .collect();
    kinds_from_registry(&nodes, ncpu)
}

/// sysctl 备用：perflevel0 是性能核，perflevel1 是能效核。只知道数量，不知道编号，
/// 所以只在数量与总数一致时按 Apple Silicon 惯例（能效核编号在前）排列。
fn kinds_from_sysctl(ncpu: usize) -> Option<Vec<CoreKind>> {
    let p = sysctl::int("hw.perflevel0.logicalcpu")? as usize;
    let e = sysctl::int("hw.perflevel1.logicalcpu").unwrap_or(0) as usize;
    if p + e != ncpu {
        return None;
    }
    Some(
        std::iter::repeat_n(CoreKind::Eff, e)
            .chain(std::iter::repeat_n(CoreKind::Perf, p))
            .collect(),
    )
}

/// 求差的最短时间窗。计数每核每秒只走 100 格，窗口太短时既量化得粗，又只截到一瞬间：
/// 打开面板、切换空间这类事件本身就是一阵突发负载，事件触发的立即采样正好落在上面，
/// 0.1 秒的窗口能读出 90% 以上，而同一时刻 2 秒窗口只有十几。不足这个时长就不出新值，
/// 基线留着不动，下一次的窗口从原基线算起。比刚建基线后的补采间隔（0.8 秒，D-044）略短。
pub const MIN_WINDOW: Duration = Duration::from_millis(700);

/// MACMON_CPU_MIN_WINDOW=0 关掉最短时间窗（测量对照）。
fn min_window() -> Duration {
    static V: std::sync::OnceLock<Duration> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        if std::env::var("MACMON_CPU_MIN_WINDOW").is_ok_and(|v| v == "0") {
            Duration::ZERO
        } else {
            MIN_WINDOW
        }
    })
}

/// 一次采样的结果。
#[derive(Debug, Clone, PartialEq)]
pub enum CpuSample {
    Value(CpuSnap),
    /// 只建立了基线（第一次、唤醒后、计数倒退）。
    Baseline,
    /// 离基线太近，没有出新值；上一个值继续有效。
    TooSoon,
}

pub struct CpuCollector {
    prev: Option<(Instant, Vec<CoreTicks>)>,
    kinds: Vec<CoreKind>,
}

impl CpuCollector {
    pub fn new() -> CpuCollector {
        let ncpu = mach::cpu_ticks().map(|t| t.len()).unwrap_or(0);
        let kinds = kinds_from_iokit(ncpu)
            .or_else(|| kinds_from_sysctl(ncpu))
            .unwrap_or_else(|| vec![CoreKind::Unknown; ncpu]);
        CpuCollector { prev: None, kinds }
    }

    /// 丢弃基线，下一次采样只建立基线（唤醒后用）。
    pub fn reset(&mut self) {
        self.prev = None;
    }

    pub fn sample(&mut self) -> Result<CpuSample, String> {
        let now = Instant::now();
        if let Some((at, _)) = &self.prev
            && now.duration_since(*at) < min_window()
        {
            return Ok(CpuSample::TooSoon);
        }
        let cur = mach::cpu_ticks().ok_or("host_processor_info 失败")?;
        let prev = self.prev.replace((now, cur.clone()));
        let Some((at, prev)) = prev else {
            return Ok(CpuSample::Baseline);
        };
        let Some(cores) = usage(&prev, &cur) else {
            return Ok(CpuSample::Baseline);
        };
        if self.kinds.len() != cores.len() {
            self.kinds = vec![CoreKind::Unknown; cores.len()];
        }
        let mut snap = summarize(cores, &self.kinds, mach::load_average());
        snap.uptime = crate::ffi::sysctl::uptime_secs();
        crate::log::trace(&format!(
            "cpu: window {} ms total {:.1}%",
            now.duration_since(at).as_millis(),
            snap.total
        ));
        Ok(CpuSample::Value(snap))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usage_from_tick_delta() {
        let u = core_usage(&[100, 50, 800, 0], &[130, 60, 860, 10]).unwrap_or(CoreUsage {
            user: -1.0,
            system: -1.0,
        });
        // user 30 + nice 10 = 40，system 10，idle 60，共 110。
        assert!((u.user - 40.0 * 100.0 / 110.0).abs() < 1e-9);
        assert!((u.system - 10.0 * 100.0 / 110.0).abs() < 1e-9);
    }

    #[test]
    fn counter_going_backwards_drops_sample() {
        assert_eq!(core_usage(&[100, 0, 100, 0], &[50, 0, 200, 0]), None);
        assert_eq!(core_usage(&[1, 1, 1, 1], &[1, 1, 1, 1]), None);
        assert_eq!(usage(&[[0; 4]], &[[0; 4], [0; 4]]), None);
        assert_eq!(usage(&[], &[]), None);
    }

    #[test]
    fn handles_u32_near_max() {
        let u = core_usage(&[u32::MAX - 10, 0, 0, 0], &[u32::MAX, 0, 10, 0]);
        assert_eq!(u.map(|u| u.user.round()), Some(50.0));
    }

    #[test]
    fn summary_groups_by_kind() {
        let cores = vec![
            CoreUsage {
                user: 10.0,
                system: 0.0,
            },
            CoreUsage {
                user: 20.0,
                system: 10.0,
            },
            CoreUsage {
                user: 90.0,
                system: 10.0,
            },
            CoreUsage {
                user: 50.0,
                system: 0.0,
            },
        ];
        let kinds = [CoreKind::Eff, CoreKind::Eff, CoreKind::Perf, CoreKind::Perf];
        let s = summarize(cores, &kinds, None);
        assert!((s.total - 47.5).abs() < 1e-9);
        assert_eq!(s.eff_avg, Some(20.0));
        assert_eq!(s.perf_avg, Some(75.0));
        assert!((s.user + s.system - s.total).abs() < 1e-9);
    }

    #[test]
    fn registry_order_is_by_logical_id_not_position() {
        let nodes = [(2, b'P'), (0, b'E'), (1, b'E'), (3, b'P')];
        assert_eq!(
            kinds_from_registry(&nodes, 4),
            Some(vec![
                CoreKind::Eff,
                CoreKind::Eff,
                CoreKind::Perf,
                CoreKind::Perf
            ])
        );
        assert_eq!(
            kinds_from_registry(&nodes[..3], 4),
            None,
            "缺核时不用这份结果"
        );
        assert_eq!(kinds_from_registry(&[(9, b'P')], 4), None, "编号越界");
        assert_eq!(kinds_from_registry(&[], 4), None);
    }

    #[test]
    fn second_sample_right_after_baseline_is_too_soon() {
        let mut c = CpuCollector::new();
        assert_eq!(c.sample(), Ok(CpuSample::Baseline));
        // 紧接着再采：窗口只有几微秒，不出值，基线也不动。
        let at = c.prev.as_ref().map(|(t, _)| *t);
        assert_eq!(c.sample(), Ok(CpuSample::TooSoon));
        assert_eq!(c.prev.as_ref().map(|(t, _)| *t), at);
        c.reset();
        assert_eq!(c.sample(), Ok(CpuSample::Baseline));
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_topology_is_4p_6e() {
        let c = CpuCollector::new();
        let p = c.kinds.iter().filter(|k| **k == CoreKind::Perf).count();
        let e = c.kinds.iter().filter(|k| **k == CoreKind::Eff).count();
        assert_eq!((p, e), (4, 6));
    }
}
