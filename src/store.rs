//! 快照：各指标最新值 + 最近 60 个点的环形历史（每点带采样时刻）。只在内存里。

use std::time::{Duration, Instant};

use serde::Serialize;

use crate::sampler::battery::BatterySnap;
use crate::sampler::cpu::CpuSnap;
use crate::sampler::disk::VolumeSnap;
use crate::sampler::diskio::DiskIoSnap;
use crate::sampler::memory::MemSnap;
use crate::sampler::network::NetSnap;
use crate::sampler::process::ProcRow;
use crate::sampler::temperature::{ThermalLevel, ThermalSnap};

pub const HISTORY_LEN: usize = 60;

/// 定长环形缓冲，满了覆盖最旧的。
#[derive(Debug, Clone)]
pub struct Ring<T: Copy, const N: usize> {
    buf: [Option<T>; N],
    head: usize,
    len: usize,
}

impl<T: Copy, const N: usize> Default for Ring<T, N> {
    fn default() -> Self {
        Ring {
            buf: [None; N],
            head: 0,
            len: 0,
        }
    }
}

impl<T: Copy, const N: usize> Ring<T, N> {
    pub fn push(&mut self, v: T) {
        if N == 0 {
            return;
        }
        self.buf[self.head] = Some(v);
        self.head = (self.head + 1) % N;
        self.len = (self.len + 1).min(N);
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.len
    }

    #[cfg(test)]
    pub fn last(&self) -> Option<T> {
        if self.len == 0 {
            None
        } else {
            self.buf[(self.head + N - 1) % N]
        }
    }

    /// 从旧到新。
    pub fn iter(&self) -> impl Iterator<Item = T> + '_ {
        let start = (self.head + N - self.len) % N.max(1);
        (0..self.len).filter_map(move |i| self.buf[(start + i) % N])
    }

    #[cfg(test)]
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

impl<T: Copy + Serialize, const N: usize> Serialize for Ring<T, N> {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}

/// 曲线的时间格：2 秒一格，60 格 = 最近 2 分钟（D-048）。
pub const SLOT: Duration = Duration::from_secs(2);
/// 相邻两点隔得比这更久（睡眠、锁屏、该项停采）就算断档：断档之前的点不再参与曲线和平均。
/// 正常最长间隔是 10 秒刷新 × 低电量加倍 = 20 秒。
pub const MAX_GAP: Duration = Duration::from_secs(25);

/// 一个历史点：采样时刻 + 值。
#[derive(Debug, Clone, Copy)]
pub struct Pt {
    pub at: Instant,
    pub v: f32,
}

/// 一条带时间戳的历史。采样节奏会变（面板开 2 秒、关 3/5/10 秒、低电量加倍、暂停时不采），
/// 所以“最近 N 秒”和曲线的横轴都按时刻算，不按点数算。
#[derive(Debug, Clone, Default)]
pub struct Track {
    ring: Ring<Pt, HISTORY_LEN>,
}

impl Track {
    pub fn push_at(&mut self, at: Instant, v: f32) {
        self.ring.push(Pt { at, v });
    }

    /// 预览和测试用：接在上一个点后面一格（空的时候从现在起）。
    pub fn push(&mut self, v: f32) {
        let at = match self.ring.iter().last() {
            Some(p) => p.at + SLOT,
            None => Instant::now(),
        };
        self.push_at(at, v);
    }

    /// 原始值，从旧到新（不看时刻）。
    pub fn iter(&self) -> impl Iterator<Item = f32> + '_ {
        self.ring.iter().map(|p| p.v)
    }

    /// 最后一次断档之后的连续一段，从旧到新。
    fn run(&self) -> Vec<Pt> {
        let all: Vec<Pt> = self.ring.iter().collect();
        let start = all
            .windows(2)
            .rposition(|w| w[1].at.saturating_duration_since(w[0].at) > MAX_GAP)
            .map_or(0, |i| i + 1);
        all[start..].to_vec()
    }

    /// 最新点往前 `window` 之内的值（含最新点），从旧到新；没有点时为空。
    pub fn recent(&self, window: Duration) -> Vec<f32> {
        let run = self.run();
        let Some(last) = run.last() else {
            return Vec::new();
        };
        run.iter()
            .filter(|p| last.at.saturating_duration_since(p.at) <= window)
            .map(|p| p.v)
            .collect()
    }

    /// 最新点和 `window` 之内最早的点：(最早的值, 最新的值, 两点相隔多久)。少于两个点时为 None。
    /// 断档之前的点不算（睡眠前的温度不能拿来和现在比）。
    pub fn change_over(&self, window: Duration) -> Option<(f32, f32, Duration)> {
        let run = self.run();
        let last = *run.last()?;
        let first = run
            .iter()
            .find(|p| last.at.saturating_duration_since(p.at) <= window)?;
        let span = last.at.saturating_duration_since(first.at);
        (span > Duration::ZERO).then_some((first.v, last.v, span))
    }

    /// 均匀时间轴上的曲线：以最新点为右端，每 `SLOT` 一格，最多 `HISTORY_LEN` 格，从旧到新。
    /// 每格取该时刻之前最近的一个点（采得慢时是阶梯）；早于第一个点的格不出。
    pub fn series(&self) -> Vec<f32> {
        let run = self.run();
        let (Some(first), Some(last)) = (run.first(), run.last()) else {
            return Vec::new();
        };
        let half = SLOT / 2;
        let mut out = Vec::with_capacity(HISTORY_LEN);
        let mut j = 0;
        for k in (0..HISTORY_LEN as u32).rev() {
            // 格子时刻 = last - k·SLOT；用“距最新点多久”比较，不做 Instant 减法（开机不久时会下溢）。
            let back = SLOT * k;
            if last.at.saturating_duration_since(first.at) + half < back {
                continue;
            }
            while j + 1 < run.len()
                && last.at.saturating_duration_since(run[j + 1].at) + half >= back
            {
                j += 1;
            }
            out.push(run[j].v);
        }
        out
    }
}

impl Serialize for Track {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_seq(self.iter())
    }
}

/// 温度告警线的可选值（°C）和默认值；“危急”线比它高 10。
pub const TEMP_WARN_CHOICES: [u8; 3] = [75, 85, 95];
pub const TEMP_WARN_DEFAULT: u8 = 85;

/// 不在可选值里的一律回默认。
pub fn sanitize_temp_warn(v: i64) -> u8 {
    TEMP_WARN_CHOICES
        .iter()
        .copied()
        .find(|c| i64::from(*c) == v)
        .unwrap_or(TEMP_WARN_DEFAULT)
}

/// 用户可调的阈值（D-055）。放在快照里：告警、显示模型、摘要都是快照的纯函数，跟着它走。
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Limits {
    /// CPU 温度“偏高”的线，°C。
    pub temp_warn: f64,
}

impl Limits {
    /// “危急”的线。
    pub fn temp_crit(&self) -> f64 {
        self.temp_warn + 10.0
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            temp_warn: f64::from(TEMP_WARN_DEFAULT),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct History {
    /// CPU 最高温度，°C（摘要用它说趋势）。
    pub temp: Track,
    pub cpu: Track,
    pub mem_used: Track,
    pub net_rx: Track,
    pub net_tx: Track,
}

/// 每一项为 None 表示没有值（未采集、只建立了基线，或读取失败）——界面显示“—”。
#[derive(Debug, Clone, Default, Serialize)]
pub struct Snapshot {
    pub cpu: Option<CpuSnap>,
    pub memory: Option<MemSnap>,
    pub volumes: Option<Vec<VolumeSnap>>,
    pub network: Option<NetSnap>,
    pub thermal: Option<ThermalSnap>,
    /// 来自 NSProcessInfo 的变化通知（事件驱动，不轮询）。
    pub thermal_state: Option<ThermalLevel>,
    /// GPU 使用率，百分比。
    pub gpu: Option<f64>,
    pub battery: Option<BatterySnap>,
    /// 整机功耗，瓦。
    pub power: Option<f64>,
    pub disk_io: Option<DiskIoSnap>,
    /// 进程前 5（按 CPU），只在面板打开时有。
    pub processes: Option<Vec<ProcRow>>,
    pub history: History,
    pub limits: Limits,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ring_keeps_last_n_in_order() {
        let mut r: Ring<i32, 3> = Ring::default();
        assert_eq!(r.last(), None);
        assert_eq!(r.iter().count(), 0);
        r.push(1);
        r.push(2);
        assert_eq!(r.iter().collect::<Vec<_>>(), [1, 2]);
        r.push(3);
        r.push(4);
        r.push(5);
        assert_eq!(r.iter().collect::<Vec<_>>(), [3, 4, 5]);
        assert_eq!(r.last(), Some(5));
        assert_eq!(r.len(), 3);
        r.clear();
        assert_eq!(r.len(), 0);
    }

    #[test]
    fn ring_wraps_many_times() {
        let mut r: Ring<usize, HISTORY_LEN> = Ring::default();
        for i in 0..1000 {
            r.push(i);
        }
        let v: Vec<usize> = r.iter().collect();
        assert_eq!(v.len(), HISTORY_LEN);
        assert_eq!(v[0], 1000 - HISTORY_LEN);
        assert_eq!(v[HISTORY_LEN - 1], 999);
    }

    #[test]
    fn track_series_is_uniform_in_time() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        // 面板关着 10 秒一采，然后打开 2 秒一采。
        let mut t = Track::default();
        t.push_at(at(0), 1.0);
        t.push_at(at(10), 2.0);
        t.push_at(at(12), 3.0);
        t.push_at(at(14), 4.0);
        // 0–8 秒 5 格沿用第一个点，然后 2、3、4。
        assert_eq!(t.series(), [1.0, 1.0, 1.0, 1.0, 1.0, 2.0, 3.0, 4.0]);
        assert_eq!(t.recent(Duration::from_secs(6)), [2.0, 3.0, 4.0]);
        assert_eq!(t.recent(Duration::from_secs(3)), [3.0, 4.0]);
        // 定时器抖动：早到或晚到不到半格，不丢点也不重复。
        let mut j = Track::default();
        for (ms, v) in [(0, 1.0), (1900, 2.0), (4100, 3.0), (6000, 4.0)] {
            j.push_at(t0 + Duration::from_millis(ms), v);
        }
        assert_eq!(j.series(), [1.0, 2.0, 3.0, 4.0]);
    }

    #[test]
    fn track_drops_everything_before_a_gap() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut t = Track::default();
        t.push_at(at(0), 90.0);
        t.push_at(at(2), 92.0);
        // 睡了 10 分钟。
        t.push_at(at(602), 5.0);
        assert_eq!(t.series(), [5.0]);
        assert_eq!(t.recent(Duration::from_secs(6)), [5.0]);
        t.push_at(at(604), 6.0);
        assert_eq!(t.series(), [5.0, 6.0]);
        // 20 秒（10 秒刷新 + 低电量）不算断档。
        t.push_at(at(624), 7.0);
        assert_eq!(t.series().len(), 12);
        assert!(Track::default().series().is_empty());
        assert!(Track::default().recent(SLOT).is_empty());
    }

    #[test]
    fn track_change_over_window() {
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        let mut t = Track::default();
        assert!(t.change_over(Duration::from_secs(120)).is_none());
        t.push_at(at(0), 50.0);
        assert!(
            t.change_over(Duration::from_secs(120)).is_none(),
            "一个点没有变化可言"
        );
        // 每 10 秒一个点（隔得比 MAX_GAP 久会被当成断档），每点升 1°。
        for i in 1..=15u64 {
            t.push_at(at(i * 10), 50.0 + i as f32);
        }
        // 窗口 120 秒：最新是 150 秒的 65°，最早的是 30 秒的 53°。
        assert_eq!(
            t.change_over(Duration::from_secs(120)),
            Some((53.0, 65.0, Duration::from_secs(120)))
        );
        // 断档之前的不算。
        t.push_at(at(900), 40.0);
        assert!(t.change_over(Duration::from_secs(120)).is_none());
        assert_eq!(sanitize_temp_warn(75), 75);
        assert_eq!(sanitize_temp_warn(80), 85);
        assert_eq!(Limits::default().temp_crit(), 95.0);
    }

    #[test]
    fn track_series_caps_at_history_len() {
        let mut t = Track::default();
        for i in 0..200 {
            t.push(i as f32);
        }
        let s = t.series();
        assert_eq!(s.len(), HISTORY_LEN);
        assert_eq!(s[HISTORY_LEN - 1], 199.0);
        assert_eq!(s[0], 140.0);
    }

    #[test]
    fn ring_serializes_oldest_first() {
        let mut r: Ring<i32, 2> = Ring::default();
        r.push(1);
        r.push(2);
        r.push(3);
        assert_eq!(serde_json::to_string(&r).unwrap_or_default(), "[2,3]");
    }
}
