//! 进程前 5（按 CPU）：只在面板打开时每 5 秒运行一次 /bin/ps。
//! ps 异步运行：这一轮启动，下一轮取结果，采集队列不等它（ps 本身 20–30 ms，同步等会超出采集耗时预算）。
//! 输出在一个短命的线程里读完（采集队列不等它，也不会被卡住的 ps 拖住）；面板关闭时结束还没取结果的 ps（D-030、D-056）。

use std::io::Read;
use std::process::{Child, Command, Stdio};

use serde::Serialize;

pub const TOP_N: usize = 5;
const NAME_MAX: usize = 28;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProcRow {
    pub pid: i32,
    /// ps 的 %CPU（单核满载 100%，多核可超过 100）。
    pub cpu: f64,
    /// 常驻内存，字节。
    pub rss: u64,
    pub name: String,
}

/// 解析 `ps -A -c -r -o pid=,pcpu=,rss=,comm=` 的输出（已按 CPU 降序），取前 `n` 行。
/// 进程名可能含空格，放在最后一列。解析不了的行跳过。
pub fn parse_ps(out: &str, n: usize, skip_pid: i32) -> Vec<ProcRow> {
    out.lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let pid = it.next()?.parse::<i32>().ok()?;
            let cpu = it.next()?.parse::<f64>().ok()?;
            let rss_kb = it.next()?.parse::<u64>().ok()?;
            let name: Vec<&str> = it.collect();
            if name.is_empty() || pid == skip_pid {
                return None;
            }
            let mut name = name.join(" ");
            if name.chars().count() > NAME_MAX {
                name = name.chars().take(NAME_MAX - 1).collect::<String>() + "…";
            }
            Some(ProcRow {
                pid,
                cpu,
                rss: rss_kb * 1024,
                name,
            })
        })
        .take(n)
        .collect()
}

/// 一次正在跑的 ps：子进程 + 在后台线程里读它输出的结果。
struct Running {
    child: Child,
    /// 读完（ps 关掉了标准输出）后送来全部输出；读失败送 None。
    out: std::sync::mpsc::Receiver<Option<Vec<u8>>>,
}

pub struct ProcessCollector {
    running: Option<Running>,
}

impl ProcessCollector {
    pub fn new() -> ProcessCollector {
        ProcessCollector { running: None }
    }

    fn spawn() -> Result<Running, String> {
        let mut child = Command::new("/bin/ps")
            .args(["-A", "-c", "-r", "-o", "pid=,pcpu=,rss=,comm="])
            // 固定区域设置：逗号小数的区域（de_DE、fr_FR…）下 ps 输出 “26,5”，解析不了，整张表会是空的。
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("启动 /bin/ps 失败：{e}"))?;
        // 输出在一个短命的线程里读：采集队列从不等 ps。以前是下一轮在采集队列上 read_to_end + wait，
        // ps 万一卡住，采集队列（连同引擎的锁）就一直卡在那里，所有采集都停（D-056）。
        let (tx, rx) = std::sync::mpsc::channel();
        if let Some(mut o) = child.stdout.take() {
            let spawned = std::thread::Builder::new()
                .name("mac-monitor.ps".into())
                .spawn(move || {
                    let mut buf = Vec::with_capacity(48 * 1024);
                    let _ = tx.send(o.read_to_end(&mut buf).ok().map(|_| buf));
                });
            if let Err(e) = spawned {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("启动读取线程失败：{e}"));
            }
        }
        Ok(Running { child, out: rx })
    }

    /// 结束还没取结果的 ps 并回收。
    pub fn reset(&mut self) {
        if let Some(mut r) = self.running.take() {
            let _ = r.child.kill();
            let _ = r.child.wait();
        }
    }

    /// 取上一轮 ps 的结果（Ok(None) 表示这是第一轮，只启动了 ps），再启动下一轮。
    /// 上一轮到现在还没输出完（隔了一个采样间隔，正常只要几十毫秒）就算超时：结束它，报错，不等。
    pub fn sample(&mut self) -> Result<Option<Vec<ProcRow>>, String> {
        let mut result = Ok(None);
        if let Some(mut r) = self.running.take() {
            result = match r.out.try_recv() {
                Ok(Some(buf)) => match r.child.wait() {
                    Ok(st) if st.success() => {
                        let text = String::from_utf8_lossy(&buf);
                        Ok(Some(parse_ps(&text, TOP_N, r.child.id() as i32)))
                    }
                    Ok(st) => Err(format!("ps 退出状态 {st}")),
                    Err(e) => Err(format!("等待 ps 失败：{e}")),
                },
                _ => {
                    let _ = r.child.kill();
                    let _ = r.child.wait();
                    Err("ps 超时或读取失败，已结束".into())
                }
            };
        }
        // 下一轮启动失败不该把已经读到的这一轮结果丢掉。
        match Self::spawn() {
            Ok(r) => self.running = Some(r),
            Err(e) => {
                if result.is_ok() {
                    crate::log::error("ps-spawn", &e);
                } else {
                    return Err(e);
                }
            }
        }
        result
    }
}

impl Drop for ProcessCollector {
    fn drop(&mut self) {
        self.reset();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "  401  35.2 512000 WindowServer
 9001  12.0  20480 Some Helper (Renderer)
 1234   3.5   1024 ps
   88   1.0   2048 launchd
 bad line
 7777   0.5   4096 a-very-long-process-name-that-goes-on-and-on
   12   0.1    512 kernel_task
    1   0.0    256 extra
";

    #[test]
    fn parses_top_n_skipping_self_and_bad_lines() {
        let v = parse_ps(SAMPLE, 5, 1234);
        assert_eq!(v.len(), 5);
        assert_eq!(
            v[0],
            ProcRow {
                pid: 401,
                cpu: 35.2,
                rss: 512000 * 1024,
                name: "WindowServer".into()
            }
        );
        assert_eq!(v[1].name, "Some Helper (Renderer)", "名字里的空格保留");
        assert_eq!(v[2].pid, 88, "跳过 ps 自己和坏行");
        assert!(v[3].name.ends_with('…') && v[3].name.chars().count() == NAME_MAX);
        assert_eq!(v[4].name, "kernel_task");
        assert!(parse_ps("", 5, 0).is_empty());
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_ps_two_rounds() {
        let mut c = ProcessCollector::new();
        assert!(matches!(c.sample(), Ok(None)));
        std::thread::sleep(std::time::Duration::from_millis(500));
        let v = c.sample();
        assert!(
            v.as_ref()
                .is_ok_and(|v| v.as_ref().is_some_and(|v| v.len() == TOP_N)),
            "{v:?}"
        );
        c.reset();
        assert!(c.running.is_none());
    }
}
