//! 运行期温度和整机功耗：SMC 主来源，IOHID `PMU tdie*` 备用（见 sensors.md、decisions.md D-003）。
//! 选定键的读数只接受 10–120 °C；无效时沿用上一个有效值，连续无效超过 `HOLD_MAX` 次才显示“—”。

use std::time::{Duration, Instant};

use serde::Serialize;

use super::thermal::is_valid_temp;
use crate::ffi::hid::HidTemps;
use crate::ffi::smc::{Smc, fourcc};

/// CPU：性能核 4 个 + 能效核 4 个（每组三个键里的第二个，见 sensors.md）。
pub const CPU_KEYS: [&str; 8] = [
    "Tp01", "Tp05", "Tp09", "Tp0D", "Te05", "Te0S", "Te09", "Te0H",
];
/// GPU：空闲（断电）时全部是 -4.5 / 0.1 占位值，显示“—”，不算失败（D-006）。
/// 8 个 Tg 键两两成对，每对第二个高约 4.5 °C；只读这 4 个，最大值与读全部 8 个相差 ≤ 0.1 °C（D-018）。
pub const GPU_KEYS: [&str; 4] = ["Tg0H", "Tg0L", "Tg0e", "Tg0k"];
pub const SSD_KEY: &str = "TH0x";
pub const BATTERY_KEY: &str = "TB0T";
pub const POWER_KEY: &str = "PSTR";

/// 无效读数最多沿用几次上一个有效值。
pub const HOLD_MAX: u32 = 2;
/// SMC 打不开时多久再试一次。
const SMC_RETRY: Duration = Duration::from_secs(60);
/// 备用来源最多读几个 IOHID 服务（每个约 1 ms）。
const HID_MAX: usize = 8;
/// SMC 每读一个键约 190 µs（固件往返，KeyInfo 缓存只省约 4 µs）。SSD 和电池温度变化慢，
/// 面板打开时每 4 次温度采样（16 秒）才读一次。
const SLOW_EVERY: u32 = 4;

/// 沿用上一个有效值，连续无效超过 HOLD_MAX 次后变为 None。
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Hold {
    last: Option<f64>,
    misses: u32,
}

impl Hold {
    pub fn update(&mut self, v: Option<f64>) -> Option<f64> {
        match v {
            Some(x) => {
                self.last = Some(x);
                self.misses = 0;
                Some(x)
            }
            None => {
                self.misses = self.misses.saturating_add(1);
                if self.misses > HOLD_MAX {
                    self.last = None;
                }
                self.last
            }
        }
    }

    pub fn reset(&mut self) {
        *self = Hold::default();
    }
}

/// 有效读数的最大值和平均值；没有有效读数返回 None。
pub fn max_avg(vals: impl IntoIterator<Item = Option<f64>>) -> Option<(f64, f64)> {
    let v: Vec<f64> = vals
        .into_iter()
        .flatten()
        .filter(|x| is_valid_temp(*x))
        .collect();
    if v.is_empty() {
        return None;
    }
    let max = v.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    Some((max, v.iter().sum::<f64>() / v.len() as f64))
}

/// 整机功耗的合理范围（瓦）。
pub fn valid_power(w: f64) -> bool {
    w.is_finite() && w > 0.0 && w < 200.0
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TempSource {
    /// SMC 按核温度。
    Smc,
    /// IOHID PMU die 温度，比核心温度低约 20 °C，只能标为“SoC”。
    HidSoc,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ThermalSnap {
    pub source: TempSource,
    pub cpu_max: f64,
    pub cpu_avg: f64,
    /// 下面三项只在面板打开时读。
    pub gpu: Option<f64>,
    pub ssd: Option<f64>,
    pub battery: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThermalLevel {
    Nominal,
    Fair,
    Serious,
    Critical,
}

impl ThermalLevel {
    /// NSProcessInfoThermalState 的原始值。
    pub fn from_raw(v: isize) -> Option<ThermalLevel> {
        match v {
            0 => Some(ThermalLevel::Nominal),
            1 => Some(ThermalLevel::Fair),
            2 => Some(ThermalLevel::Serious),
            3 => Some(ThermalLevel::Critical),
            _ => None,
        }
    }
}

fn encode(keys: &[&str]) -> Vec<u32> {
    keys.iter().filter_map(|k| fourcc(k)).collect()
}

pub struct ThermalCollector {
    smc: Option<Smc>,
    smc_next_try: Option<Instant>,
    hid: Option<HidTemps>,
    hid_failed: bool,
    cpu_keys: Vec<u32>,
    gpu_keys: Vec<u32>,
    ssd_key: Option<u32>,
    battery_key: Option<u32>,
    power_key: Option<u32>,
    cpu_max: Hold,
    cpu_avg: Hold,
    gpu: Hold,
    ssd: Hold,
    battery: Hold,
    last_source: Option<TempSource>,
    full_samples: u32,
    slow: (Option<f64>, Option<f64>),
}

impl ThermalCollector {
    pub fn new() -> ThermalCollector {
        ThermalCollector {
            smc: None,
            smc_next_try: None,
            hid: None,
            hid_failed: false,
            cpu_keys: encode(&CPU_KEYS),
            gpu_keys: encode(&GPU_KEYS),
            ssd_key: fourcc(SSD_KEY),
            battery_key: fourcc(BATTERY_KEY),
            power_key: fourcc(POWER_KEY),
            cpu_max: Hold::default(),
            cpu_avg: Hold::default(),
            gpu: Hold::default(),
            ssd: Hold::default(),
            battery: Hold::default(),
            last_source: None,
            full_samples: 0,
            slow: (None, None),
        }
    }

    /// 需要时打开 SMC；失败后 60 秒内不再重试（打开要遍历服务，比读键贵得多）。
    fn smc(&mut self) -> Option<&Smc> {
        if self.smc.is_none() {
            let now = Instant::now();
            if self.smc_next_try.is_some_and(|t| now < t) {
                return None;
            }
            match Smc::open() {
                Ok(s) => self.smc = Some(s),
                Err(e) => {
                    crate::log::error("smc-open", &e);
                    self.smc_next_try = Some(now + SMC_RETRY);
                }
            }
        }
        self.smc.as_ref()
    }

    fn read_keys(&mut self, keys: &[u32]) -> Vec<Option<f64>> {
        match self.smc() {
            Some(s) => keys.iter().map(|k| s.read_value(*k)).collect(),
            None => Vec::new(),
        }
    }

    fn read_key(&mut self, key: Option<u32>) -> Option<f64> {
        let k = key?;
        self.smc()?.read_value(k).filter(|v| is_valid_temp(*v))
    }

    fn hid_cpu(&mut self) -> Option<(f64, f64)> {
        if self.hid.is_none() && !self.hid_failed {
            match HidTemps::open(|n| n.contains("tdie"), HID_MAX) {
                Ok(h) => self.hid = Some(h),
                Err(e) => {
                    // 只试一次：IOHID 的服务列表在运行期不会凭空出现。
                    crate::log::error("hid-open", &e);
                    self.hid_failed = true;
                }
            }
        }
        let h = self.hid.as_ref()?;
        max_avg(h.read().into_iter().map(|(_, v)| v))
    }

    /// `full`：面板打开，另读 GPU、SSD、电池温度。
    pub fn sample(&mut self, full: bool) -> Result<ThermalSnap, String> {
        let keys = self.cpu_keys.clone();
        let mut cpu = max_avg(self.read_keys(&keys));
        let mut source = TempSource::Smc;
        if cpu.is_none() {
            cpu = self.hid_cpu();
            source = TempSource::HidSoc;
        }
        if self.last_source.is_some_and(|s| s != source) && cpu.is_some() {
            // 来源切换时旧值不可比，丢掉。
            self.cpu_max.reset();
            self.cpu_avg.reset();
        }
        if cpu.is_some() {
            self.last_source = Some(source);
        }
        let cpu_max = self.cpu_max.update(cpu.map(|c| c.0));
        let cpu_avg = self.cpu_avg.update(cpu.map(|c| c.1));
        let (Some(cpu_max), Some(cpu_avg), Some(source)) = (cpu_max, cpu_avg, self.last_source)
        else {
            return Err("CPU 温度：SMC 和 IOHID 都没有有效读数".into());
        };

        let (gpu, ssd, battery) = if full {
            let gk = self.gpu_keys.clone();
            let g = max_avg(self.read_keys(&gk)).map(|g| g.0);
            if self.full_samples.is_multiple_of(SLOW_EVERY) {
                let s = self.read_key(self.ssd_key);
                let b = self.read_key(self.battery_key);
                self.slow = (self.ssd.update(s), self.battery.update(b));
            }
            self.full_samples = self.full_samples.wrapping_add(1);
            (self.gpu.update(g), self.slow.0, self.slow.1)
        } else {
            self.gpu.reset();
            self.ssd.reset();
            self.battery.reset();
            self.full_samples = 0;
            self.slow = (None, None);
            (None, None, None)
        };
        Ok(ThermalSnap {
            source,
            cpu_max,
            cpu_avg,
            gpu,
            ssd,
            battery,
        })
    }

    /// 整机功耗 PSTR（瓦）。
    pub fn system_power(&mut self) -> Result<f64, String> {
        let k = self.power_key.ok_or("PSTR 键编码失败")?;
        let s = self.smc().ok_or("SMC 不可用")?;
        let w = s.read_value(k).ok_or("读不到 PSTR")?;
        if valid_power(w) {
            Ok(w)
        } else {
            Err(format!("PSTR 读数 {w} 超出范围"))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hold_keeps_last_valid_then_gives_up() {
        let mut h = Hold::default();
        assert_eq!(h.update(None), None);
        assert_eq!(h.update(Some(50.0)), Some(50.0));
        for _ in 0..HOLD_MAX {
            assert_eq!(h.update(None), Some(50.0));
        }
        assert_eq!(h.update(None), None, "连续无效超过上限后显示“—”");
        assert_eq!(h.update(None), None);
        assert_eq!(h.update(Some(51.0)), Some(51.0));
        h.reset();
        assert_eq!(h.update(None), None);
    }

    #[test]
    fn max_avg_ignores_placeholders() {
        // 停放核心的占位值（0、5、-4.5）不参与。
        let v = [
            Some(47.8),
            Some(0.0),
            Some(51.3),
            None,
            Some(5.0),
            Some(-4.5),
            Some(130.0),
        ];
        let (max, avg) = max_avg(v).unwrap_or((0.0, 0.0));
        assert_eq!(max, 51.3);
        assert!((avg - 49.55).abs() < 1e-9);
        assert_eq!(max_avg([Some(-4.5), Some(0.1)]), None);
        assert_eq!(max_avg(std::iter::empty()), None);
    }

    #[test]
    fn power_range() {
        assert!(valid_power(0.86));
        assert!(valid_power(18.7));
        assert!(!valid_power(0.0));
        assert!(!valid_power(-1.0));
        assert!(!valid_power(f64::NAN));
        assert!(!valid_power(500.0));
    }

    #[test]
    fn thermal_level_raw() {
        assert_eq!(ThermalLevel::from_raw(0), Some(ThermalLevel::Nominal));
        assert_eq!(ThermalLevel::from_raw(3), Some(ThermalLevel::Critical));
        assert_eq!(ThermalLevel::from_raw(7), None);
    }

    #[test]
    fn keys_encode() {
        assert_eq!(encode(&CPU_KEYS).len(), 8);
        assert_eq!(encode(&GPU_KEYS).len(), 4);
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_cpu_temperature_in_range() {
        let mut t = ThermalCollector::new();
        let s = t.sample(true);
        assert!(s.is_ok(), "{s:?}");
        if let Ok(s) = s {
            assert_eq!(s.source, TempSource::Smc);
            assert!(is_valid_temp(s.cpu_max) && s.cpu_avg <= s.cpu_max);
            assert!(s.ssd.is_some_and(is_valid_temp));
            assert!(s.battery.is_some_and(is_valid_temp));
        }
        let p = t.system_power();
        assert!(p.as_ref().is_ok_and(|w| valid_power(*w)), "{p:?}");
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_hid_fallback_reads_soc() {
        let mut t = ThermalCollector::new();
        let v = t.hid_cpu();
        assert!(v.is_some_and(|(m, a)| is_valid_temp(m) && a <= m), "{v:?}");
    }
}
