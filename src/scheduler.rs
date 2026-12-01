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
    Thermal,
    Gpu,
    Battery,
    Power,
    DiskIo,
    Process,
}

pub const JOBS: [Job; 10] = [
    Job::Cpu,
    Job::Memory,
    Job::Disk,
    Job::Network,
    Job::Thermal,
    Job::Gpu,
    Job::Battery,
    Job::Power,
    Job::DiskIo,
    Job::Process,
];

/// 连续失败多少次后退避。
pub const FAIL_LIMIT: u32 = 5;
pub const BACKOFF: Duration = Duration::from_secs(60);

/// 谁在显示：决定哪些项要采、采多快。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Mode {
    pub panel_open: bool,
    /// 桌面窗口开着且没被完全遮挡。
    pub desktop: bool,
    pub low_power: bool,
    /// 面板关闭时菜单栏和桌面窗口的刷新间隔（秒）：3、5、10；0 表示默认 3（D-028）。
    pub refresh: u8,
}

/// 刷新间隔设置允许的值。
pub const REFRESH_CHOICES: [u8; 3] = [3, 5, 10];
pub const REFRESH_DEFAULT: u8 = 3;

/// 不在允许范围内的值一律回到默认。
pub fn sanitize_refresh(v: i64) -> u8 {
    REFRESH_CHOICES
        .iter()
        .copied()
        .find(|c| i64::from(*c) == v)
        .unwrap_or(REFRESH_DEFAULT)
}

/// 每项的采样间隔；None 表示当前没有界面显示它，不采。
/// - 菜单栏（总在）：CPU 使用率、CPU 温度、内存（压力用于阈值变色）按刷新间隔（默认 3 秒，D-025、D-028）。
/// - 桌面窗口（可见时）：另加网速（刷新间隔），卷容量 60 秒，电池 30 秒。
/// - 面板（打开时，与刷新间隔设置无关）：CPU、网速、内存、GPU、磁盘读写 2 秒，温度 4 秒，功耗和进程 5 秒。
pub fn interval(job: Job, mode: Mode) -> Option<Duration> {
    let p = mode.panel_open;
    let shown = p || mode.desktop;
    let base = u64::from(if mode.refresh == 0 {
        REFRESH_DEFAULT
    } else {
        mode.refresh
    });
    let secs = |s: u64| Some(Duration::from_secs(s));
    let iv = match job {
        Job::Cpu | Job::Memory => secs(if p { 2 } else { base }),
        Job::Thermal => secs(if p { 4 } else { base }),
        Job::Network if p => secs(2),
        Job::Network if mode.desktop => secs(base),
        Job::Disk if shown => secs(60),
        Job::Battery if shown => secs(30),
        Job::Gpu | Job::DiskIo if p => secs(2),
        Job::Power | Job::Process if p => secs(5),
        _ => None,
    }?;
    let base = iv;
    Some(if mode.low_power { base * 2 } else { base })
}

/// 定时器周期 = 当前启用的最短间隔（面板关闭时为刷新间隔，打开时 2 秒，低电量模式加倍）。
pub fn period(mode: Mode) -> Duration {
    JOBS.iter()
        .filter_map(|j| interval(*j, mode))
        .min()
        .unwrap_or(Duration::from_secs(2))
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

pub fn idx(job: Job) -> usize {
    JOBS.iter().position(|j| *j == job).unwrap_or(0)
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
            s.next_due = Some(
                now + if s.failures >= FAIL_LIMIT {
                    BACKOFF.max(iv)
                } else {
                    iv
                },
            );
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

    const CLOSED: Mode = Mode {
        panel_open: false,
        desktop: false,
        low_power: false,
        refresh: 3,
    };
    const DESK: Mode = Mode {
        panel_open: false,
        desktop: true,
        low_power: false,
        refresh: 3,
    };
    const OPEN: Mode = Mode {
        panel_open: true,
        desktop: false,
        low_power: false,
        refresh: 3,
    };

    fn enabled(mode: Mode) -> Vec<Job> {
        JOBS.iter()
            .copied()
            .filter(|j| interval(*j, mode).is_some())
            .collect()
    }

    #[test]
    fn menu_bar_only_samples_cpu_memory_and_temperature() {
        assert_eq!(interval(Job::Cpu, CLOSED), Some(Duration::from_secs(3)));
        assert_eq!(interval(Job::Thermal, CLOSED), Some(Duration::from_secs(3)));
        // 内存压力用于菜单栏阈值变色，所以总在采。
        assert_eq!(enabled(CLOSED), vec![Job::Cpu, Job::Memory, Job::Thermal]);
        assert_eq!(period(CLOSED), Duration::from_secs(3));
        assert_eq!(period(OPEN), Duration::from_secs(2));
    }

    #[test]
    fn desktop_adds_its_rows_but_not_panel_only_jobs() {
        assert_eq!(
            enabled(DESK),
            vec![
                Job::Cpu,
                Job::Memory,
                Job::Disk,
                Job::Network,
                Job::Thermal,
                Job::Battery
            ]
        );
        assert_eq!(interval(Job::Network, DESK), Some(Duration::from_secs(3)));
        assert_eq!(
            period(DESK),
            Duration::from_secs(3),
            "桌面窗口不提高唤醒频率"
        );
        assert_eq!(enabled(OPEN), JOBS.to_vec());
        assert_eq!(interval(Job::Power, OPEN), Some(Duration::from_secs(5)));
        assert_eq!(interval(Job::Process, OPEN), Some(Duration::from_secs(5)));
        assert_eq!(
            interval(Job::Process, DESK),
            None,
            "进程列表只在面板打开时采"
        );
    }

    #[test]
    fn refresh_setting_applies_only_when_panel_closed() {
        let slow = Mode {
            refresh: 10,
            ..DESK
        };
        assert_eq!(interval(Job::Cpu, slow), Some(Duration::from_secs(10)));
        assert_eq!(interval(Job::Network, slow), Some(Duration::from_secs(10)));
        assert_eq!(period(slow), Duration::from_secs(10));
        let open = Mode {
            panel_open: true,
            ..slow
        };
        assert_eq!(period(open), Duration::from_secs(2));
        assert_eq!(
            interval(
                Job::Cpu,
                Mode {
                    refresh: 0,
                    ..CLOSED
                }
            ),
            Some(Duration::from_secs(3)),
            "0 表示默认"
        );
        assert_eq!(sanitize_refresh(5), 5);
        assert_eq!(sanitize_refresh(1), 3, "不提供 1 秒");
        assert_eq!(sanitize_refresh(2), 3);
        assert_eq!(sanitize_refresh(-7), 3);
    }

    #[test]
    fn low_power_doubles_everything() {
        let lp = Mode {
            panel_open: true,
            desktop: false,
            low_power: true,
            refresh: 3,
        };
        assert_eq!(interval(Job::Disk, lp), Some(Duration::from_secs(120)));
        assert_eq!(interval(Job::Thermal, lp), Some(Duration::from_secs(8)));
        assert_eq!(period(lp), Duration::from_secs(4));
        assert_eq!(
            period(Mode {
                low_power: true,
                ..CLOSED
            }),
            Duration::from_secs(6)
        );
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
        // 定时器早到 0.2 秒也算到期（容差 1/4 周期）。
        let t1 = t0 + Duration::from_millis(1800);
        assert_eq!(
            s.due(t1, OPEN),
            vec![Job::Cpu, Job::Memory, Job::Network, Job::Gpu, Job::DiskIo]
        );
        assert!(
            s.due(t0 + Duration::from_millis(1400), OPEN).is_empty(),
            "太早不算"
        );
        for j in [Job::Cpu, Job::Memory, Job::Network, Job::Gpu, Job::DiskIo] {
            s.record(j, t1, true, OPEN);
        }
        let t2 = t0 + Duration::from_millis(4000);
        assert_eq!(
            s.due(t2, OPEN),
            vec![
                Job::Cpu,
                Job::Memory,
                Job::Network,
                Job::Thermal,
                Job::Gpu,
                Job::DiskIo
            ]
        );
        assert!(
            s.due(t0 + Duration::from_secs(5), OPEN)
                .contains(&Job::Process)
        );
        assert!(
            !s.due(t0 + Duration::from_secs(59), OPEN)
                .contains(&Job::Disk)
        );
        assert!(
            s.due(t0 + Duration::from_secs(60), OPEN)
                .contains(&Job::Disk)
        );
    }

    #[test]
    fn closing_panel_stops_panel_jobs() {
        let s = Scheduler::default();
        assert_eq!(
            s.due(Instant::now(), CLOSED),
            vec![Job::Cpu, Job::Memory, Job::Thermal]
        );
    }

    #[test]
    fn backoff_after_five_failures_and_recovery() {
        let t0 = Instant::now();
        let mut s = Scheduler::default();
        let mut t = t0;
        for i in 1..=4 {
            s.record(Job::Cpu, t, false, CLOSED);
            assert!(!s.backing_off(Job::Cpu), "第 {i} 次");
            t += Duration::from_secs(3);
            assert!(s.due(t, CLOSED).contains(&Job::Cpu));
        }
        s.record(Job::Cpu, t, false, CLOSED);
        assert!(s.backing_off(Job::Cpu));
        assert!(
            !s.due(t + Duration::from_secs(3), CLOSED)
                .contains(&Job::Cpu)
        );
        assert!(
            !s.due(t + Duration::from_secs(50), CLOSED)
                .contains(&Job::Cpu)
        );
        assert!(
            s.due(t + Duration::from_secs(60), CLOSED)
                .contains(&Job::Cpu)
        );
        // 可见性变化不打断退避。
        s.make_due_now();
        assert!(
            !s.due(t + Duration::from_secs(1), CLOSED)
                .contains(&Job::Cpu)
        );
        // 一次成功即恢复正常间隔。
        let t2 = t + Duration::from_secs(60);
        s.record(Job::Cpu, t2, true, CLOSED);
        assert_eq!(s.failures(Job::Cpu), 0);
        assert!(
            s.due(t2 + Duration::from_secs(3), CLOSED)
                .contains(&Job::Cpu)
        );
    }

    #[test]
    fn make_due_now_after_wake() {
        let t0 = Instant::now();
        let mut s = Scheduler::default();
        for j in [Job::Cpu, Job::Memory, Job::Thermal] {
            s.record(j, t0, true, CLOSED);
        }
        assert!(s.due(t0, CLOSED).is_empty());
        s.make_due_now();
        assert_eq!(s.due(t0, CLOSED), vec![Job::Cpu, Job::Memory, Job::Thermal]);
    }
}
