//! 进程前 5（按 CPU）：只在面板打开时每 5 秒运行一次 /bin/ps。
//! ps 异步运行：这一轮启动，下一轮取结果，采集队列不等它（ps 本身 20–30 ms，同步等会超出采集耗时预算）。
//! 输出读进一个复用的缓冲，解析出前 5 行后清空；面板关闭时结束还没取结果的 ps（D-030）。

use std::io::Read;
use std::process::{Child, Command, Stdio};

use serde::Serialize;

pub const TOP_N: usize = 5;
/// 缓冲最多保留这么大的容量，超过就收缩（ps 输出约 30 KB）。
const BUF_KEEP: usize = 64 * 1024;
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

pub struct ProcessCollector {
    child: Option<Child>,
    buf: Vec<u8>,
}

impl ProcessCollector {
    pub fn new() -> ProcessCollector {
        ProcessCollector {
            child: None,
            buf: Vec::new(),
        }
    }

    fn spawn() -> Result<Child, String> {
        Command::new("/bin/ps")
            .args(["-A", "-c", "-r", "-o", "pid=,pcpu=,rss=,comm="])
            // 固定区域设置：逗号小数的区域（de_DE、fr_FR…）下 ps 输出 “26,5”，解析不了，整张表会是空的。
            .env("LC_ALL", "C")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("启动 /bin/ps 失败：{e}"))
    }

    /// 结束还没取结果的 ps 并回收，释放缓冲。
    pub fn reset(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.buf = Vec::new();
    }

    /// 取上一轮 ps 的结果（Ok(None) 表示这是第一轮，只启动了 ps），再启动下一轮。
    pub fn sample(&mut self) -> Result<Option<Vec<ProcRow>>, String> {
        let mut result = Ok(None);
        if let Some(mut c) = self.child.take() {
            self.buf.clear();
            // ps 要么已经结束，要么输出写满管道在等人读；读完它就会退出。
            let read = c.stdout.take().map(|mut o| o.read_to_end(&mut self.buf));
            let status = c.wait();
            result = match (read, status) {
                (Some(Ok(_)), Ok(st)) if st.success() => {
                    let text = String::from_utf8_lossy(&self.buf);
                    Ok(Some(parse_ps(&text, TOP_N, c.id() as i32)))
                }
                (_, Ok(st)) => Err(format!("ps 退出状态 {st}")),
                (_, Err(e)) => Err(format!("等待 ps 失败：{e}")),
            };
            self.buf.clear();
            if self.buf.capacity() > BUF_KEEP {
                self.buf.shrink_to(BUF_KEEP);
            }
        }
        self.child = Some(Self::spawn()?);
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
        assert!(c.child.is_none());
    }
}
