//! 快照：各指标最新值 + 最近 60 个点的环形历史。只在内存里。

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

#[derive(Debug, Clone, Default, Serialize)]
pub struct History {
    pub cpu: Ring<f32, HISTORY_LEN>,
    pub mem_used: Ring<f32, HISTORY_LEN>,
    pub net_rx: Ring<f32, HISTORY_LEN>,
    pub net_tx: Ring<f32, HISTORY_LEN>,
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
    fn ring_serializes_oldest_first() {
        let mut r: Ring<i32, 2> = Ring::default();
        r.push(1);
        r.push(2);
        r.push(3);
        assert_eq!(serde_json::to_string(&r).unwrap_or_default(), "[2,3]");
    }
}
