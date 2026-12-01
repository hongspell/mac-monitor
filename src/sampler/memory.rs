//! 内存：host_statistics64 + vm.swapusage + 内存压力。
//!
//! “已使用”对齐活动监视器的“已使用内存” = App 内存 + 联动内存 + 被压缩。
//! App 内存 = 匿名页（internal）− 可清除页（purgeable）。

use serde::Serialize;

use crate::ffi::mach::{self, VmPages};
use crate::ffi::sysctl;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Pressure {
    Normal,
    Warning,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MemSnap {
    pub total: u64,
    pub used: u64,
    pub app: u64,
    pub wired: u64,
    pub compressed: u64,
    /// 已缓存文件（file-backed + 可清除）。
    pub cached: u64,
    pub free: u64,
    pub pressure: Option<Pressure>,
    pub swap_used: Option<u64>,
    pub swap_total: Option<u64>,
}

/// 按页统计算出各项字节数（纯函数）。
pub fn breakdown(p: &VmPages, page: u64, total: u64) -> MemSnap {
    let app = p.internal.saturating_sub(p.purgeable) * page;
    let wired = p.wired * page;
    let compressed = p.compressor * page;
    let used = (app + wired + compressed).min(total);
    MemSnap {
        total,
        used,
        app,
        wired,
        compressed,
        cached: (p.external + p.purgeable) * page,
        free: total.saturating_sub(used),
        pressure: None,
        swap_used: None,
        swap_total: None,
    }
}

/// kern.memorystatus_vm_pressure_level：1 正常，2 警告，4 严重。
pub fn pressure_from_level(level: i64) -> Option<Pressure> {
    match level {
        1 => Some(Pressure::Normal),
        2 => Some(Pressure::Warning),
        4 => Some(Pressure::Critical),
        _ => None,
    }
}

/// struct xsw_usage { u64 total; u64 avail; u64 used; u32 pagesize; boolean_t encrypted; }
pub fn parse_swapusage(b: &[u8]) -> Option<(u64, u64)> {
    let rd = |o: usize| {
        b.get(o..o + 8)
            .and_then(|s| s.try_into().ok())
            .map(u64::from_ne_bytes)
    };
    Some((rd(16)?, rd(0)?))
}

pub struct MemoryCollector {
    page: u64,
    total: u64,
}

impl MemoryCollector {
    pub fn new() -> MemoryCollector {
        MemoryCollector {
            page: sysctl::int("hw.pagesize")
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(16384),
            total: sysctl::int("hw.memsize")
                .and_then(|v| u64::try_from(v).ok())
                .unwrap_or(0),
        }
    }

    pub fn sample(&mut self) -> Result<MemSnap, String> {
        if self.total == 0 {
            return Err("hw.memsize 读取失败".into());
        }
        let pages = mach::vm_pages().ok_or("host_statistics64 失败")?;
        let mut m = breakdown(&pages, self.page, self.total);
        m.pressure =
            sysctl::int("kern.memorystatus_vm_pressure_level").and_then(pressure_from_level);
        if let Some((used, total)) = sysctl::bytes("vm.swapusage")
            .as_deref()
            .and_then(parse_swapusage)
        {
            m.swap_used = Some(used);
            m.swap_total = Some(total);
        }
        Ok(m)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn used_is_app_plus_wired_plus_compressed() {
        let p = VmPages {
            internal: 100,
            purgeable: 10,
            wired: 50,
            compressor: 20,
            external: 30,
            ..Default::default()
        };
        let m = breakdown(&p, 16384, 1 << 34);
        assert_eq!(m.app, 90 * 16384);
        assert_eq!(m.used, (90 + 50 + 20) * 16384);
        assert_eq!(m.cached, 40 * 16384);
        assert_eq!(m.free, (1 << 34) - m.used);
    }

    #[test]
    fn used_never_exceeds_total() {
        let p = VmPages {
            internal: 1000,
            wired: 1000,
            ..Default::default()
        };
        let m = breakdown(&p, 4096, 4096 * 100);
        assert_eq!(m.used, 4096 * 100);
        assert_eq!(m.free, 0);
        let p = VmPages {
            internal: 5,
            purgeable: 10,
            ..Default::default()
        };
        assert_eq!(breakdown(&p, 1, 100).app, 0);
    }

    #[test]
    fn pressure_levels() {
        assert_eq!(pressure_from_level(1), Some(Pressure::Normal));
        assert_eq!(pressure_from_level(2), Some(Pressure::Warning));
        assert_eq!(pressure_from_level(4), Some(Pressure::Critical));
        assert_eq!(pressure_from_level(0), None);
    }

    #[test]
    fn swapusage_layout() {
        let mut b = Vec::new();
        b.extend_from_slice(&3000u64.to_ne_bytes()); // total
        b.extend_from_slice(&1000u64.to_ne_bytes()); // avail
        b.extend_from_slice(&2000u64.to_ne_bytes()); // used
        b.extend_from_slice(&16384u32.to_ne_bytes());
        b.extend_from_slice(&0i32.to_ne_bytes());
        assert_eq!(b.len(), std::mem::size_of::<libc::xsw_usage>());
        assert_eq!(parse_swapusage(&b), Some((2000, 3000)));
        assert_eq!(parse_swapusage(&b[..20]), None);
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_memory_is_plausible() {
        let m = MemoryCollector::new()
            .sample()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(m.total >= 8 << 30);
        assert!(m.used > 1 << 30 && m.used < m.total);
        assert!(m.pressure.is_some());
    }
}
