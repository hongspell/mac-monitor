//! GPU 使用率：IOAccelerator 的 PerformanceStatistics["Device Utilization %"]。只在面板打开时采。

use crate::ffi::cf::dict_f64;
use crate::ffi::iokit::{IoObject, matching_services};

pub struct GpuCollector {
    svc: Option<IoObject>,
}

/// 0–100 之外的读数视为无效。
pub fn valid_util(v: f64) -> Option<f64> {
    (v.is_finite() && (0.0..=100.0).contains(&v)).then_some(v)
}

impl GpuCollector {
    pub fn new() -> GpuCollector {
        GpuCollector { svc: None }
    }

    pub fn sample(&mut self) -> Result<f64, String> {
        if self.svc.is_none() {
            self.svc = matching_services("IOAccelerator").into_iter().next();
        }
        let svc = self.svc.as_ref().ok_or("没有 IOAccelerator 服务")?;
        let v = svc
            .property_dict("PerformanceStatistics")
            .and_then(|d| dict_f64(&d, "Device Utilization %"))
            .and_then(valid_util);
        if v.is_none() {
            // 服务可能被重建（例如 GPU 驱动重启），下次重新查找。
            self.svc = None;
        }
        v.ok_or_else(|| "读不到 Device Utilization %".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn util_range() {
        assert_eq!(valid_util(0.0), Some(0.0));
        assert_eq!(valid_util(100.0), Some(100.0));
        assert_eq!(valid_util(101.0), None);
        assert_eq!(valid_util(-1.0), None);
        assert_eq!(valid_util(f64::NAN), None);
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_gpu_util() {
        let v = GpuCollector::new().sample();
        assert!(v.as_ref().is_ok_and(|u| (0.0..=100.0).contains(u)), "{v:?}");
    }
}
