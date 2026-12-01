//! 采集引擎：持有全部采集器和快照，只在采集队列上运行（--dump-once 例外，单线程直接调用）。
//! 每次定时器触发调用一次 `tick`。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2_foundation::NSProcessInfo;
use serde::Serialize;

use crate::log;
use crate::sampler::battery::BatteryCollector;
use crate::sampler::cpu::CpuCollector;
use crate::sampler::disk::DiskCollector;
use crate::sampler::diskio::DiskIoCollector;
use crate::sampler::gpu::GpuCollector;
use crate::sampler::memory::MemoryCollector;
use crate::sampler::network::NetworkCollector;
use crate::sampler::temperature::{ThermalCollector, ThermalLevel};
use crate::scheduler::{self, JOBS, Job, Mode, Scheduler};
use crate::store::Snapshot;
use crate::view::{self, DesktopModel, PanelModel};

/// 菜单栏最快每 2 秒更新一次（留 5% 余量抵消定时器抖动）。
const MENU_MIN_GAP: Duration = Duration::from_millis(1900);

/// 暂停原因，任一成立就暂停全部采集。
pub mod pause {
    pub const SYSTEM_SLEEP: u8 = 1;
    pub const SCREEN_SLEEP: u8 = 2;
    pub const LOCKED: u8 = 4;
    pub const SESSION_INACTIVE: u8 = 8;
}

/// 发给主线程的更新；None 表示该部分不变。
#[derive(Debug, Clone, Default)]
pub struct UiUpdate {
    pub menu: Option<String>,
    pub panel: Option<PanelModel>,
    pub desktop: Option<DesktopModel>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct JobStats {
    pub job: Option<Job>,
    pub calls: u64,
    pub failures: u64,
    pub panics: u64,
    pub total_us: u64,
    pub max_us: u64,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct TickStats {
    pub ticks: u64,
    /// 相邻两次触发间隔与期望周期之差的绝对值。
    pub jitter_mean_ms: f64,
    pub jitter_max_ms: f64,
    #[serde(skip)]
    jitter_sum_ms: f64,
    #[serde(skip)]
    jitter_n: u64,
    #[serde(skip)]
    last: Option<(Instant, Duration)>,
}

pub type Sink = Box<dyn Fn(UiUpdate) + Send>;

pub struct Engine {
    sched: Scheduler,
    cpu: CpuCollector,
    mem: MemoryCollector,
    disk: DiskCollector,
    net: NetworkCollector,
    thermal: ThermalCollector,
    gpu: GpuCollector,
    battery: BatteryCollector,
    disk_io: DiskIoCollector,
    pub snap: Snapshot,
    pub stats: [JobStats; JOBS.len()],
    pub tick_stats: TickStats,
    pub mode: Mode,
    paused: u8,
    /// 低电量模式下所有间隔加倍；selftest 时可关掉检测以测固定节奏。
    pub follow_low_power: bool,
    last_menu: Option<(String, Instant)>,
    pending_menu: bool,
    last_panel: Option<PanelModel>,
    last_desktop: Option<DesktopModel>,
    sink: Option<Sink>,
}

fn job_index(j: Job) -> usize {
    scheduler::idx(j)
}

/// 读当前热状态（NSProcessInfo 维护的值，不是系统调用）。
pub fn current_thermal_state() -> Option<ThermalLevel> {
    ThermalLevel::from_raw(NSProcessInfo::processInfo().thermalState().0)
}

impl Engine {
    pub fn new() -> Engine {
        Engine {
            sched: Scheduler::default(),
            cpu: CpuCollector::new(),
            mem: MemoryCollector::new(),
            disk: DiskCollector,
            net: NetworkCollector::new(),
            thermal: ThermalCollector::new(),
            gpu: GpuCollector::new(),
            battery: BatteryCollector::new(),
            disk_io: DiskIoCollector::new(),
            snap: Snapshot { thermal_state: current_thermal_state(), ..Snapshot::default() },
            stats: JOBS.map(|j| JobStats { job: Some(j), ..Default::default() }),
            tick_stats: TickStats::default(),
            mode: Mode::default(),
            paused: 0,
            follow_low_power: true,
            last_menu: None,
            pending_menu: false,
            last_panel: None,
            last_desktop: None,
            sink: None,
        }
    }

    pub fn set_sink(&mut self, sink: Sink) {
        self.sink = Some(sink);
    }

    pub fn period(&self) -> Duration {
        scheduler::period(self.mode)
    }

    pub fn is_paused(&self) -> bool {
        self.paused != 0
    }

    /// 切换显示模式。之前没在采、现在要采的项：旧值已过期，清掉并重建基线。
    fn set_mode(&mut self, new: Mode) {
        let old = self.mode;
        if old == new {
            return;
        }
        for j in JOBS {
            if scheduler::interval(j, old).is_none() && scheduler::interval(j, new).is_some() {
                self.clear_job(j);
            }
        }
        if new.panel_open && !old.panel_open {
            self.last_panel = None;
        }
        if new.desktop && !old.desktop {
            self.last_desktop = None;
        }
        self.mode = new;
        self.sched.make_due_now();
    }

    fn clear_job(&mut self, j: Job) {
        match j {
            Job::Cpu => {
                self.cpu.reset();
                self.snap.cpu = None;
            }
            Job::Memory => self.snap.memory = None,
            Job::Disk => self.snap.volumes = None,
            Job::Network => {
                self.net.reset();
                self.snap.network = None;
            }
            Job::Thermal => self.snap.thermal = None,
            Job::Gpu => self.snap.gpu = None,
            Job::Battery => self.snap.battery = None,
            Job::Power => self.snap.power = None,
            Job::DiskIo => {
                self.disk_io.reset();
                self.snap.disk_io = None;
            }
        }
    }

    pub fn set_panel_open(&mut self, open: bool) {
        self.set_mode(Mode { panel_open: open, ..self.mode });
    }

    /// 桌面窗口开着且至少部分可见。
    pub fn set_desktop_visible(&mut self, visible: bool) {
        self.set_mode(Mode { desktop: visible, ..self.mode });
    }

    pub fn set_thermal_state(&mut self, t: Option<ThermalLevel>) {
        self.snap.thermal_state = t;
    }

    /// 设置或清除一个暂停原因。从暂停恢复时重建基线（丢弃第一个差值样本）。
    pub fn set_paused(&mut self, reason: u8, on: bool) {
        let was = self.paused != 0;
        if on {
            self.paused |= reason;
        } else {
            self.paused &= !reason;
        }
        if was && self.paused == 0 {
            self.cpu.reset();
            self.net.reset();
            self.disk_io.reset();
            self.snap.cpu = None;
            self.snap.network = None;
            self.snap.disk_io = None;
            self.tick_stats.last = None;
            self.sched.make_due_now();
        }
    }

    fn run_job(&mut self, job: Job) -> Result<(), String> {
        match job {
            Job::Cpu => {
                let r = self.cpu.sample();
                if let Ok(Some(c)) = &r {
                    self.snap.history.cpu.push(c.total as f32);
                }
                match r {
                    Ok(Some(c)) => self.snap.cpu = Some(c),
                    Ok(None) => {}
                    Err(e) => {
                        self.snap.cpu = None;
                        return Err(e);
                    }
                }
            }
            Job::Memory => match self.mem.sample() {
                Ok(m) => {
                    self.snap.history.mem_used.push(m.used as f32);
                    self.snap.memory = Some(m);
                }
                Err(e) => {
                    self.snap.memory = None;
                    return Err(e);
                }
            },
            Job::Disk => match self.disk.sample() {
                Ok(v) => self.snap.volumes = Some(v),
                Err(e) => {
                    self.snap.volumes = None;
                    return Err(e);
                }
            },
            Job::Network => match self.net.sample() {
                Ok(Some(n)) => {
                    self.snap.history.net_rx.push(n.rx_rate as f32);
                    self.snap.history.net_tx.push(n.tx_rate as f32);
                    self.snap.network = Some(n);
                }
                Ok(None) => {}
                Err(e) => {
                    self.snap.network = None;
                    return Err(e);
                }
            },
            Job::Thermal => {
                let r = self.thermal.sample(self.mode.panel_open);
                self.snap.thermal = r.as_ref().ok().cloned();
                r?;
            }
            Job::Gpu => {
                let r = self.gpu.sample();
                self.snap.gpu = r.as_ref().ok().copied();
                r?;
            }
            Job::Battery => {
                let r = self.battery.sample();
                self.snap.battery = r.as_ref().ok().cloned();
                r?;
            }
            Job::Power => {
                let r = self.thermal.system_power();
                self.snap.power = r.as_ref().ok().copied();
                r?;
            }
            Job::DiskIo => match self.disk_io.sample() {
                Ok(Some(d)) => self.snap.disk_io = Some(d),
                Ok(None) => {}
                Err(e) => {
                    self.snap.disk_io = None;
                    return Err(e);
                }
            },
        }
        Ok(())
    }

    /// 运行一项并计时；panic 被拦下，按失败计。
    fn run_guarded(&mut self, job: Job, now: Instant) {
        let t0 = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| self.run_job(job)));
        let us = t0.elapsed().as_micros() as u64;
        let st = &mut self.stats[job_index(job)];
        st.calls += 1;
        st.total_us += us;
        st.max_us = st.max_us.max(us);
        let ok = match r {
            Ok(Ok(())) => true,
            Ok(Err(e)) => {
                st.failures += 1;
                log::error(&format!("{job:?}"), &e);
                false
            }
            Err(_) => {
                st.failures += 1;
                st.panics += 1;
                log::error(&format!("{job:?}-panic"), "采集器 panic，已拦截");
                false
            }
        };
        self.sched.record(job, now, ok, self.mode);
    }

    fn note_tick(&mut self, now: Instant) {
        let ts = &mut self.tick_stats;
        ts.ticks += 1;
        let expected = scheduler::period(self.mode);
        if let Some((prev, prev_expected)) = ts.last
            && prev_expected == expected
        {
            let dev = (now.duration_since(prev).as_secs_f64() - expected.as_secs_f64()).abs() * 1000.0;
            ts.jitter_sum_ms += dev;
            ts.jitter_n += 1;
            ts.jitter_mean_ms = ts.jitter_sum_ms / ts.jitter_n as f64;
            ts.jitter_max_ms = ts.jitter_max_ms.max(dev);
        }
        ts.last = Some((now, expected));
    }

    /// 一次定时触发。返回之后应使用的定时器周期（低电量模式切换时会变）。
    pub fn tick(&mut self) -> Duration {
        autoreleasepool(|_| {
            if self.paused != 0 {
                return self.period();
            }
            let now = Instant::now();
            if self.follow_low_power {
                self.mode.low_power = NSProcessInfo::processInfo().isLowPowerModeEnabled();
            }
            self.note_tick(now);
            for job in self.sched.due(now, self.mode) {
                self.run_guarded(job, now);
            }
            self.publish(now);
            self.period()
        })
    }

    /// 把显示值有变化的部分发给主线程。
    fn publish(&mut self, now: Instant) {
        let Some(sink) = &self.sink else { return };
        let mut up = UiUpdate::default();

        let title = view::menu_title(&self.snap);
        let changed = self.last_menu.as_ref().is_none_or(|(t, _)| *t != title);
        if changed || self.pending_menu {
            let too_soon = self.last_menu.as_ref().is_some_and(|(_, at)| now.duration_since(*at) < MENU_MIN_GAP);
            if too_soon {
                self.pending_menu = true;
            } else if changed {
                self.last_menu = Some((title.clone(), now));
                self.pending_menu = false;
                up.menu = Some(title);
            } else {
                self.pending_menu = false;
            }
        }

        if self.mode.panel_open {
            let p = view::panel(&self.snap);
            if self.last_panel.as_ref() != Some(&p) {
                self.last_panel = Some(p.clone());
                up.panel = Some(p);
            }
        }

        if self.mode.desktop {
            let d = view::desktop(&self.snap);
            if self.last_desktop.as_ref() != Some(&d) {
                self.last_desktop = Some(d.clone());
                up.desktop = Some(d);
            }
        }

        if up.menu.is_some() || up.panel.is_some() || up.desktop.is_some() {
            sink(up);
        }
    }

    /// --dump-once：全部采一遍，等 `gap` 再采一遍（CPU 和网络需要两次采样求差）。
    pub fn sample_all_twice(&mut self, gap: Duration) {
        self.mode.panel_open = true;
        self.mode.desktop = true;
        let now = Instant::now();
        for j in JOBS {
            self.run_guarded(j, now);
        }
        std::thread::sleep(gap);
        let now = Instant::now();
        for j in [Job::Cpu, Job::Memory, Job::Network, Job::DiskIo] {
            self.run_guarded(j, now);
        }
    }
}
