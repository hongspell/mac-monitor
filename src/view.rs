//! 界面共用的纯函数：告警级别、名称、菜单栏文字、进程行。
//! 面板和桌面窗口的显示模型在 dash.rs（新版界面）。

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

/// CPU 温度、内存压力、热状态三者取最严重的。
pub fn alert(s: &Snapshot) -> Alert {
    let t = match s.thermal.as_ref().map(|t| t.cpu_max) {
        Some(c) if c >= s.limits.temp_crit() => Alert::Critical,
        Some(c) if c >= s.limits.temp_warn => Alert::Warn,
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

/// 占用类读数的告警线（百分比）：到 `USAGE_WARN` 变琥珀，到 `USAGE_CRIT` 变砖红。
/// CPU 使用率、内存占用、启动卷已用空间共用；平时都是普通颜色，真的紧张了才变。
pub const USAGE_WARN: f64 = 90.0;
pub const USAGE_CRIT: f64 = 95.0;

pub fn usage_alert(pct: f64) -> Alert {
    if pct >= USAGE_CRIT {
        Alert::Critical
    } else if pct >= USAGE_WARN {
        Alert::Warn
    } else {
        Alert::Normal
    }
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
    /// 接着电源（在充或没在充）。
    pub charging: bool,
    /// 真的在往电池里充（菜单栏画闪电；接着电源但没在充画插头）。
    pub filling: bool,
    /// 整机功耗，0.1 W。
    pub power: Option<i64>,
    /// 启动卷已用空间，百分比。
    pub disk: Option<i64>,
    /// 每个模块的告警级别（按 Module 的顺序）：只给数值上色。
    pub lv: [Alert; 8],
    /// 整体告警（温度、热状态、内存压力、电量），不管对应的模块有没有显示在菜单栏：✻ 跟着它变色（D-055）。
    pub star: Alert,
    /// 设置里关掉了 ✻（界面这边填；`menu_vals` 总是 false）。真正画不画见 menubar::star_shown。
    pub hide_star: bool,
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
        || shown.star != new.star
        || shown.charging != new.charging
        || shown.filling != new.filling
        || shown.mem != new.mem
        || shown.bat != new.bat
        || shown.net != new.net
        || shown.disk != new.disk
        || moved(shown.cpu, new.cpu, scale(MENU_DEADBAND))
        || moved(shown.gpu, new.gpu, scale(MENU_DEADBAND))
        || moved(shown.temp, new.temp, scale(MENU_DEADBAND))
        || moved(shown.power, new.power, scale(MENU_DEADBAND_POWER))
}

/// 菜单栏项念出来的文字（无障碍标签）：“CPU 10%，温度 48°C”。菜单栏项是一张图，旁白读不到里面的字。
/// 没选任何模块时只有应用名。
pub fn menu_spoken(v: &MenuVals, l: crate::i18n::Lang) -> String {
    use crate::i18n::{Key, t};
    // 设置菜单里的名字，去掉括号里的说明（“网速（下/上）”）。
    let name = |m: Module| {
        let n = t(l, m.key());
        n.split(['(', '（']).next().unwrap_or(n).trim_end()
    };
    let num = |x: Option<i64>, unit: &str| {
        x.map_or_else(|| format::DASH.to_string(), |n| format!("{n}{unit}"))
    };
    let parts: Vec<String> = v
        .mods
        .iter()
        .map(|m| {
            let val = match m {
                Module::Cpu => num(v.cpu, "%"),
                Module::Mem => num(v.mem, "%"),
                Module::Temp => num(v.temp, "°C"),
                Module::Gpu => num(v.gpu, "%"),
                Module::Net => match &v.net {
                    Some(((rx, ru), (tx, tu))) => format!(
                        "{} {rx} {ru}B/s, {} {tx} {tu}B/s",
                        t(l, Key::DownWord),
                        t(l, Key::UpWord)
                    )
                    .replace("BB/s", "B/s"),
                    None => format::DASH.to_string(),
                },
                Module::Bat => {
                    let b = num(v.bat, "%");
                    if v.charging && v.bat.is_some() {
                        format!("{b} {}", t(l, Key::Charging2))
                    } else {
                        b
                    }
                }
                Module::Power => v.power.map_or_else(
                    || format::DASH.to_string(),
                    |p| format!("{}.{} W", p / 10, p % 10),
                ),
                Module::Disk => num(v.disk, "%"),
            };
            format!("{} {val}", name(m))
        })
        .collect();
    if parts.is_empty() {
        t(l, Key::AppName).to_string()
    } else {
        parts.join(if l == crate::i18n::Lang::Zh {
            "，"
        } else {
            ", "
        })
    }
}

/// 菜单栏项是不是宽到可能放不下：刘海右边那一段要和别的菜单栏项、控制中心、时钟分，
/// 我们自己占到四成以上就提醒（系统放不下时会把整个项藏掉，没有任何提示，应用这边也查不出来，D-051）。
/// `right_of_notch` 为 None 表示没有刘海，不提醒。
pub fn menu_crowded(item_w: f64, right_of_notch: Option<f64>) -> bool {
    right_of_notch.is_some_and(|w| w > 0.0 && item_w > w * 0.4)
}

/// 网速的菜单栏写法：数字最多 3 位、单位一个字母（B/K/M/G）。
pub fn rate_short(v: Option<f64>) -> Option<(String, &'static str)> {
    let (n, u) = format::rate_compact(v);
    if n == format::DASH {
        return None;
    }
    // 菜单栏只留量级的那一个字母。
    Some((
        n,
        match u {
            "KB/s" => "K",
            "MB/s" => "M",
            "GB/s" => "G",
            _ => "B",
        },
    ))
}

pub fn menu_vals(s: &Snapshot, mods: Mods) -> MenuVals {
    let r = |v: Option<f64>| {
        v.filter(|x| x.is_finite())
            .map(|x| x.clamp(0.0, 999.0).round() as i64)
    };
    let temp_alert = {
        let t = match s.thermal.as_ref().map(|t| t.cpu_max) {
            Some(c) if c >= s.limits.temp_crit() => Alert::Critical,
            Some(c) if c >= s.limits.temp_warn => Alert::Warn,
            _ => Alert::Normal,
        };
        let th = match s.thermal_state {
            Some(ThermalLevel::Critical) => Alert::Critical,
            Some(ThermalLevel::Serious) => Alert::Warn,
            _ => Alert::Normal,
        };
        t.max(th)
    };
    // 内存：系统报的压力和占用百分比，取更严重的。
    let mem_alert = match s.memory.as_ref().and_then(|m| m.pressure) {
        Some(Pressure::Critical) => Alert::Critical,
        Some(Pressure::Warning) => Alert::Warn,
        _ => Alert::Normal,
    }
    .max(
        s.memory
            .as_ref()
            .filter(|m| m.total > 0)
            .map_or(Alert::Normal, |m| {
                usage_alert(m.used as f64 / m.total as f64 * 100.0)
            }),
    );
    let cpu_alert = s
        .cpu
        .as_ref()
        .map_or(Alert::Normal, |c| usage_alert(c.total));
    let disk_used = s
        .volumes
        .as_ref()
        .and_then(|v| v.first())
        .filter(|v| v.total > 0)
        .map(|v| v.used as f64 / v.total as f64 * 100.0);
    let bat = s.battery.as_ref();
    let discharging = bat.is_some_and(|b| b.state == ChargeState::Discharging);
    let bat_alert = match bat.map(|b| b.percent) {
        Some(p) if discharging && p < 10.0 => Alert::Critical,
        Some(p) if discharging && p < 20.0 => Alert::Warn,
        _ => Alert::Normal,
    };
    let mut lv = [Alert::Normal; 8];
    // CPU 的数字：占用高或者温度高都变色。
    lv[Module::Cpu as usize] = temp_alert.max(cpu_alert);
    lv[Module::Disk as usize] = disk_used.map_or(Alert::Normal, usage_alert);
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
        filling: bat.is_some_and(|b| b.state == ChargeState::Charging),
        power: s
            .power
            .filter(|p| p.is_finite() && has(Module::Power))
            .map(|p| (p.clamp(0.0, 999.0) * 10.0).round() as i64),
        // 和面板的存储卡片同一个数（四舍五入）。
        disk: r(disk_used
            .filter(|_| has(Module::Disk))
            .map(|p| p.min(100.0))),
        lv,
        star: alert(s).max(bat_alert),
        hide_star: false,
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

/// 已开机时长的文字：满一天“2 天 18 小时”，满一小时“18 小时 27 分钟”，否则“27 分钟”。
pub fn uptime_text(secs: u64, l: crate::i18n::Lang) -> String {
    use crate::i18n::{Key, tf};
    let (d, h, m) = (secs / 86_400, secs % 86_400 / 3600, secs % 3600 / 60);
    if d > 0 {
        tf(l, Key::UptimeDhFmt, &[&d.to_string(), &h.to_string()])
    } else if h > 0 {
        tf(l, Key::UptimeHmFmt, &[&h.to_string(), &m.to_string()])
    } else {
        tf(l, Key::MinsShortFmt, &[&m.to_string()])
    }
}

/// “保持亮屏”的选项：(标签, 分钟数)。0 = 关闭，`u32::MAX` = 直到手动关闭。
pub const AWAKE_CHOICES: [(u8, u32); 5] = [(0, 0), (1, 30), (2, 60), (3, 120), (4, u32::MAX)];

/// 标签对应的分钟数；不认识的标签当作关闭。
pub fn awake_minutes(tag: u8) -> u32 {
    AWAKE_CHOICES
        .iter()
        .find(|(t, _)| *t == tag)
        .map_or(0, |(_, m)| *m)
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
    fn star_follows_overall_alert_even_for_hidden_modules() {
        // 菜单栏只显示 CPU；内存压力告警、电量低都要让 ✻ 变色。
        let mut s = Snapshot::default();
        let only_cpu = Mods::of(&[Module::Cpu]);
        assert_eq!(menu_vals(&s, only_cpu).star, Alert::Normal);
        s.thermal_state = Some(ThermalLevel::Serious);
        let v = menu_vals(&s, only_cpu);
        assert_eq!(v.star, Alert::Warn);
        assert_eq!(
            v.level(Module::Mem),
            Alert::Normal,
            "没显示的模块自己不上色"
        );
        assert!(menu_should_update(
            &menu_vals(&Snapshot::default(), only_cpu),
            &v,
            MENU_DEADBAND
        ));
    }

    #[test]
    fn usage_colours() {
        assert_eq!(usage_alert(89.9), Alert::Normal);
        assert_eq!(usage_alert(90.0), Alert::Warn);
        assert_eq!(usage_alert(95.0), Alert::Critical);
        // 典型快照：磁盘用了 37%，都是普通颜色；显示的是已用百分比。
        let all = Mods(0xFF);
        let mut s = crate::dash::typical_snapshot();
        let v = menu_vals(&s, all);
        assert_eq!(v.disk, Some(37));
        assert_eq!(v.lv, [Alert::Normal; 8]);
        // 磁盘 92% 琥珀、96% 砖红。
        let fill = |s: &mut Snapshot, pct: f64| {
            if let Some(vol) = s.volumes.as_mut().and_then(|v| v.first_mut()) {
                vol.used = (vol.total as f64 * pct / 100.0) as u64;
                vol.available = vol.total - vol.used;
            }
        };
        fill(&mut s, 92.0);
        assert_eq!(menu_vals(&s, all).level(Module::Disk), Alert::Warn);
        fill(&mut s, 96.0);
        assert_eq!(menu_vals(&s, all).level(Module::Disk), Alert::Critical);
        assert_eq!(menu_vals(&s, all).disk, Some(96));
        // CPU 占用和内存占用到线也变色；内存没有压力告警时按百分比。
        if let Some(c) = s.cpu.as_mut() {
            c.total = 96.0;
        }
        if let Some(m) = s.memory.as_mut() {
            m.used = m.total / 100 * 91;
        }
        let v = menu_vals(&s, all);
        assert_eq!(v.level(Module::Cpu), Alert::Critical);
        assert_eq!(v.level(Module::Mem), Alert::Warn);
        // 这些不算进 ✻ 的整体告警（CPU 一冲高 ✻ 就冒出来太吵）。
        assert_eq!(v.star, Alert::Normal);
    }

    #[test]
    fn charging_and_plugged() {
        let all = Mods(0xFF);
        let mut s = crate::dash::typical_snapshot();
        let set = |s: &mut Snapshot, st: ChargeState| {
            if let Some(b) = s.battery.as_mut() {
                b.state = st;
            }
        };
        set(&mut s, ChargeState::Discharging);
        let v = menu_vals(&s, all);
        assert!(!v.charging && !v.filling);
        set(&mut s, ChargeState::OnAc);
        let v = menu_vals(&s, all);
        assert!(v.charging && !v.filling, "接着电源没在充：插头");
        set(&mut s, ChargeState::Charging);
        let v = menu_vals(&s, all);
        assert!(v.charging && v.filling, "在充：闪电");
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
    fn spoken_label_and_crowding() {
        use crate::i18n::Lang;
        let v = MenuVals {
            mods: Mods::of(&[
                Module::Cpu,
                Module::Temp,
                Module::Net,
                Module::Bat,
                Module::Power,
            ]),
            cpu: Some(10),
            temp: Some(48),
            net: Some((("1.2".into(), "M"), ("86".into(), "K"))),
            bat: Some(74),
            charging: true,
            power: Some(62),
            ..Default::default()
        };
        assert_eq!(
            menu_spoken(&v, Lang::En),
            "CPU Usage 10%, CPU Temperature 48°C, Network down 1.2 MB/s, up 86 KB/s, Battery 74% charging, System Power 6.2 W"
        );
        assert!(menu_spoken(&v, Lang::Zh).contains(" 10%，"));
        let none = MenuVals {
            mods: Mods::of(&[Module::Cpu]),
            ..Default::default()
        };
        assert_eq!(menu_spoken(&none, Lang::En), "CPU Usage —");
        assert_eq!(menu_spoken(&MenuVals::default(), Lang::En), "Mac Monitor");
        // 1710 宽的刘海屏，刘海右边约 765 pt：默认两项（98）不提醒，8 项全开（410）提醒；没有刘海不提醒。
        assert!(!menu_crowded(98.0, Some(765.0)));
        assert!(menu_crowded(410.0, Some(765.0)));
        assert!(!menu_crowded(410.0, None));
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

    #[test]
    fn uptime_wording() {
        use crate::i18n::Lang;
        assert_eq!(
            uptime_text(2 * 86_400 + 18 * 3600 + 27 * 60, Lang::Zh),
            "2 天 18 小时"
        );
        assert_eq!(
            uptime_text(2 * 86_400 + 18 * 3600 + 27 * 60, Lang::En),
            "2d 18h"
        );
        assert_eq!(uptime_text(18 * 3600 + 27 * 60 + 59, Lang::En), "18h 27m");
        assert_eq!(uptime_text(18 * 3600, Lang::Zh), "18 小时 0 分钟");
        assert_eq!(uptime_text(59, Lang::En), "0 min");
        assert_eq!(uptime_text(27 * 60, Lang::Zh), "27 分钟");
    }

    #[test]
    fn awake_choices() {
        assert_eq!(awake_minutes(0), 0);
        assert_eq!(awake_minutes(2), 60);
        assert_eq!(awake_minutes(4), u32::MAX);
        assert_eq!(awake_minutes(99), 0, "不认识的标签当作关闭");
    }
}
