//! 智能摘要：按本地规则从快照生成一两句对话口吻的话（纯函数，不联网、不用模型），中英两套模板。
//! 规则（片段、阈值、排序）见 docs/design/spec.md 第 4 节；措辞模板与 docs/design/concepts/index.html 的 insight() 一致。

use crate::format;
use crate::i18n::Lang;
use crate::sampler::battery::ChargeState;
use crate::sampler::memory::Pressure;
use crate::sampler::temperature::ThermalLevel;
use crate::store::Snapshot;

/// 严重程度：决定状态指示的颜色，也决定开头一句选哪个。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub enum Level {
    #[default]
    Calm,
    Busy,
    Warn,
    Crit,
}

/// 摘要里的一段：普通文字，或要强调的数字（渲染器用陶土橙/等宽数字显示）。
#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Text(String),
    Num { text: String, unit: &'static str },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Insight {
    pub level: Level,
    pub tokens: Vec<Tok>,
    /// “依据”：规则用到的数值，一行小字。
    pub basis: String,
    /// 措辞是否变了（星芒“思考”只在它变化时播放）：由级别、开头、CPU 档位、主要进程决定，不含数值。
    pub key: u64,
}

impl Insight {
    #[cfg(test)]
    pub fn text(&self) -> String {
        self.tokens
            .iter()
            .map(|t| match t {
                Tok::Text(s) => s.clone(),
                Tok::Num { text, unit } => format!("{text}{unit}"),
            })
            .collect()
    }
}

/// 进程 CPU 至少这么高才点名。
pub const TOP_PROC_MIN: f64 = 10.0;
const NAME_MAX: usize = 16;

/// “最近”的时间窗：面板打开时 2 秒一采，6 秒多一点正好含 3 个点（留出定时器抖动）。
const RECENT: std::time::Duration = std::time::Duration::from_millis(6500);

/// 最近一小段的 CPU 平均和用到的点数；措辞的档位按它定。
fn cpu_recent(s: &Snapshot) -> Option<(f64, usize)> {
    let h = s.history.cpu.recent(RECENT);
    if h.is_empty() {
        return s.cpu.as_ref().map(|c| (c.total, 1));
    }
    Some((
        h.iter().map(|v| f64::from(*v)).sum::<f64>() / h.len() as f64,
        h.len(),
    ))
}

/// 温度趋势看多长一段、变化多少才值得说、至少要隔多久的两个点。
const TREND_WINDOW: std::time::Duration = std::time::Duration::from_secs(120);
const TREND_MIN_C: f32 = 8.0;
const TREND_MIN_SPAN: std::time::Duration = std::time::Duration::from_secs(30);

/// 最近两分钟温度的变化（°C，升为正）和两点相隔的秒数；变化不到 8° 或相隔太短不算。
fn temp_trend(s: &Snapshot) -> Option<(f32, u64)> {
    let (from, to, span) = s.history.temp.change_over(TREND_WINDOW)?;
    let d = to - from;
    (span >= TREND_MIN_SPAN && d.abs() >= TREND_MIN_C).then_some((d, span.as_secs()))
}

/// 这段时间的说法：“2 分钟”“1 分钟”“40 秒” / “2 min”“1 min”“40 s”。
fn span_words(secs: u64, zh: bool) -> String {
    let (n, minutes) = if secs >= 90 {
        (2, true)
    } else if secs >= 50 {
        (1, true)
    } else {
        ((secs / 10) * 10, false)
    };
    match (zh, minutes) {
        (true, true) => format!("{n} 分钟"),
        (true, false) => format!("{n} 秒"),
        (false, true) => format!("{n} min"),
        (false, false) => format!("{n} s"),
    }
}

fn short_name(n: &str) -> String {
    if n.chars().count() <= NAME_MAX {
        n.to_string()
    } else {
        let mut s: String = n.chars().take(NAME_MAX - 1).collect();
        s.push('…');
        s
    }
}

fn txt(s: impl Into<String>) -> Tok {
    Tok::Text(s.into())
}
fn deg(t: f64) -> Tok {
    Tok::Num {
        text: format!("{}", t.round() as i64),
        unit: "°",
    }
}

struct Lead {
    level: Level,
    id: u8,
    toks: Vec<Tok>,
}

fn leads(s: &Snapshot, zh: bool) -> Vec<Lead> {
    let mut v = Vec::new();
    if let Some(m) = &s.memory {
        match m.pressure {
            Some(Pressure::Critical) => v.push(Lead {
                level: Level::Crit,
                id: 1,
                toks: vec![txt(if zh {
                    "内存严重不足，系统正在大量换页。"
                } else {
                    "Memory is critically low; macOS is swapping hard."
                })],
            }),
            Some(Pressure::Warning) => {
                let sw = format::mem_bytes(m.swap_used.unwrap_or(0));
                let (n, u) = sw.split_once(' ').unwrap_or((&sw, ""));
                let num = Tok::Num {
                    text: n.to_string(),
                    unit: if u == "GB" {
                        " GB"
                    } else if u == "MB" {
                        " MB"
                    } else {
                        ""
                    },
                };
                v.push(Lead {
                    level: Level::Warn,
                    id: 2,
                    toks: if zh {
                        vec![txt("内存有点紧张，已经用到交换区 "), num, txt("。")]
                    } else {
                        vec![
                            txt("Memory is getting tight — "),
                            num,
                            txt(" is already in swap."),
                        ]
                    },
                })
            }
            _ => {
                if let Some(sw) = m.swap_used
                    && sw >= 2 << 30
                {
                    let t = format::mem_bytes(sw);
                    v.push(Lead {
                        level: Level::Busy,
                        id: 3,
                        toks: vec![txt(if zh {
                            format!("交换区用到了 {t}。")
                        } else {
                            format!("{t} is in swap.")
                        })],
                    })
                }
            }
        }
    }
    let tmax = s.thermal.as_ref().map(|t| t.cpu_max);
    match (s.thermal_state, tmax) {
        (Some(ThermalLevel::Critical), _) => v.push(Lead {
            level: Level::Crit,
            id: 4,
            toks: vec![txt(if zh {
                "温度到了危急水平。"
            } else {
                "Temperatures are critical."
            })],
        }),
        (Some(ThermalLevel::Serious), t) => v.push(Lead {
            level: Level::Warn,
            id: 5,
            toks: match (zh, t) {
                (true, Some(t)) => {
                    vec![txt("机器有点热，系统已经开始降频，CPU "), deg(t), txt("。")]
                }
                (false, Some(t)) => vec![
                    txt("It's running hot and macOS has started throttling — the CPU is at "),
                    deg(t),
                    txt("."),
                ],
                (true, None) => vec![txt("机器有点热，系统已经开始降频。")],
                (false, None) => vec![txt("It's running hot and macOS has started throttling.")],
            },
        }),
        (_, Some(t)) if t >= s.limits.temp_crit() => v.push(Lead {
            level: Level::Crit,
            id: 6,
            toks: if zh {
                vec![txt("CPU 到了 "), deg(t), txt("，有点烫。")]
            } else {
                vec![txt("The CPU hit "), deg(t), txt(" — that's hot.")]
            },
        }),
        (_, Some(t)) if t >= s.limits.temp_warn => v.push(Lead {
            level: Level::Warn,
            id: 7,
            toks: if zh {
                vec![txt("温度偏高，"), deg(t), txt("。")]
            } else {
                vec![txt("Temperatures are up at "), deg(t), txt(".")]
            },
        }),
        _ => {}
    }
    if let Some(vol) = s.volumes.as_ref().and_then(|v| v.first())
        && vol.total > 0
    {
        let free = vol.available as f64 / vol.total as f64;
        if free < 0.10 {
            let f = format::disk_bytes(vol.available);
            v.push(Lead {
                level: if free < 0.05 {
                    Level::Crit
                } else {
                    Level::Warn
                },
                id: 8,
                toks: vec![txt(if zh {
                    format!("启动磁盘只剩 {f}。")
                } else {
                    format!("Only {f} left on the startup disk.")
                })],
            })
        }
    }
    if let Some(b) = &s.battery
        && b.state == ChargeState::Discharging
        && b.percent < 20.0
    {
        let p = format!("{}", b.percent.round() as i64);
        v.push(Lead {
            level: if b.percent < 10.0 {
                Level::Crit
            } else {
                Level::Warn
            },
            id: 9,
            toks: if zh {
                vec![
                    txt("电量只剩 "),
                    Tok::Num { text: p, unit: "%" },
                    txt("，记得接上电源。"),
                ]
            } else {
                vec![
                    txt("Battery's down to "),
                    Tok::Num { text: p, unit: "%" },
                    txt(" — worth plugging in."),
                ]
            },
        })
    }
    v.sort_by_key(|l| std::cmp::Reverse(l.level));
    v
}

pub fn summarize(s: &Snapshot, lang: Lang) -> Insight {
    let zh = lang == Lang::Zh;
    let Some((recent, recent_n)) = cpu_recent(s) else {
        return Insight {
            level: Level::Calm,
            tokens: vec![txt(crate::i18n::t(lang, crate::i18n::Key::Collecting))],
            basis: String::new(),
            key: 0,
        };
    };
    let bucket = |v: f64| -> u8 {
        if v < 50.0 {
            0
        } else if v < 85.0 {
            1
        } else {
            2
        }
    };
    let cpu_lv = bucket(recent);
    // 句子里的数字：平时用当前值（和卡片上的大数字一致）；当前值和最近平均不在同一档（突刺、刚降下来）时
    // 用平均值，否则会写出“只用了 92%”这种和措辞矛盾的话（D-048）。
    let cpu_shown = s
        .cpu
        .as_ref()
        .map(|c| c.total)
        .filter(|now| bucket(*now) == cpu_lv)
        .unwrap_or(recent);
    let ls = leads(s, zh);
    let mut level = match cpu_lv {
        0 => Level::Calm,
        1 => Level::Busy,
        _ => Level::Warn,
    };
    if let Some(l) = ls.first() {
        level = level.max(l.level);
    }
    let ncores = s.cpu.as_ref().map_or(10, |c| c.cores.len().max(1)) as f64;
    let top = s
        .processes
        .as_ref()
        .and_then(|p| p.first())
        .filter(|p| p.cpu >= TOP_PROC_MIN);
    let most = top.is_some_and(|p| p.cpu / ncores >= recent * 0.5);
    let tmax = s.thermal.as_ref().map(|t| t.cpu_max);
    let temp_ok = tmax.is_some_and(|t| t < s.limits.temp_warn)
        && !matches!(
            s.thermal_state,
            Some(ThermalLevel::Serious | ThermalLevel::Critical)
        );
    let cpu_tok = Tok::Num {
        text: format!("{}", cpu_shown.clamp(0.0, 100.0).round() as i64),
        unit: "%",
    };

    let mut out: Vec<Tok> = Vec::new();
    if !ls.is_empty() {
        for l in ls.iter().take(2) {
            out.extend(l.toks.iter().cloned());
        }
        if !zh {
            out.push(txt(" "));
        }
    } else if cpu_lv == 0 {
        out.push(txt(if zh { "一切平稳。" } else { "All calm. " }));
    }
    let name = top.map(|p| short_name(&p.name));
    if cpu_lv == 0 {
        match &name {
            Some(n) => {
                let verb = match (zh, most) {
                    (true, true) => "占了大部分 CPU",
                    (true, false) => "用得最多",
                    (false, true) => "is using most of the CPU",
                    (false, false) => "is the busiest app",
                };
                out.push(txt(if zh {
                    format!("{n} {verb}，CPU 只用了 ")
                } else {
                    format!("{n} {verb}, with the CPU at just ")
                }));
            }
            None => out.push(txt(if zh {
                "CPU 只用了 "
            } else {
                "The CPU is at just "
            })),
        }
        out.push(cpu_tok);
    } else {
        out.push(txt(match (zh, cpu_lv) {
            (true, 2) => "CPU 正在满负荷运转，",
            (true, _) => "CPU 有点忙，",
            (false, 2) => "The CPU is running flat out at ",
            (false, _) => "The CPU is fairly busy at ",
        }));
        out.push(cpu_tok);
        if let Some(n) = &name {
            out.push(txt(if zh {
                format!("，主要是 {n}")
            } else {
                format!(", mostly {n}")
            }));
        }
    }
    // 趋势：最近两分钟里温度变了多少（有时间戳的历史才说得出来，D-048）。0 不提、1 升、2 降。
    let trend = temp_trend(s);
    if temp_ok && let Some(t) = tmax {
        out.push(txt(if zh { "，温度 " } else { ", and it's " }));
        out.push(deg(t));
        if let Some((delta, secs)) = trend {
            let span = span_words(secs, zh);
            let n = Tok::Num {
                text: format!("{}", delta.abs().round() as i64),
                unit: "°",
            };
            match (zh, delta > 0.0) {
                (true, true) => {
                    out.push(txt(format!("，{span}里升了 ")));
                    out.push(n);
                }
                (true, false) => {
                    out.push(txt(format!("，{span}里降了 ")));
                    out.push(n);
                }
                (false, true) => {
                    out.push(txt(", up "));
                    out.push(n);
                    out.push(txt(format!(" in {span}")));
                }
                (false, false) => {
                    out.push(txt(", down "));
                    out.push(n);
                    out.push(txt(format!(" in {span}")));
                }
            }
        }
    }
    let trend_dir: u64 = match trend {
        Some((d, _)) if temp_ok && d > 0.0 => 1,
        Some(_) if temp_ok => 2,
        _ => 0,
    };
    let pressured = s
        .memory
        .as_ref()
        .is_some_and(|m| matches!(m.pressure, Some(Pressure::Warning | Pressure::Critical)));
    match level {
        Level::Calm => out.push(txt(if zh {
            "，不用担心。"
        } else {
            " — nothing to worry about."
        })),
        Level::Busy => out.push(txt(if zh {
            "，暂时没问题。"
        } else {
            " — fine for now."
        })),
        _ if pressured => {
            let big = s
                .processes
                .as_ref()
                .and_then(|p| p.iter().max_by_key(|r| r.rss));
            match big {
                Some(b) => {
                    let (n, m) = (short_name(&b.name), format::mem_bytes(b.rss));
                    out.push(txt(if zh {
                        format!("。可以看看 {n} 是不是开得太多了（{m}）。")
                    } else {
                        format!(". You might check whether {n} has too much open ({m}).")
                    }))
                }
                None => out.push(txt(if zh { "。" } else { "." })),
            }
        }
        _ => out.push(txt(if zh { "。" } else { "." })),
    }

    let th = |t: Option<ThermalLevel>| -> &'static str {
        use crate::i18n::Key;
        crate::i18n::t(
            lang,
            match t {
                Some(ThermalLevel::Fair) => Key::ThFair,
                Some(ThermalLevel::Serious) => Key::ThSerious,
                Some(ThermalLevel::Critical) => Key::ThCritical,
                _ => Key::ThNominal,
            },
        )
    };
    let pr = |p: Option<Pressure>| -> &'static str {
        use crate::i18n::Key;
        crate::i18n::t(
            lang,
            match p {
                Some(Pressure::Warning) => Key::PrWarning,
                Some(Pressure::Critical) => Key::PrCritical,
                _ => Key::PrNormal,
            },
        )
    };
    let tm = tmax.map_or("—".to_string(), |t| format!("{}", t.round() as i64));
    let topb = top.map_or(String::new(), |p| {
        format!(" · {} {:.1}%", short_name(&p.name), p.cpu)
    });
    let press = pr(s.memory.as_ref().and_then(|m| m.pressure));
    // 窗口里只有一个点（采得慢，或刚恢复）时就是当前值，不叫“平均”。
    let avg = match (zh, recent_n > 1) {
        (true, true) => " 6 秒平均",
        (false, true) => " 6 s avg",
        _ => "",
    };
    let basis = if zh {
        format!(
            "CPU{avg} {}% · 最高 {tm} °C · 热状态 {}{topb} · 内存压力 {press}",
            recent.round() as i64,
            th(s.thermal_state)
        )
    } else {
        format!(
            "CPU{avg} {}% · max {tm} °C · thermal {}{topb} · memory {press}",
            recent.round() as i64,
            th(s.thermal_state)
        )
    };
    // 措辞 key：级别、开头的种类、CPU 档位、温度是否正常、主要进程名。
    let mut key: u64 = level as u64;
    for l in ls.iter().take(2) {
        key = key * 31 + u64::from(l.id);
    }
    key = key * 7 + u64::from(cpu_lv);
    key = key * 3 + u64::from(temp_ok);
    key = key * 3 + u64::from(most);
    key = key * 3 + trend_dir;
    for b in name.as_deref().unwrap_or("").bytes() {
        key = key.wrapping_mul(131).wrapping_add(u64::from(b));
    }
    Insight {
        level,
        tokens: out,
        basis,
        key,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sampler::battery::BatterySnap;
    use crate::sampler::memory::MemSnap;
    use crate::sampler::process::ProcRow;
    use crate::sampler::temperature::{TempSource, ThermalSnap};

    fn base() -> Snapshot {
        let mut s = Snapshot::default();
        for v in [5.0, 6.0, 7.0] {
            s.history.cpu.push(v);
        }
        s.thermal = Some(ThermalSnap {
            source: TempSource::Smc,
            cpu_max: 48.0,
            cpu_avg: 44.0,
            gpu: None,
            ssd: None,
            battery: None,
        });
        s.thermal_state = Some(ThermalLevel::Nominal);
        s
    }

    fn with_cpu(hist: [f32; 3]) -> Snapshot {
        let mut s = base();
        s.history = Default::default();
        for v in hist {
            s.history.cpu.push(v);
        }
        s.cpu = Some(crate::sampler::cpu::summarize(
            vec![
                crate::sampler::cpu::CoreUsage {
                    user: f64::from(hist[2]),
                    system: 0.0
                };
                10
            ],
            &[crate::sampler::cpu::CoreKind::Perf; 10],
            None,
        ));
        s
    }

    #[test]
    fn wording_and_number_agree_on_a_spike() {
        // 一次突刺：档位按最近平均算是“平稳”，句子里的数字也得是这个平均，不能是瞬时的 92。
        let i = summarize(&with_cpu([5.0, 5.0, 92.0]), Lang::Zh);
        assert_eq!(i.level, Level::Calm);
        assert!(i.text().contains("CPU 只用了 34%"), "{}", i.text());
        assert!(i.basis.starts_with("CPU 6 秒平均 34%"), "{}", i.basis);
        // 刚降下来：还是“有点忙”，数字是 63 而不是 5。
        let i = summarize(&with_cpu([92.0, 92.0, 5.0]), Lang::En);
        assert_eq!(i.level, Level::Busy);
        assert!(i.text().contains("fairly busy at 63%"), "{}", i.text());
    }

    #[test]
    fn temperature_trend_and_custom_threshold() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        // 每 4 秒一个点（面板打开时的温度采样间隔），从 `from` 匀速变到 `to`，共 `secs` 秒。
        let ramp = |s: &mut Snapshot, from: f32, to: f32, secs: u64| {
            let n = secs / 4;
            for i in 0..=n {
                let v = from + (to - from) * i as f32 / n as f32;
                s.history.temp.push_at(t0 + Duration::from_secs(i * 4), v);
            }
            if let Some(t) = s.thermal.as_mut() {
                t.cpu_max = f64::from(to);
            }
        };
        // 两分钟里从 48° 升到 62°。
        let mut s = base();
        ramp(&mut s, 48.0, 62.0, 120);
        let zh = summarize(&s, Lang::Zh);
        assert!(
            zh.text().contains("温度 62°，2 分钟里升了 14°"),
            "{}",
            zh.text()
        );
        let en = summarize(&s, Lang::En);
        assert!(
            en.text().contains("it's 62°, up 14° in 2 min"),
            "{}",
            en.text()
        );
        assert_ne!(
            zh.key,
            summarize(&base(), Lang::Zh).key,
            "出现趋势时措辞算变了"
        );
        // 变化不到 8° 不提；相隔不到 30 秒不提。
        let mut flat = base();
        ramp(&mut flat, 48.0, 53.0, 100);
        assert!(!summarize(&flat, Lang::Zh).text().contains("升了"));
        let mut quick = base();
        ramp(&mut quick, 40.0, 60.0, 8);
        assert!(!summarize(&quick, Lang::Zh).text().contains("升了"));
        // 降温。
        let mut cool = base();
        ramp(&mut cool, 70.0, 58.0, 60);
        assert!(
            summarize(&cool, Lang::Zh)
                .text()
                .contains("1 分钟里降了 12°"),
            "{}",
            summarize(&cool, Lang::Zh).text()
        );
        // 告警线调到 75：78° 就算偏高；默认 85 时不算。
        let mut warm = base();
        if let Some(t) = warm.thermal.as_mut() {
            t.cpu_max = 78.0;
        }
        assert_eq!(summarize(&warm, Lang::Zh).level, Level::Calm);
        warm.limits.temp_warn = 75.0;
        let i = summarize(&warm, Lang::Zh);
        assert_eq!(i.level, Level::Warn);
        assert!(i.text().starts_with("温度偏高，78°"), "{}", i.text());
        assert_eq!(crate::view::alert(&warm), crate::view::Alert::Warn);
    }

    #[test]
    fn recent_ignores_points_before_a_gap() {
        use std::time::{Duration, Instant};
        // 睡前满载，唤醒后第一个点是 5%：不能把睡前的值算进“最近”。
        let mut s = base();
        s.history = Default::default();
        let t0 = Instant::now();
        s.history.cpu.push_at(t0, 95.0);
        s.history.cpu.push_at(t0 + Duration::from_secs(2), 95.0);
        s.history.cpu.push_at(t0 + Duration::from_secs(900), 5.0);
        let i = summarize(&s, Lang::Zh);
        assert_eq!(i.level, Level::Calm);
        assert!(
            i.basis.starts_with("CPU 5%"),
            "只有一个点时不叫平均：{}",
            i.basis
        );
        // 10 秒一采：窗口里也只有最新一个点。
        let mut s = base();
        s.history = Default::default();
        s.history.cpu.push_at(t0, 80.0);
        s.history.cpu.push_at(t0 + Duration::from_secs(10), 20.0);
        assert!(summarize(&s, Lang::En).basis.starts_with("CPU 20%"));
    }

    fn proc(name: &str, cpu: f64, rss: u64) -> ProcRow {
        ProcRow {
            pid: 1,
            cpu,
            rss,
            name: name.into(),
        }
    }

    #[test]
    fn calm_both_languages() {
        let mut s = base();
        s.processes = Some(vec![proc("Xcode", 23.0, 0), proc("WindowServer", 8.0, 0)]);
        let zh = summarize(&s, Lang::Zh);
        assert_eq!(
            zh.text(),
            "一切平稳。Xcode 用得最多，CPU 只用了 6%，温度 48°，不用担心。"
        );
        assert_eq!(zh.level, Level::Calm);
        let en = summarize(&s, Lang::En);
        assert_eq!(
            en.text(),
            "All calm. Xcode is the busiest app, with the CPU at just 6%, and it's 48° — nothing to worry about."
        );
        assert!(en.basis.contains("Xcode 23.0%"));
    }

    #[test]
    fn most_of_cpu_when_dominant() {
        let mut s = base();
        // 10 核：Xcode 60% 单核 = 整机 6%，≥ 最近平均 6% 的一半
        s.cpu = Some(crate::sampler::cpu::summarize(
            vec![
                crate::sampler::cpu::CoreUsage {
                    user: 6.0,
                    system: 0.0
                };
                10
            ],
            &[crate::sampler::cpu::CoreKind::Perf; 10],
            None,
        ));
        s.processes = Some(vec![proc("Xcode", 60.0, 0)]);
        assert!(
            summarize(&s, Lang::En)
                .text()
                .starts_with("All calm. Xcode is using most of the CPU")
        );
    }

    #[test]
    fn busy_and_full() {
        let mut s = base();
        for _ in 0..3 {
            s.history.cpu.push(70.0);
        }
        let i = summarize(&s, Lang::Zh);
        assert_eq!(i.level, Level::Busy);
        assert!(i.text().starts_with("CPU 有点忙，"), "{}", i.text());
        for _ in 0..3 {
            s.history.cpu.push(95.0);
        }
        let i = summarize(&s, Lang::En);
        assert_eq!(i.level, Level::Warn);
        assert!(
            i.text().starts_with("The CPU is running flat out at "),
            "{}",
            i.text()
        );
    }

    #[test]
    fn memory_tight_suggests_biggest_process() {
        let mut s = base();
        s.memory = Some(MemSnap {
            total: 16 << 30,
            used: 15 << 30,
            app: 10 << 30,
            wired: 3 << 30,
            compressed: 2 << 30,
            cached: 0,
            free: 0,
            pressure: Some(Pressure::Warning),
            swap_used: Some(3 << 30),
            swap_total: Some(4 << 30),
        });
        s.processes = Some(vec![
            proc("Xcode", 30.0, 1 << 30),
            proc("Google Chrome", 12.0, 4 << 30),
        ]);
        let i = summarize(&s, Lang::Zh);
        assert_eq!(i.level, Level::Warn);
        assert!(
            i.text()
                .starts_with("内存有点紧张，已经用到交换区 3.00 GB。"),
            "{}",
            i.text()
        );
        assert!(
            i.text()
                .ends_with("可以看看 Google Chrome 是不是开得太多了（4.00 GB）。"),
            "{}",
            i.text()
        );
        assert!(
            summarize(&s, Lang::En)
                .text()
                .starts_with("Memory is getting tight — 3.00 GB is already in swap. ")
        );
    }

    #[test]
    fn heat_and_throttle() {
        let mut s = base();
        s.thermal_state = Some(ThermalLevel::Serious);
        let i = summarize(&s, Lang::Zh);
        assert!(
            i.text()
                .starts_with("机器有点热，系统已经开始降频，CPU 48°。"),
            "{}",
            i.text()
        );
        assert!(!i.text().contains("温度 48°"), "降频时不再说温度正常");
        s.thermal_state = Some(ThermalLevel::Nominal);
        if let Some(t) = s.thermal.as_mut() {
            t.cpu_max = 96.0;
        }
        let i = summarize(&s, Lang::En);
        assert_eq!(i.level, Level::Crit);
        assert!(
            i.text().starts_with("The CPU hit 96° — that's hot. "),
            "{}",
            i.text()
        );
    }

    #[test]
    fn low_battery_only_when_discharging() {
        let mut s = base();
        s.battery = Some(BatterySnap {
            percent: 15.0,
            state: ChargeState::Charging,
            minutes: None,
            cycles: None,
            health: None,
            voltage: None,
            power: None,
        });
        assert!(!summarize(&s, Lang::Zh).text().contains("电量"));
        if let Some(b) = s.battery.as_mut() {
            b.state = ChargeState::Discharging;
        }
        assert!(
            summarize(&s, Lang::Zh)
                .text()
                .starts_with("电量只剩 15%，记得接上电源。")
        );
    }

    #[test]
    fn key_changes_with_wording_not_numbers() {
        let mut s = base();
        s.processes = Some(vec![proc("Xcode", 23.0, 0)]);
        let a = summarize(&s, Lang::En);
        if let Some(t) = s.thermal.as_mut() {
            t.cpu_max = 50.0;
        }
        assert_eq!(a.key, summarize(&s, Lang::En).key, "只改温度数值，措辞不变");
        s.processes = Some(vec![proc("Safari", 23.0, 0)]);
        assert_ne!(a.key, summarize(&s, Lang::En).key);
    }

    #[test]
    fn empty_and_truncation() {
        assert_eq!(
            short_name("com.apple.WebKit.WebContent"),
            "com.apple.WebKi…"
        );
        assert_eq!(
            summarize(&Snapshot::default(), Lang::Zh).text(),
            "正在收集数据…"
        );
        assert_eq!(
            summarize(&Snapshot::default(), Lang::En).text(),
            "Gathering data…"
        );
    }
}
