mod config;
mod dash;
mod engine;
mod ffi;
mod format;
mod geometry;
mod i18n;
mod insight;
mod log;
mod login;
mod modules;
mod probe;
mod runtime;
mod sampler;
mod scheduler;
mod store;
mod ui;
mod view;

use std::process::ExitCode;
use std::time::{Duration, Instant};

use serde_json::json;

use engine::Engine;
use runtime::Runtime;

const USAGE: &str = "用法：
  mac-monitor --probe                              列出全部传感器和可读属性（JSON）
  mac-monitor --probe-compare <idle.json> <load.json>  对比空闲和满载的温度读数（JSON）
  mac-monitor --dump-once                          采集一轮，输出快照 JSON 后退出
  mac-monitor --selftest N                         无界面运行全部采集器 N 秒，输出耗时统计（JSON）
  mac-monitor                                      界面模式（菜单栏 + 详情面板 + 桌面窗口）
  mac-monitor --ui-open-panel                      界面模式，启动后自动打开详情面板（资源测量用）
  mac-monitor --ui-desktop-visible                 界面模式，把桌面窗口当作一直可见（资源测量用，最坏情况）
  mac-monitor --ui-all                             以上两项同时
  mac-monitor --bench-material <A|B|C|D> <panel|desktop> <秒数>
                                                   材质测量：按真实节奏显示面板或桌面窗口（喂模拟数据），到时间退出
  mac-monitor --login-item status|on|off           查询/设置登录时启动（与菜单项同一套代码；要从 .app 里运行）
  mac-monitor --render-preview <dir> [--theme instrument|field|correspondence|all] [--lang zh|en|all]
                                                   开发用：把各风格的面板和桌面窗口画成 PNG（屏幕外渲染，典型快照）";

fn print_json(v: &serde_json::Value) -> ExitCode {
    match serde_json::to_string_pretty(v) {
        Ok(s) => {
            println!("{s}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("JSON 序列化失败：{e}");
            ExitCode::FAILURE
        }
    }
}

fn read_json(path: &str) -> Result<serde_json::Value, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("{path}: {e}"))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--probe") => print_json(&probe::run()),
        Some("--probe-compare") if args.len() == 3 => {
            match (read_json(&args[1]), read_json(&args[2])) {
                (Ok(a), Ok(b)) => print_json(&probe::compare(&a, &b)),
                (Err(e), _) | (_, Err(e)) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--dump-once") => dump_once(),
        Some("--bench-material") if args.len() == 4 => {
            let Some(secs) = args[3].parse::<u64>().ok().filter(|s| *s > 0) else {
                eprintln!("{USAGE}");
                return ExitCode::from(2);
            };
            let r = ui::bench(
                || {
                    let mut e = Engine::new();
                    e.set_sink(Box::new(|_| {}));
                    Runtime::start(e)
                },
                &args[1],
                &args[2],
                secs,
            );
            match r {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::from(2)
                }
            }
        }
        Some("--render-preview") if args.len() >= 2 => {
            let opt = |k: &str| {
                args.iter()
                    .position(|a| a == k)
                    .and_then(|i| args.get(i + 1))
                    .map(String::as_str)
            };
            match ui::preview::run(
                std::path::Path::new(&args[1]),
                opt("--theme"),
                opt("--lang"),
            ) {
                Ok(files) => {
                    for f in files {
                        println!("{}", f.display());
                    }
                    ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("{e}");
                    ExitCode::FAILURE
                }
            }
        }
        Some("--login-item") => login_item(args.get(1).map(String::as_str)),
        Some("--selftest") => match args.get(1).and_then(|n| n.parse::<u64>().ok()) {
            Some(n) if n > 0 => selftest(n),
            _ => {
                eprintln!("{USAGE}");
                ExitCode::from(2)
            }
        },
        None | Some("--ui-open-panel") | Some("--ui-desktop-visible") | Some("--ui-all") => {
            let a = args.first().map(String::as_str);
            let open_panel = matches!(a, Some("--ui-open-panel") | Some("--ui-all"));
            let force_desktop = matches!(a, Some("--ui-desktop-visible") | Some("--ui-all"));
            ui::run(
                || {
                    let mut e = Engine::new();
                    e.set_sink(Box::new(ui::post_update));
                    Runtime::start(e)
                },
                open_panel,
                force_desktop,
            );
            ExitCode::SUCCESS
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}

fn login_item(cmd: Option<&str>) -> ExitCode {
    let r = match cmd {
        Some("on") => login::enable().map(|m| format!("已启用：{m:?}")),
        Some("off") => login::disable().map(|_| "已关闭".to_string()),
        Some("status") => Ok(format!("{:?}", login::current())),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };
    let detail = format!(
        "in_bundle={} sm_status={:?} agent_plist={}",
        ffi::login::in_bundle(),
        ffi::login::status(),
        login::agent_path().is_some_and(|p| p.exists())
    );
    match r {
        Ok(s) => {
            println!("{s}  ({detail})");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{e}  ({detail})");
            ExitCode::FAILURE
        }
    }
}

fn dump_once() -> ExitCode {
    let mut e = Engine::new();
    e.sample_all_twice(Duration::from_secs(1));
    let failures: Vec<_> = e.stats.iter().filter(|s| s.failures > 0).cloned().collect();
    match serde_json::to_value(&e.snap) {
        Ok(snap) => print_json(&json!({ "snapshot": snap, "failures": failures })),
        Err(err) => {
            eprintln!("JSON 序列化失败：{err}");
            ExitCode::FAILURE
        }
    }
}

/// 无界面运行：真实的队列和定时器，面板视为打开（全部采集器都跑）。
fn selftest(secs: u64) -> ExitCode {
    let mut e = Engine::new();
    e.set_panel_open(true);
    e.set_desktop_visible(true);
    let t0 = Instant::now();
    let rt = Runtime::start(e);
    std::thread::sleep(Duration::from_secs(secs));
    let elapsed = t0.elapsed().as_secs_f64();
    let Some((stats, ticks, period, low_power)) = rt.inspect(|e| {
        (
            e.stats.clone(),
            e.tick_stats.clone(),
            e.period(),
            e.mode.low_power,
        )
    }) else {
        eprintln!("读取引擎状态失败");
        return ExitCode::FAILURE;
    };
    let total_us: u64 = stats.iter().map(|s| s.total_us).sum();
    let jobs: Vec<_> = stats
        .iter()
        .map(|s| {
            json!({
                "job": s.job,
                "calls": s.calls,
                "failures": s.failures,
                "panics": s.panics,
                "avg_us": if s.calls > 0 { s.total_us as f64 / s.calls as f64 } else { 0.0 },
                "max_us": s.max_us,
            })
        })
        .collect();
    print_json(&json!({
        "seconds": elapsed,
        "timer_period_ms": period.as_millis() as u64,
        "low_power_mode": low_power,
        "jobs": jobs,
        "collect_ms_per_second": total_us as f64 / 1000.0 / elapsed,
        "timer": ticks,
    }))
}
