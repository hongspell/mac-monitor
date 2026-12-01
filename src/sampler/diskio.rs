//! 磁盘读写速率：各 IOBlockStorageDriver 的 Statistics 累计字节数之和的差值。只在面板打开时采。

use std::time::Instant;

use serde::Serialize;

use crate::ffi::cf::dict_i64;
use crate::ffi::iokit::{IoObject, matching_services};

/// 每隔多少次采样重新查找驱动（发现新插入的磁盘）。
const RESCAN_EVERY: u32 = 30;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DiskIoSnap {
    /// 字节/秒
    pub read_rate: f64,
    pub write_rate: f64,
}

/// 两次累计值之间的速率。计数倒退（磁盘被拔掉）或间隔太短时返回 None。
pub fn io_rate(prev: (u64, u64), cur: (u64, u64), dt: f64) -> Option<DiskIoSnap> {
    if dt < 0.05 {
        return None;
    }
    let r = cur.0.checked_sub(prev.0)?;
    let w = cur.1.checked_sub(prev.1)?;
    Some(DiskIoSnap {
        read_rate: r as f64 / dt,
        write_rate: w as f64 / dt,
    })
}

pub struct DiskIoCollector {
    drivers: Vec<IoObject>,
    samples: u32,
    prev: Option<(Instant, usize, (u64, u64))>,
}

impl DiskIoCollector {
    pub fn new() -> DiskIoCollector {
        DiskIoCollector {
            drivers: Vec::new(),
            samples: 0,
            prev: None,
        }
    }

    pub fn reset(&mut self) {
        self.prev = None;
    }

    fn totals(&self) -> Option<(u64, u64)> {
        let mut sum = (0u64, 0u64);
        for d in &self.drivers {
            let s = d.property_dict("Statistics")?;
            let r = dict_i64(&s, "Bytes (Read)")?;
            let w = dict_i64(&s, "Bytes (Write)")?;
            sum.0 = sum.0.saturating_add(r.max(0) as u64);
            sum.1 = sum.1.saturating_add(w.max(0) as u64);
        }
        Some(sum)
    }

    /// Ok(None) 表示这次只建立了基线。
    pub fn sample(&mut self) -> Result<Option<DiskIoSnap>, String> {
        if self.drivers.is_empty() || self.samples.is_multiple_of(RESCAN_EVERY) {
            self.drivers = matching_services("IOBlockStorageDriver");
        }
        self.samples = self.samples.wrapping_add(1);
        if self.drivers.is_empty() {
            return Err("没有 IOBlockStorageDriver".into());
        }
        let now = Instant::now();
        let Some(cur) = self.totals() else {
            self.drivers.clear();
            self.prev = None;
            return Err("读不到 Statistics".into());
        };
        let n = self.drivers.len();
        let prev = self.prev.replace((now, n, cur));
        match prev {
            // 驱动数量变了（插拔磁盘），总和不可比，重建基线。
            Some((t0, pn, p)) if pn == n => {
                Ok(io_rate(p, cur, now.duration_since(t0).as_secs_f64()))
            }
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_and_resets() {
        assert_eq!(
            io_rate((100, 50), (2100, 50), 2.0),
            Some(DiskIoSnap {
                read_rate: 1000.0,
                write_rate: 0.0
            })
        );
        assert_eq!(io_rate((100, 50), (50, 60), 1.0), None, "计数倒退");
        assert_eq!(io_rate((0, 0), (10, 10), 0.01), None, "间隔太短");
        assert!(
            io_rate((0, 0), (1 << 40, 0), 1.0).is_some_and(|s| s.read_rate == (1u64 << 40) as f64)
        );
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_disk_io() {
        let mut c = DiskIoCollector::new();
        assert!(matches!(c.sample(), Ok(None)));
        std::thread::sleep(std::time::Duration::from_millis(300));
        let s = c.sample();
        assert!(
            s.as_ref()
                .is_ok_and(|s| s.as_ref().is_some_and(|s| s.read_rate >= 0.0)),
            "{s:?}"
        );
    }
}
