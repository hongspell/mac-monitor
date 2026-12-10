//! 采集引擎：持有全部采集器和快照，只在采集队列上运行（--dump-once 例外，单线程直接调用）。
//! 每次定时器触发调用一次 `tick`。

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use objc2::rc::autoreleasepool;
use objc2_foundation::NSProcessInfo;
use serde::Serialize;

use crate::dash::{self, DashModel, DeskModel};
use crate::log;
use crate::modules::Mods;
use crate::sampler::battery::BatteryCollector;
use crate::sampler::cpu::{CpuCollector, CpuSample};
use crate::sampler::disk::DiskCollector;
use crate::sampler::diskio::DiskIoCollector;
use crate::sampler::gpu::GpuCollector;
use crate::sampler::memory::MemoryCollector;
use crate::sampler::network::NetworkCollector;
use crate::sampler::process::ProcessCollector;
use crate::sampler::temperature::{ThermalCollector, ThermalLevel};
use crate::scheduler::{self, JOBS, Job, Mode, Scheduler};
use crate::store::Snapshot;
use crate::view::{self, Alert};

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
    /// 菜单栏文字和告警级别（决定文字颜色）。
    pub menu: Option<(view::MenuVals, Alert)>,
    pub panel: Option<Box<DashModel>>,
    pub desktop: Option<DeskModel>,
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
    procs: ProcessCollector,
    pub snap: Snapshot,
    pub stats: [JobStats; JOBS.len()],
    pub tick_stats: TickStats,
    pub mode: Mode,
    paused: u8,
    /// 低电量模式下所有间隔加倍；selftest 时可关掉检测以测固定节奏。
    pub follow_low_power: bool,
    last_menu: Option<((view::MenuVals, Alert), Instant)>,
    lang: crate::i18n::Lang,
    /// 刚启用的需要基线的项本轮只建了基线：调用方安排一次很快的补采（见 Runtime::kick）。
    warming: bool,
    pending_menu: bool,
    last_panel: Option<DashModel>,
    last_desktop: Option<DeskModel>,
    sink: Option<Sink>,
}

/// 菜单栏死区；MACMON_MENU_DEADBAND=0 关掉（测量对照）。
fn menu_deadband() -> i64 {
    static V: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *V.get_or_init(|| {
        if std::env::var("MACMON_MENU_DEADBAND").is_ok_and(|v| v == "0") {
            0
        } else {
            view::MENU_DEADBAND
        }
    })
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
            procs: ProcessCollector::new(),
            snap: Snapshot {
                thermal_state: current_thermal_state(),
                ..Snapshot::default()
            },
            stats: JOBS.map(|j| JobStats {
                job: Some(j),
                ..Default::default()
            }),
            tick_stats: TickStats::default(),
            mode: Mode::default(),
            paused: 0,
            follow_low_power: true,
            last_menu: None,
            lang: crate::i18n::Lang::En,
            warming: false,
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
            let (was, will) = (
                scheduler::interval(j, old).is_some(),
                scheduler::interval(j, new).is_some(),
            );
            if !was && will {
                self.clear_job(j);
            }
            if was && !will && j == Job::Process {
                // 面板关了：结束还没取结果的 ps，释放缓冲和旧结果。
                self.procs.reset();
                self.snap.processes = None;
            }
        }
        if new.panel_open && !old.panel_open {
            self.last_panel = None;
        }
        // 桌面窗口重新可见：下一轮整体重发。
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
            Job::Process => {
                self.procs.reset();
                self.snap.processes = None;
            }
        }
    }

    /// 面板关闭时菜单栏和桌面窗口的刷新间隔（3、5、10 秒）。
    pub fn set_refresh(&mut self, secs: u8) {
        self.set_mode(Mode {
            refresh: scheduler::sanitize_refresh(i64::from(secs)),
            ..self.mode
        });
    }

    /// 温度告警线（°C）；变了就整体重发（告警颜色、摘要措辞都跟着变）。
    pub fn set_temp_warn(&mut self, c: u8) {
        let v = f64::from(crate::store::sanitize_temp_warn(i64::from(c)));
        if self.snap.limits.temp_warn != v {
            self.snap.limits.temp_warn = v;
            self.last_panel = None;
            self.last_desktop = None;
        }
    }

    /// 菜单栏显示哪些指标；变了就尽快重发菜单栏文字。
    /// 换语言：清掉上次发出的模型，下一轮整体重发。
    pub fn set_lang(&mut self, l: crate::i18n::Lang) {
        if self.lang != l {
            self.lang = l;
            self.last_panel = None;
            self.last_desktop = None;
        }
    }

    pub fn set_menu_items(&mut self, items: Mods) {
        if self.mode.menu != items {
            self.last_menu = None;
            self.set_mode(Mode {
                menu: items,
                ..self.mode
            });
        }
    }

    /// 桌面窗口显示哪些模块；变了就整体重发。
    pub fn set_desk_mods(&mut self, mods: Mods) {
        if self.mode.desk_mods != mods {
            self.last_desktop = None;
            self.set_mode(Mode {
                desk_mods: mods,
                ..self.mode
            });
        }
    }

    /// 取走“刚建基线”的标记。
    pub fn take_warming(&mut self) -> bool {
        std::mem::take(&mut self.warming)
    }

    pub fn set_panel_open(&mut self, open: bool) {
        self.set_mode(Mode {
            panel_open: open,
            ..self.mode
        });
    }

    /// 桌面窗口开着且至少部分可见。
    pub fn set_desktop_visible(&mut self, visible: bool) {
        self.set_mode(Mode {
            desktop: visible,
            ..self.mode
        });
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
            crate::log::trace("resume: CPU/网速/磁盘读写基线清空，第一轮只建基线");
            self.cpu.reset();
            self.net.reset();
            self.disk_io.reset();
            // 暂停前启动的那次 ps 是旧数据：结束它，进程列表等新的一轮。
            self.procs.reset();
            self.snap.processes = None;
            self.snap.cpu = None;
            self.snap.network = None;
            self.snap.disk_io = None;
            self.tick_stats.last = None;
            self.sched.make_due_now();
        }
    }

    /// 返回 Ok(true) 表示这一轮只建了基线（还没有值）。
    fn run_job(&mut self, job: Job) -> Result<bool, String> {
        let mut baseline = false;
        match job {
            Job::Cpu => {
                match self.cpu.sample() {
                    Ok(CpuSample::Value(c)) => {
                        self.snap
                            .history
                            .cpu
                            .push_at(Instant::now(), c.total as f32);
                        self.snap.cpu = Some(c);
                    }
                    Ok(CpuSample::Baseline) => {
                        crate::log::trace("cpu: 只建立基线，本轮不出差值");
                        baseline = true;
                    }
                    // 事件触发的立即采样离上一次太近：不出新值，显示的还是上一个。
                    Ok(CpuSample::TooSoon) => {}
                    Err(e) => {
                        self.snap.cpu = None;
                        return Err(e);
                    }
                }
            }
            Job::Memory => match self.mem.sample() {
                Ok(m) => {
                    self.snap
                        .history
                        .mem_used
                        .push_at(Instant::now(), m.used as f32);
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
                    let at = Instant::now();
                    self.snap.history.net_rx.push_at(at, n.rx_rate as f32);
                    self.snap.history.net_tx.push_at(at, n.tx_rate as f32);
                    self.snap.network = Some(n);
                }
                Ok(None) => baseline = true,
                Err(e) => {
                    self.snap.network = None;
                    return Err(e);
                }
            },
            Job::Thermal => {
                let r = self.thermal.sample(self.mode.panel_open);
                self.snap.thermal = r.as_ref().ok().cloned();
                if let Ok(t) = &r {
                    self.snap
                        .history
                        .temp
                        .push_at(Instant::now(), t.cpu_max as f32);
                }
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
                Ok(None) => baseline = true,
                Err(e) => {
                    self.snap.disk_io = None;
                    return Err(e);
                }
            },
            Job::Process => match self.procs.sample() {
                Ok(Some(p)) => self.snap.processes = Some(p),
                Ok(None) => baseline = true,
                Err(e) => {
                    self.snap.processes = None;
                    return Err(e);
                }
            },
        }
        Ok(baseline)
    }

    /// 运行一项并计时；panic 被拦下，按失败计。
    fn run_guarded(&mut self, job: Job, now: Instant) {
        let t0 = Instant::now();
        let r = catch_unwind(AssertUnwindSafe(|| self.run_job(job)));
        let us = t0.elapsed().as_micros() as u64;
        if matches!(job, Job::Disk | Job::Battery | Job::Process) {
            crate::log::trace(&format!("job {job:?} {us} us"));
        }
        let st = &mut self.stats[job_index(job)];
        st.calls += 1;
        st.total_us += us;
        st.max_us = st.max_us.max(us);
        let mut warm = false;
        let ok = match r {
            Ok(Ok(b)) => {
                warm = b;
                true
            }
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
        // 刚建基线（面板刚打开、模块刚显示、唤醒后）：下一次快速补采时就出值，不用等满一个间隔（D-044）。
        if !warm {
            if ok {
                self.sched.settled(job);
            }
        } else if self.sched.warm_up(job) {
            self.warming = true;
        }
    }

    fn note_tick(&mut self, now: Instant) {
        let ts = &mut self.tick_stats;
        ts.ticks += 1;
        let expected = scheduler::period(self.mode);
        if let Some((prev, prev_expected)) = ts.last
            && prev_expected == expected
        {
            let dev =
                (now.duration_since(prev).as_secs_f64() - expected.as_secs_f64()).abs() * 1000.0;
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

        let title = (
            view::menu_vals(&self.snap, self.mode.menu),
            view::alert(&self.snap),
        );
        // 和已经发出去（显示着）的值比，超出死区才算变（D-050）。
        // 面板开着时两处的数上下挨着：不用死区、不限最小间隔，菜单栏和面板在同一轮换成同一个样本。
        // （死区省的是面板关闭时的开销；面板开着本来就每 2 秒重画一次。）
        let open = self.mode.panel_open;
        let band = if open { 0 } else { menu_deadband() };
        let changed = self
            .last_menu
            .as_ref()
            .is_none_or(|((v, a), _)| *a != title.1 || view::menu_should_update(v, &title.0, band));
        if changed || self.pending_menu {
            let too_soon = self
                .last_menu
                .as_ref()
                .is_some_and(|(_, at)| !open && now.duration_since(*at) < MENU_MIN_GAP);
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
            let p = dash::dash(&self.snap, self.lang);
            if self.last_panel.as_ref() != Some(&p) {
                self.last_panel = Some(p.clone());
                up.panel = Some(Box::new(p));
            }
        }

        // 面板打开时桌面窗口照常更新。原来这时暂停（D-029：两个窗口同时重绘是内存峰值的来源），桌面上的数字会停住而没有任何提示；
        // 静态内容改画进 IOSurface 之后（D-052）同时重绘不再有那个峰值，暂停去掉（D-055）。
        if self.mode.desktop {
            let d = dash::desk(&self.snap, self.lang, self.mode.desk_mods);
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
        for j in [
            Job::Cpu,
            Job::Memory,
            Job::Network,
            Job::DiskIo,
            Job::Process,
        ] {
            self.run_guarded(j, now);
        }
    }
}
