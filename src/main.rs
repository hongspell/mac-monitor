mod ffi;
mod probe;
mod sampler;

use std::process::ExitCode;

const USAGE: &str = "用法：
  mac-monitor --probe                              列出全部传感器和可读属性（JSON）
  mac-monitor --probe-compare <idle.json> <load.json>  对比空闲和满载的温度读数（JSON）
  mac-monitor --dump-once | --selftest N           第 1 期实现
  mac-monitor                                      界面模式，第 1 期实现";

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
        Some("--dump-once") | Some("--selftest") | None => {
            eprintln!("尚未实现（第 1 期）。\n{USAGE}");
            ExitCode::from(2)
        }
        _ => {
            eprintln!("{USAGE}");
            ExitCode::from(2)
        }
    }
}
