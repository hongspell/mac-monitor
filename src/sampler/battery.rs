//! 电池：电量和充电状态来自 IOPS；循环、健康度、电压、电流来自 AppleSmartBattery 注册表。
//! 电池温度在温度采集器里（SMC TB0T，见 sensors.md）。

use serde::Serialize;

use crate::ffi::cf::dict_i64;
use crate::ffi::iokit::{IoObject, matching_services};
use crate::ffi::power::{PsInfo, internal_battery};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChargeState {
    Charging,
    /// 接了电源，没在充（充满或系统暂停充电）。
    OnAc,
    Discharging,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BatterySnap {
    pub percent: f64,
    pub state: ChargeState,
    /// 充满或耗尽还要多少分钟；系统还在估算时为 None。
    pub minutes: Option<i64>,
    pub cycles: Option<i64>,
    /// 当前最大容量 / 设计容量，百分比。
    pub health: Option<f64>,
    pub voltage: Option<f64>,
    /// 瓦；充电为正，放电为负。
    pub power: Option<f64>,
    /// 系统的低电量模式开着（NSProcessInfo；只读，开关在系统设置里）。
    pub low_power: bool,
}

/// 注册表里读到的原始值。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct RegValues {
    pub cycles: Option<i64>,
    pub raw_max: Option<i64>,
    pub design: Option<i64>,
    /// mV
    pub voltage: Option<i64>,
    /// mA，放电为负
    pub amperage: Option<i64>,
}

/// 合并两个来源（纯函数）。没有 IOPS 电池信息就整体为 None。
pub fn combine(ps: &PsInfo, reg: &RegValues) -> Option<BatterySnap> {
    let cur = ps.current? as f64;
    let max = ps.max.filter(|m| *m > 0)? as f64;
    let percent = (cur / max * 100.0).clamp(0.0, 100.0);
    let on_ac = ps.source_state.as_deref() == Some("AC Power");
    let state = if ps.charging == Some(true) {
        ChargeState::Charging
    } else if on_ac {
        ChargeState::OnAc
    } else {
        ChargeState::Discharging
    };
    let minutes = match state {
        ChargeState::Charging => ps.time_to_full,
        ChargeState::Discharging => ps.time_to_empty,
        ChargeState::OnAc => None,
    }
    // -1 表示还在估算；65535 是“未知”。
    .filter(|m| (0..65535).contains(m));
    let health = match (reg.raw_max, reg.design) {
        (Some(m), Some(d)) if m > 0 && d > 0 => Some(m as f64 / d as f64 * 100.0),
        _ => None,
    };
    let voltage = reg.voltage.filter(|v| *v > 0).map(|v| v as f64 / 1000.0);
    let power = match (voltage, reg.amperage) {
        (Some(v), Some(a)) => Some(v * a as f64 / 1000.0),
        _ => None,
    };
    Some(BatterySnap {
        percent,
        state,
        minutes,
        cycles: reg.cycles.filter(|c| *c >= 0),
        health,
        voltage,
        power,
        low_power: false,
    })
}

pub struct BatteryCollector {
    reg: Option<IoObject>,
}

impl BatteryCollector {
    pub fn new() -> BatteryCollector {
        BatteryCollector { reg: None }
    }

    fn registry(&mut self) -> RegValues {
        if self.reg.is_none() {
            self.reg = matching_services("AppleSmartBattery").into_iter().next();
        }
        let Some(r) = self.reg.as_ref() else {
            return RegValues::default();
        };
        let data = r.property_dict("BatteryData");
        let v = RegValues {
            cycles: r.property_i64("CycleCount"),
            raw_max: data
                .as_ref()
                .and_then(|d| dict_i64(d, "AppleRawMaxCapacity")),
            design: data.as_ref().and_then(|d| dict_i64(d, "DesignCapacity")),
            voltage: r.property_i64("Voltage"),
            amperage: r
                .property_i64("InstantAmperage")
                .or_else(|| r.property_i64("Amperage")),
        };
        if v == RegValues::default() {
            self.reg = None;
        }
        v
    }

    pub fn sample(&mut self) -> Result<BatterySnap, String> {
        let ps = internal_battery().ok_or("IOPS 没有内置电池")?;
        let mut b = combine(&ps, &self.registry()).ok_or("IOPS 电量字段缺失")?;
        b.low_power = objc2_foundation::NSProcessInfo::processInfo().isLowPowerModeEnabled();
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ps(cur: i64, charging: bool, ac: bool) -> PsInfo {
        PsInfo {
            current: Some(cur),
            max: Some(100),
            charging: Some(charging),
            charged: Some(false),
            source_state: Some(if ac { "AC Power" } else { "Battery Power" }.into()),
            time_to_empty: Some(602),
            time_to_full: Some(45),
        }
    }

    #[test]
    fn discharging_with_registry() {
        let reg = RegValues {
            cycles: Some(227),
            raw_max: Some(5287),
            design: Some(5760),
            voltage: Some(12095),
            amperage: Some(-370),
        };
        let b = combine(&ps(74, false, false), &reg);
        let Some(b) = b else {
            panic!("应有电池信息")
        };
        assert_eq!(b.percent, 74.0);
        assert_eq!(b.state, ChargeState::Discharging);
        assert_eq!(b.minutes, Some(602));
        assert_eq!(b.cycles, Some(227));
        assert!((b.health.unwrap_or(0.0) - 91.79).abs() < 0.01);
        assert!((b.voltage.unwrap_or(0.0) - 12.095).abs() < 1e-9);
        assert!((b.power.unwrap_or(0.0) + 4.475).abs() < 0.001, "放电为负");
    }

    #[test]
    fn charging_and_ac_states() {
        let r = RegValues::default();
        let c = combine(&ps(50, true, true), &r);
        assert_eq!(c.as_ref().map(|b| b.state), Some(ChargeState::Charging));
        assert_eq!(c.as_ref().and_then(|b| b.minutes), Some(45));
        assert_eq!(c.as_ref().and_then(|b| b.health), None);
        let a = combine(&ps(90, false, true), &r);
        assert_eq!(a.as_ref().map(|b| b.state), Some(ChargeState::OnAc));
        assert_eq!(a.as_ref().and_then(|b| b.minutes), None);
    }

    #[test]
    fn estimating_and_missing() {
        let mut p = ps(60, false, false);
        p.time_to_empty = Some(-1);
        assert_eq!(
            combine(&p, &RegValues::default()).and_then(|b| b.minutes),
            None
        );
        p.current = None;
        assert_eq!(combine(&p, &RegValues::default()), None);
        let mut q = ps(60, false, false);
        q.max = Some(0);
        assert_eq!(combine(&q, &RegValues::default()), None);
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_battery() {
        let b = BatteryCollector::new().sample();
        assert!(
            b.as_ref()
                .is_ok_and(|b| (0.0..=100.0).contains(&b.percent) && b.cycles.is_some()),
            "{b:?}"
        );
    }
}
