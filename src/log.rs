//! 错误日志：~/Library/Logs/mac-monitor/mac-monitor.log。
//! 同一个键 60 秒内只写一次；文件超过 1 MB 时改名为 .1（覆盖旧的）再重新开始。

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const MAX_BYTES: u64 = 1024 * 1024;
const SAME_KEY_GAP: Duration = Duration::from_secs(60);

/// 限速器：同一个键在间隔内只放行一次（纯逻辑，可测试）。
#[derive(Default)]
pub struct Limiter {
    last: HashMap<String, Instant>,
}

impl Limiter {
    pub fn allow(&mut self, key: &str, now: Instant, gap: Duration) -> bool {
        match self.last.get(key) {
            Some(t) if now.duration_since(*t) < gap => false,
            _ => {
                if self.last.len() > 256 {
                    self.last.retain(|_, t| now.duration_since(*t) < gap);
                }
                self.last.insert(key.to_string(), now);
                true
            }
        }
    }
}

static LIMITER: Mutex<Option<Limiter>> = Mutex::new(None);

fn dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Logs/mac-monitor"))
}

/// 记一条错误。任何写日志的失败都静默忽略。
pub fn error(key: &str, msg: &str) {
    let allowed = match LIMITER.lock() {
        Ok(mut g) => {
            g.get_or_insert_with(Limiter::default)
                .allow(key, Instant::now(), SAME_KEY_GAP)
        }
        Err(_) => false,
    };
    if !allowed {
        return;
    }
    let Some(dir) = dir() else { return };
    let _ = write_line(&dir, &format!("{} [{key}] {msg}\n", timestamp()));
}

/// 只在设了环境变量 MACMON_TRACE 时写（验证遮挡/重绘行为用），不限速。
pub fn trace(msg: &str) {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    if !*ON.get_or_init(|| std::env::var_os("MACMON_TRACE").is_some()) {
        return;
    }
    let Some(dir) = dir() else { return };
    let ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let _ = write_line(
        &dir,
        &format!("t={}.{:03} [trace] {msg}\n", ms / 1000, ms % 1000),
    );
}

fn write_line(dir: &std::path::Path, line: &str) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("mac-monitor.log");
    if std::fs::metadata(&path)
        .map(|m| m.len() + line.len() as u64 > MAX_BYTES)
        .unwrap_or(false)
    {
        std::fs::rename(&path, dir.join("mac-monitor.log.1"))?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?
        .write_all(line.as_bytes())
}

fn timestamp() -> String {
    let s = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format!("t={s}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_key_is_rate_limited() {
        let mut l = Limiter::default();
        let t = Instant::now();
        let gap = Duration::from_secs(60);
        assert!(l.allow("cpu", t, gap));
        assert!(!l.allow("cpu", t + Duration::from_secs(59), gap));
        assert!(l.allow("net", t + Duration::from_secs(1), gap));
        assert!(l.allow("cpu", t + Duration::from_secs(60), gap));
    }

    #[test]
    fn rotates_at_limit() {
        let dir = std::env::temp_dir().join(format!("mac-monitor-logtest-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let line = "x".repeat(1000) + "\n";
        for _ in 0..1100 {
            write_line(&dir, &line).unwrap_or(());
        }
        let cur = std::fs::metadata(dir.join("mac-monitor.log"))
            .map(|m| m.len())
            .unwrap_or(u64::MAX);
        let old = std::fs::metadata(dir.join("mac-monitor.log.1"))
            .map(|m| m.len())
            .unwrap_or(u64::MAX);
        assert!(cur <= MAX_BYTES && old <= MAX_BYTES, "{cur} {old}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
