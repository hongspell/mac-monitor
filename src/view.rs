//! 界面共用的纯函数：告警级别、名称、菜单栏文字、进程行。
//! 面板和桌面窗口的显示模型在 dash.rs（新版界面，docs/design/spec.md）。

use crate::format;
use crate::modules::{Mods, Module};
use crate::sampler::battery::ChargeState;
use crate::sampler::memory::Pressure;
use crate::sampler::process::ProcRow;
use crate::sampler::temperature::ThermalLevel;
use crate::store::Snapshot;

/// 菜单栏文字的告警级别（阈值变色，不发通知，D-031）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Alert {
    #[default]
    Normal,
    Warn,
    Critical,
}

pub const TEMP_WARN_C: f64 = 85.0;
pub const TEMP_CRIT_C: f64 = 95.0;

/// CPU 温度、内存压力、热状态三者取最严重的。
pub fn alert(s: &Snapshot) -> Alert {
    let t = match s.thermal.as_ref().map(|t| t.cpu_max) {
        Some(c) if c >= TEMP_CRIT_C => Alert::Critical,
        Some(c) if c >= TEMP_WARN_C => Alert::Warn,
        _ => Alert::Normal,
    };
    let m = match s.memory.as_ref().and_then(|m| m.pressure) {
        Some(Pressure::Critical) => Alert::Critical,
        Some(Pressure::Warning) => Alert::Warn,
        _ => Alert::Normal,
    };
    let th = match s.thermal_state {
        Some(ThermalLevel::Critical) => Alert::Critical,
        Some(ThermalLevel::Serious) => Alert::Warn,
        _ => Alert::Normal,
    };
    t.max(m).max(th)
}

/// 网速：紧凑数字和单位字母。
pub type Rate = (String, &'static str);

/// 菜单栏要显示的值（取整/量化后比较，变了才推送）；具体排版由菜单栏样式决定（ui::theme::menubar）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuVals {
    pub mods: Mods,
    pub cpu: Option<i64>,
    pub mem: Option<i64>,
    pub temp: Option<i64>,
    pub gpu: Option<i64>,
    /// 下载、上传：紧凑数字和单位（“1.2”“M”）。
    pub net: Option<(Rate, Rate)>,
    pub bat: Option<i64>,
    pub charging: bool,
    /// 整机功耗，0.1 W。
    pub power: Option<i64>,
    /// 启动卷可用空间，GB。
    pub disk: Option<i64>,
    /// 每个模块的告警级别（按 Module 的顺序）：只给数值上色。
    pub lv: [Alert; 8],
}

impl MenuVals {
    pub fn level(&self, m: Module) -> Alert {
        self.lv[m as usize]
    }
}

/// 菜单栏死区（D-050）：CPU、GPU、温度变化不到这么多（百分点 / °C）时不换菜单栏图。
/// 每换一次图，系统都要把菜单栏项重新同步给 MenuBarAgent，这是面板关闭时最大的单项开销（D-049）；
/// 而这三个数平时一直在 ±1 之间抖。和已显示的值比，所以慢慢漂走也会在差到 2 时更新，显示值最多偏 1。
pub const MENU_DEADBAND: i64 = 2;
/// 整机功耗的死区，0.1 W。
pub const MENU_DEADBAND_POWER: i64 = 3;

/// 菜单栏该不该换图：`shown` 是现在显示着的值。
/// 模块变了、有值/没值切换、告警颜色、充电状态、内存、电量、网速、磁盘变了都立刻换；
/// CPU、GPU、温度、功耗要超出死区才换。`band` 为 0 时任何变化都换（MACMON_MENU_DEADBAND=0，测量对照）。
pub fn menu_should_update(shown: &MenuVals, new: &MenuVals, band: i64) -> bool {
    let moved = |a: Option<i64>, b: Option<i64>, band: i64| match (a, b) {
        (Some(x), Some(y)) => (x - y).abs() >= band.max(1),
        (None, None) => false,
        _ => true,
    };
    let scale = |b: i64| if band == 0 { 0 } else { b };
    shown.mods != new.mods
        || shown.lv != new.lv
        || shown.charging != new.charging
        || shown.mem != new.mem
        || shown.bat != new.bat
        || shown.net != new.net
        || shown.disk != new.disk
        || moved(shown.cpu, new.cpu, scale(MENU_DEADBAND))
        || moved(shown.gpu, new.gpu, scale(MENU_DEADBAND))
        || moved(shown.temp, new.temp, scale(MENU_DEADBAND))
        || moved(shown.power, new.power, scale(MENU_DEADBAND_POWER))
}

/// 网速的菜单栏写法：数字最多 3 位、单位一个字母（B/K/M/G）。
pub fn rate_short(v: Option<f64>) -> Option<(String, &'static str)> {
    let (n, u) = format::rate_compact(v);
    if n == format::DASH {
        return None;
    }
    Some((n, u.trim_end_matches("/s")))
}

pub fn menu_vals(s: &Snapshot, mods: Mods) -> MenuVals {
    let r = |v: Option<f64>| {
        v.filter(|x| x.is_finite())
            .map(|x| x.clamp(0.0, 999.0).round() as i64)
    };
    let temp_alert = {
        let t = match s.thermal.as_ref().map(|t| t.cpu_max) {
            Some(c) if c >= TEMP_CRIT_C => Alert::Critical,
            Some(c) if c >= TEMP_WARN_C => Alert::Warn,
            _ => Alert::Normal,
        };
        let th = match s.thermal_state {
            Some(ThermalLevel::Critical) => Alert::Critical,
            Some(ThermalLevel::Serious) => Alert::Warn,
            _ => Alert::Normal,
        };
        t.max(th)
    };
    let mem_alert = match s.memory.as_ref().and_then(|m| m.pressure) {
        Some(Pressure::Critical) => Alert::Critical,
        Some(Pressure::Warning) => Alert::Warn,
        _ => Alert::Normal,
    };
    let bat = s.battery.as_ref();
    let discharging = bat.is_some_and(|b| b.state == ChargeState::Discharging);
    let bat_alert = match bat.map(|b| b.percent) {
        Some(p) if discharging && p < 10.0 => Alert::Critical,
        Some(p) if discharging && p < 20.0 => Alert::Warn,
        _ => Alert::Normal,
    };
    let mut lv = [Alert::Normal; 8];
    lv[Module::Cpu as usize] = temp_alert;
    lv[Module::Temp as usize] = temp_alert;
    lv[Module::Mem as usize] = mem_alert;
    lv[Module::Bat as usize] = bat_alert;
    let has = |m: Module| mods.has(m);
    for m in Module::ALL {
        if !has(m) {
            lv[m as usize] = Alert::Normal;
        }
    }
    MenuVals {
        mods,
        cpu: r(s
            .cpu
            .as_ref()
            .filter(|_| has(Module::Cpu))
            .map(|c| c.total.min(100.0))),
        mem: s
            .memory
            .as_ref()
            .filter(|m| m.total > 0 && has(Module::Mem))
            .map(|m| ((m.used as f64 / m.total as f64) * 100.0).round() as i64),
        temp: r(s
            .thermal
            .as_ref()
            .filter(|_| has(Module::Temp))
            .map(|t| t.cpu_max)),
        gpu: r(s.gpu.filter(|_| has(Module::Gpu)).map(|g| g.min(100.0))),
        net: s
            .network
            .as_ref()
            .filter(|_| has(Module::Net))
            .and_then(|n| Some((rate_short(Some(n.rx_rate))?, rate_short(Some(n.tx_rate))?))),
        bat: r(bat.filter(|_| has(Module::Bat)).map(|b| b.percent)),
        charging: bat.is_some_and(|b| b.state != ChargeState::Discharging),
        power: s
            .power
            .filter(|p| p.is_finite() && has(Module::Power))
            .map(|p| (p.clamp(0.0, 999.0) * 10.0).round() as i64),
        disk: s
            .volumes
            .as_ref()
            .and_then(|v| v.first())
            .filter(|_| has(Module::Disk))
            .map(|v| (v.available as f64 / 1e9).round() as i64),
        lv,
    }
}

pub fn proc_rows(p: &[ProcRow]) -> Vec<(String, String, String)> {
    p.iter()
        .map(|r| {
            (
                r.name.clone(),
                format!("{:.1}%", r.cpu),
                format::mem_bytes(r.rss),
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::temperature::TempSource;

    fn thermal(src: TempSource) -> crate::sampler::temperature::ThermalSnap {
        crate::sampler::temperature::ThermalSnap {
            source: src,
            cpu_max: 61.6,
            cpu_avg: 55.2,
            gpu: None,
            ssd: Some(38.4),
            battery: Some(30.0),
        }
    }

    #[test]
    fn alert_levels() {
        let mut s = Snapshot::default();
        assert_eq!(alert(&s), Alert::Normal);
        s.thermal = Some(thermal(TempSource::Smc));
        assert_eq!(alert(&s), Alert::Normal);
        if let Some(t) = s.thermal.as_mut() {
            t.cpu_max = 86.0;
        }
        assert_eq!(alert(&s), Alert::Warn);
        s.thermal_state = Some(ThermalLevel::Critical);
        assert_eq!(alert(&s), Alert::Critical, "取最严重的");
        s.thermal_state = Some(ThermalLevel::Fair);
        if let Some(t) = s.thermal.as_mut() {
            t.cpu_max = 95.0;
        }
        assert_eq!(alert(&s), Alert::Critical);
    }

    #[test]
    fn menu_deadband() {
        let base = MenuVals {
            cpu: Some(10),
            temp: Some(48),
            gpu: Some(6),
            power: Some(62),
            mem: Some(62),
            bat: Some(74),
            ..Default::default()
        };
        let with = |f: &dyn Fn(&mut MenuVals)| {
            let mut v = base.clone();
            f(&mut v);
            v
        };
        let upd = |v: &MenuVals| menu_should_update(&base, v, MENU_DEADBAND);
        assert!(!upd(&base));
        // ±1 的抖动不换图，差到 2 才换。
        assert!(!upd(&with(&|v| v.cpu = Some(11))));
        assert!(!upd(&with(&|v| v.temp = Some(47))));
        assert!(upd(&with(&|v| v.cpu = Some(12))));
        assert!(upd(&with(&|v| v.temp = Some(46))));
        assert!(upd(&with(&|v| v.gpu = Some(8))));
        assert!(!upd(&with(&|v| v.power = Some(64))));
        assert!(upd(&with(&|v| v.power = Some(65))));
        // 这些任何变化都立刻换：内存、电量、有值/没值、告警颜色、充电状态、模块。
        assert!(upd(&with(&|v| v.mem = Some(63))));
        assert!(upd(&with(&|v| v.bat = Some(73))));
        assert!(upd(&with(&|v| v.cpu = None)));
        assert!(upd(&with(&|v| v.lv[Module::Temp as usize] = Alert::Warn)));
        assert!(upd(&with(&|v| v.charging = true)));
        assert!(upd(&with(&|v| v.mods = Mods(1))));
        // 死区关掉：差 1 也换。
        assert!(menu_should_update(&base, &with(&|v| v.cpu = Some(11)), 0));
        assert!(!menu_should_update(&base, &base, 0));
    }

    #[test]
    fn process_rows() {
        let s = Snapshot {
            processes: Some(vec![ProcRow {
                pid: 1,
                cpu: 12.34,
                rss: 300 << 20,
                name: "WindowServer".into(),
            }]),
            ..Default::default()
        };
        assert_eq!(
            proc_rows(s.processes.as_deref().unwrap_or(&[])),
            vec![(
                "WindowServer".to_string(),
                "12.3%".to_string(),
                "300 MB".to_string()
            )]
        );
    }
}
