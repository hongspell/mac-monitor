//! 运行期：一个 utility 串行队列 + 其上的单个定时器驱动 Engine。
//! 主线程只通过 `Runtime` 的方法投递事件，不直接碰采集器。

use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use dispatch2::{DispatchQueue, DispatchRetained};

use crate::engine::Engine;
use crate::ffi::dispatch::{Timer, utility_queue};
use crate::scheduler;

/// 刚建基线后的补采间隔：网速、CPU、进程列表在面板打开约 1 秒内出值，而不是 2–5 秒的“—”（D-044）。
const WARM_UP: Duration = Duration::from_millis(800);

struct Shared {
    engine: Mutex<Engine>,
    queue: DispatchRetained<DispatchQueue>,
    timer: OnceLock<Timer>,
    period: Mutex<Duration>,
}

impl Shared {
    fn engine(&self) -> Option<MutexGuard<'_, Engine>> {
        // 采集器 panic 已在 Engine 内部被拦下；锁中毒时仍继续使用里面的数据。
        Some(self.engine.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn arm(&self, period: Duration) {
        self.arm_from(period, period);
    }

    /// 第一次在 `first` 之后触发，之后按 `period`。
    fn arm_from(&self, first: Duration, period: Duration) {
        if let Some(t) = self.timer.get() {
            t.schedule(first, period, scheduler::leeway(period));
        }
        if let Ok(mut p) = self.period.lock() {
            *p = period;
        }
    }

    /// 定时器回调：采一轮；周期变了（低电量模式切换）就重设定时器。
    fn on_timer(&self) {
        let Some(mut e) = self.engine() else { return };
        let want = e.tick();
        let warming = e.take_warming();
        drop(e);
        let cur = self.period.lock().map(|p| *p).unwrap_or(want);
        if warming {
            self.arm_from(WARM_UP, want);
        } else if cur != want {
            self.arm(want);
        }
    }

    /// 外部事件之后：立即采一轮，定时器从现在起重新计时；有项只建了基线时先在 0.8 秒后补采一次。
    fn kick(&self) {
        let Some(mut e) = self.engine() else { return };
        let want = e.tick();
        let warming = e.take_warming();
        drop(e);
        if warming {
            self.arm_from(WARM_UP, want);
        } else {
            self.arm(want);
        }
    }
}

#[derive(Clone)]
pub struct Runtime {
    shared: Arc<Shared>,
}

impl Runtime {
    pub fn start(engine: Engine) -> Runtime {
        let queue = utility_queue("mac-monitor.sampler");
        let period = engine.period();
        let shared = Arc::new(Shared {
            engine: Mutex::new(engine),
            queue,
            timer: OnceLock::new(),
            period: Mutex::new(period),
        });
        let weak = Arc::downgrade(&shared);
        let timer = Timer::new(&shared.queue, move || {
            if let Some(s) = weak.upgrade() {
                s.on_timer();
            }
        });
        timer.schedule(Duration::ZERO, period, scheduler::leeway(period));
        let _ = shared.timer.set(timer);
        if let Some(t) = shared.timer.get() {
            t.start();
        }
        Runtime { shared }
    }

    fn post(&self, f: impl FnOnce(&Shared) + Send + 'static) {
        let s = Arc::clone(&self.shared);
        self.shared.queue.exec_async(move || f(&s));
    }

    pub fn set_panel_open(&self, open: bool) {
        self.post(move |s| {
            if let Some(mut e) = s.engine() {
                e.set_panel_open(open);
            }
            s.kick();
        });
    }

    pub fn set_desktop_visible(&self, visible: bool) {
        self.post(move |s| {
            let changed = match s.engine() {
                Some(mut e) => {
                    let was = e.mode.desktop;
                    e.set_desktop_visible(visible);
                    was != visible
                }
                None => return,
            };
            if changed {
                s.kick();
            }
        });
    }

    pub fn set_refresh(&self, secs: u8) {
        self.post(move |s| {
            if let Some(mut e) = s.engine() {
                e.set_refresh(secs);
            }
            s.kick();
        });
    }

    pub fn set_temp_warn(&self, c: u8) {
        self.post(move |s| {
            if let Some(mut e) = s.engine() {
                e.set_temp_warn(c);
            }
            s.kick();
        });
    }

    pub fn set_desk_mods(&self, mods: crate::modules::Mods) {
        self.post(move |s| {
            if let Some(mut e) = s.engine() {
                e.set_desk_mods(mods);
            }
            s.kick();
        });
    }

    pub fn set_menu_items(&self, items: crate::modules::Mods) {
        self.post(move |s| {
            if let Some(mut e) = s.engine() {
                e.set_menu_items(items);
            }
            s.kick();
        });
    }

    pub fn set_lang(&self, l: crate::i18n::Lang) {
        self.post(move |s| {
            if let Some(mut e) = s.engine() {
                e.set_lang(l);
            }
            s.kick();
        });
    }

    pub fn set_thermal_state(&self, t: Option<crate::sampler::temperature::ThermalLevel>) {
        self.post(move |s| {
            if let Some(mut e) = s.engine() {
                e.set_thermal_state(t);
            }
        });
    }

    pub fn set_paused(&self, reason: u8, on: bool) {
        self.post(move |s| {
            let (was, now) = match s.engine() {
                Some(mut e) => {
                    let was = e.is_paused();
                    e.set_paused(reason, on);
                    (was, e.is_paused())
                }
                None => return,
            };
            if !was && now {
                // 暂停期间定时器基本不再唤醒进程。
                s.arm(Duration::from_secs(3600));
            } else if was && !now {
                // 第一轮只建立基线，下一轮才有差值。
                s.kick();
            }
        });
    }

    /// 在采集队列上同步读取引擎状态（selftest 结束时用）。
    pub fn inspect<R: Send + 'static>(
        &self,
        f: impl FnOnce(&Engine) -> R + Send + 'static,
    ) -> Option<R> {
        let out = Arc::new(Mutex::new(None));
        let o = Arc::clone(&out);
        let s = Arc::clone(&self.shared);
        self.shared.queue.exec_sync(move || {
            if let Some(e) = s.engine() {
                let r = f(&e);
                if let Ok(mut g) = o.lock() {
                    *g = Some(r);
                }
            }
        });
        out.lock().ok().and_then(|mut g| g.take())
    }
}
