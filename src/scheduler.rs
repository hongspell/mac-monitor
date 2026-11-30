//! 调度的纯逻辑：各采集项的间隔、到期判断、失败退避、按可见性启停。
//! 不碰系统接口和时钟源，时间由调用方传入，全部可以单元测试。

use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Job {
    Cpu,
    Memory,
    Disk,
    Network,
}

pub const JOBS: [Job; 4] = [Job::Cpu, Job::Memory, Job::Disk, Job::Network];

/// 连续失败多少次后退避。
pub const FAIL_LIMIT: u32 = 5;
pub const BACKOFF: Duration = Duration::from_secs(60);

/// 谁在显示：决定哪些项要采、采多快。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mode {
    pub panel_open: bool,
    pub low_power: bool,
}

/// 每项的采样间隔；None 表示当前没有界面显示它，不采。
/// 第 1 期：菜单栏只显示 CPU；内存、卷、网络只在面板里。
pub fn interval(job: Job, mode: Mode) -> Option<Duration> {
    let base = match (job, mode.panel_open) {
        (Job::Cpu, false) => Duration::from_secs(2),
        (Job::Cpu, true) => Duration::from_secs(1),
        (Job::Memory, true) => Duration::from_secs(2),
        (Job::Network, true) => Duration::from_secs(1),
        (Job::Disk, true) => Duration::from_secs(60),
        (_, false) => return None,
    };
    Some(if mode.low_power { base * 2 } else { base })
}

/// 定时器周期 = 当前启用的最短间隔（面板关闭时 2 秒，打开时 1 秒，低电量模式加倍）。
pub fn period(mode: Mode) -> Duration {
    JOBS.iter().filter_map(|j| interval(*j, mode)).min().unwrap_or(Duration::from_secs(2))
}

/// 定时器容差：周期的 10%（规则要求不小于 10%）。
pub fn leeway(period: Duration) -> Duration {
    period / 10
}

#[derive(Debug, Clone, Copy, Default)]
struct Slot {
    next_due: Option<Instant>,
    failures: u32,
}

#[derive(Debug, Default)]
pub struct Scheduler {
    slots: [Slot; JOBS.len()],
}

fn idx(job: Job) -> usize {
    match job {
        Job::Cpu => 0,
        Job::Memory => 1,
        Job::Disk => 2,
        Job::Network => 3,
    }
}

impl Scheduler {
    /// 本次触发应运行的项。允许提前 1/4 个周期，抵消定时器容差带来的早到。
    pub fn due(&self, now: Instant, mode: Mode) -> Vec<Job> {
        let slack = period(mode) / 4;
        JOBS.iter()
            .copied()
            .filter(|j| interval(*j, mode).is_some())
            .filter(|j| match self.slots[idx(*j)].next_due {
                None => true,
                Some(t) => t <= now + slack,
            })
            .collect()
    }

    /// 记录一次运行结果，排下一次。
    pub fn record(&mut self, job: Job, now: Instant, ok: bool, mode: Mode) {
        let s = &mut self.slots[idx(job)];
        let iv = interval(job, mode).unwrap_or(BACKOFF);
        if ok {
            s.failures = 0;
            s.next_due = Some(now + iv);
        } else {
            s.failures = s.failures.saturating_add(1);
            s.next_due = Some(now + if s.failures >= FAIL_LIMIT { BACKOFF.max(iv) } else { iv });
        }
    }

    #[cfg(test)]
    pub fn failures(&self, job: Job) -> u32 {
        self.slots[idx(job)].failures
    }

    #[cfg(test)]
    pub fn backing_off(&self, job: Job) -> bool {
        self.failures(job) >= FAIL_LIMIT
    }

    /// 可见性变化或唤醒后：没在退避的项立即到期。
    pub fn make_due_now(&mut self) {
        for s in &mut self.slots {
            if s.failures < FAIL_LIMIT {
                s.next_due = None;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOSED: Mode = Mode { panel_open: false, low_power: false };
    const OPEN: Mode = Mode { panel_open: true, low_power: false };

    #[test]
    fn closed_panel_samples_only_cpu_every_2s() {
        assert_eq!(interval(Job::Cpu, CLOSED), Some(Duration::from_secs(2)));
        for j in [Job::Memory, Job::Disk, Job::Network] {
            assert_eq!(interval(j, CLOSED), None, "{j:?}");
        }
        assert_eq!(period(CLOSED), Duration::from_secs(2));
        assert_eq!(period(OPEN), Duration::from_secs(1));
    }

    #[test]
    fn low_power_doubles_everything() {
        let lp = Mode { panel_open: true, low_power: true };
        assert_eq!(interval(Job::Disk, lp), Some(Duration::from_secs(120)));
        assert_eq!(period(lp), Duration::from_secs(2));
        assert_eq!(period(Mode { panel_open: false, low_power: true }), Duration::from_secs(4));
        assert!(leeway(Duration::from_secs(2)) >= Duration::from_millis(200));
    }

    #[test]
    fn due_follows_intervals_with_tolerance() {
        let t0 = Instant::now();
        let mut s = Scheduler::default();
        assert_eq!(s.due(t0, OPEN), JOBS.to_vec(), "首次全部到期");
        for j in JOBS {
            s.record(j, t0, true, OPEN);
        }
        // 定时器早到 0.1 秒也算到期。
        let t1 = t0 + Duration::from_millis(900);
        assert_eq!(s.due(t1, OPEN), vec![Job::Cpu, Job::Network]);
        s.record(Job::Cpu, t1, true, OPEN);
        s.record(Job::Network, t1, true, OPEN);
        let t2 = t0 + Duration::from_millis(2050);
        assert_eq!(s.due(t2, OPEN), vec![Job::Cpu, Job::Memory, Job::Network]);
        assert!(!s.due(t0 + Duration::from_secs(59), OPEN).contains(&Job::Disk));
        assert!(s.due(t0 + Duration::from_secs(60), OPEN).contains(&Job::Disk));
    }

    #[test]
    fn closing_panel_stops_panel_jobs() {
        let s = Scheduler::default();
        assert_eq!(s.due(Instant::now(), CLOSED), vec![Job::Cpu]);
    }

    #[test]
    fn backoff_after_five_failures_and_recovery() {
        let t0 = Instant::now();
        let mut s = Scheduler::default();
        let mut t = t0;
        for i in 1..=4 {
            s.record(Job::Cpu, t, false, CLOSED);
            assert!(!s.backing_off(Job::Cpu), "第 {i} 次");
            t += Duration::from_secs(2);
            assert!(s.due(t, CLOSED).contains(&Job::Cpu));
        }
        s.record(Job::Cpu, t, false, CLOSED);
        assert!(s.backing_off(Job::Cpu));
        assert!(!s.due(t + Duration::from_secs(2), CLOSED).contains(&Job::Cpu));
        assert!(!s.due(t + Duration::from_secs(50), CLOSED).contains(&Job::Cpu));
        assert!(s.due(t + Duration::from_secs(60), CLOSED).contains(&Job::Cpu));
        // 可见性变化不打断退避。
        s.make_due_now();
        assert!(!s.due(t + Duration::from_secs(1), CLOSED).contains(&Job::Cpu));
        // 一次成功即恢复正常间隔。
        let t2 = t + Duration::from_secs(60);
        s.record(Job::Cpu, t2, true, CLOSED);
        assert_eq!(s.failures(Job::Cpu), 0);
        assert!(s.due(t2 + Duration::from_secs(2), CLOSED).contains(&Job::Cpu));
    }

    #[test]
    fn make_due_now_after_wake() {
        let t0 = Instant::now();
        let mut s = Scheduler::default();
        s.record(Job::Cpu, t0, true, CLOSED);
        assert!(s.due(t0, CLOSED).is_empty());
        s.make_due_now();
        assert_eq!(s.due(t0, CLOSED), vec![Job::Cpu]);
    }
}
