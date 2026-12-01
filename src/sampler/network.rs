//! 网络速率：NET_RT_IFLIST2 的 64 位收发字节计数。默认只统计 en 开头的接口。
//! 全量列表（含所有 utun、awdl、bridge 和组播地址）每 30 次才取一次，用来发现有流量的 en 接口；
//! 其余时候按接口序号只取这几个，开销约为全量的 1/3（D-019）。

use std::collections::HashMap;
use std::mem::{offset_of, size_of};
use std::time::Instant;

use serde::Serialize;

use crate::ffi::sysctl;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IfCounters {
    pub name: String,
    pub index: u16,
    pub rx: u64,
    pub tx: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetSnap {
    /// 字节/秒
    pub rx_rate: f64,
    pub tx_rate: f64,
    pub interfaces: Vec<String>,
}

const OFF_DATA: usize = offset_of!(libc::if_msghdr2, ifm_data);
const OFF_IBYTES: usize = OFF_DATA + offset_of!(libc::if_data64, ifi_ibytes);
const OFF_OBYTES: usize = OFF_DATA + offset_of!(libc::if_data64, ifi_obytes);
const OFF_INDEX: usize = offset_of!(libc::if_msghdr2, ifm_index);
const HDR_LEN: usize = size_of::<libc::if_msghdr2>();
/// 每隔多少次采样重新取一次全量列表。
const RESCAN_EVERY: u32 = 30;
/// 跟踪中的接口完全没有流量时，每隔多少次采样提前重扫一次（第一次立刻）。
const IDLE_RESCAN_EVERY: u32 = 5;

/// 这一轮要不要取全量列表（纯函数）。
/// `idle`：跟踪中的接口已经连续多少轮收发都是 0——多半是流量换到了别的接口（关 Wi-Fi 插网线、
/// 换成 iPhone 共享），不能等满 30 轮（10 秒刷新时是 5 分钟）才发现它（D-048）。
pub fn should_rescan(tracked_empty: bool, samples: u32, idle: u32) -> bool {
    tracked_empty
        || samples.is_multiple_of(RESCAN_EVERY)
        || (idle > 0 && (idle - 1).is_multiple_of(IDLE_RESCAN_EVERY))
}

fn u16_at(b: &[u8], o: usize) -> Option<u16> {
    b.get(o..o + 2)
        .and_then(|s| s.try_into().ok())
        .map(u16::from_ne_bytes)
}
fn u64_at(b: &[u8], o: usize) -> Option<u64> {
    b.get(o..o + 8)
        .and_then(|s| s.try_into().ok())
        .map(u64::from_ne_bytes)
}

/// 解析 sysctl NET_RT_IFLIST2 的输出。每个接口一条 RTM_IFINFO2 消息，
/// 后面紧跟一个 sockaddr_dl（第 5 字节是名字长度，名字从第 8 字节开始）。
pub fn parse_iflist2(buf: &[u8]) -> Vec<IfCounters> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 4 <= buf.len() {
        let Some(len) = u16_at(buf, off).map(usize::from) else {
            break;
        };
        if len == 0 || off + len > buf.len() {
            break;
        }
        let msg = &buf[off..off + len];
        if msg[3] as i32 == libc::RTM_IFINFO2 && len >= HDR_LEN {
            let name = msg.get(HDR_LEN..).and_then(|sdl| {
                let nlen = *sdl.get(5)? as usize;
                sdl.get(8..8 + nlen)
                    .map(|n| String::from_utf8_lossy(n).into_owned())
            });
            if let (Some(name), Some(index), Some(rx), Some(tx)) = (
                name,
                u16_at(msg, OFF_INDEX),
                u64_at(msg, OFF_IBYTES),
                u64_at(msg, OFF_OBYTES),
            ) {
                out.push(IfCounters {
                    name,
                    index,
                    rx,
                    tx,
                });
            }
        }
        off += len;
    }
    out
}

pub fn included(name: &str) -> bool {
    name.starts_with("en")
}

/// 两次计数之间的总增量。新出现的接口不计；计数倒退（接口重置）的接口本次不计。
pub fn delta(prev: &HashMap<String, (u64, u64)>, cur: &[IfCounters]) -> (u64, u64) {
    cur.iter()
        .filter(|c| included(&c.name))
        .filter_map(|c| {
            let &(prx, ptx) = prev.get(&c.name)?;
            Some((c.rx.checked_sub(prx)?, c.tx.checked_sub(ptx)?))
        })
        .fold((0, 0), |(a, b), (x, y)| (a + x, b + y))
}

type Counters = HashMap<String, (u64, u64)>;

/// 全量扫描后要单独跟踪的接口：统计范围内、计数不为 0（从没收发过的接口不跟踪）。
pub fn tracked(all: &[IfCounters]) -> Vec<(String, u16)> {
    all.iter()
        .filter(|c| included(&c.name) && (c.rx > 0 || c.tx > 0))
        .map(|c| (c.name.clone(), c.index))
        .collect()
}

pub struct NetworkCollector {
    prev: Option<(Instant, Counters)>,
    tracked: Vec<(String, u16)>,
    samples: u32,
    /// 连续多少轮差值为 0。
    idle: u32,
}

impl NetworkCollector {
    pub fn new() -> NetworkCollector {
        NetworkCollector {
            prev: None,
            tracked: Vec::new(),
            samples: 0,
            idle: 0,
        }
    }

    pub fn reset(&mut self) {
        self.prev = None;
        self.tracked.clear();
        self.idle = 0;
    }

    /// 只取跟踪中的接口；任何一个取不到或名字对不上（序号被重用）就返回 None，改走全量。
    fn read_tracked(&self) -> Option<Vec<IfCounters>> {
        let mut out = Vec::with_capacity(self.tracked.len());
        for (name, index) in &self.tracked {
            let buf = sysctl::iflist2_for(*index)?;
            let c = parse_iflist2(&buf)
                .into_iter()
                .find(|c| c.index == *index)?;
            if c.name != *name {
                return None;
            }
            out.push(c);
        }
        Some(out)
    }

    fn read(&mut self) -> Result<Vec<IfCounters>, String> {
        let rescan = should_rescan(self.tracked.is_empty(), self.samples, self.idle);
        self.samples = self.samples.wrapping_add(1);
        if !rescan && let Some(v) = self.read_tracked() {
            return Ok(v);
        }
        let buf = sysctl::iflist2().ok_or("sysctl NET_RT_IFLIST2 失败")?;
        let all = parse_iflist2(&buf);
        if all.is_empty() {
            return Err("NET_RT_IFLIST2 没有接口".into());
        }
        self.tracked = tracked(&all);
        Ok(all)
    }

    /// Ok(None) 表示这次只建立了基线。
    pub fn sample(&mut self) -> Result<Option<NetSnap>, String> {
        let cur = self.read()?;
        let now = Instant::now();
        let map: HashMap<String, (u64, u64)> = cur
            .iter()
            .filter(|c| included(&c.name))
            .map(|c| (c.name.clone(), (c.rx, c.tx)))
            .collect();
        let prev = self.prev.replace((now, map));
        let Some((t0, prev_map)) = prev else {
            return Ok(None);
        };
        let dt = now.duration_since(t0).as_secs_f64();
        if dt < 0.05 {
            return Ok(None);
        }
        let (rx, tx) = delta(&prev_map, &cur);
        self.idle = if rx == 0 && tx == 0 {
            self.idle.saturating_add(1)
        } else {
            0
        };
        let mut interfaces: Vec<String> = cur
            .iter()
            .filter(|c| included(&c.name) && (c.rx > 0 || c.tx > 0))
            .map(|c| c.name.clone())
            .collect();
        interfaces.sort();
        interfaces.dedup();
        Ok(Some(NetSnap {
            rx_rate: rx as f64 / dt,
            tx_rate: tx as f64 / dt,
            interfaces,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rescans_early_when_tracked_interfaces_go_silent() {
        assert!(should_rescan(true, 7, 0), "还没有跟踪的接口");
        assert!(should_rescan(false, 30, 0), "定期重扫");
        assert!(!should_rescan(false, 7, 0), "有流量：只读跟踪中的接口");
        // 流量停了：下一轮立刻重扫，之后每 5 轮一次，不是每轮都扫。
        assert!(should_rescan(false, 7, 1));
        let n = (1..=20).filter(|i| should_rescan(false, 7, *i)).count();
        assert_eq!(n, 4);
    }

    fn msg(name: &str, rx: u64, tx: u64) -> Vec<u8> {
        let sdl_len = 8 + name.len().max(12);
        let len = HDR_LEN + sdl_len;
        let mut m = vec![0u8; len];
        m[0..2].copy_from_slice(&(len as u16).to_ne_bytes());
        m[2] = 5; // RTM_VERSION
        m[3] = libc::RTM_IFINFO2 as u8;
        m[OFF_INDEX..OFF_INDEX + 2].copy_from_slice(&(name.len() as u16).to_ne_bytes());
        m[OFF_IBYTES..OFF_IBYTES + 8].copy_from_slice(&rx.to_ne_bytes());
        m[OFF_OBYTES..OFF_OBYTES + 8].copy_from_slice(&tx.to_ne_bytes());
        let sdl = &mut m[HDR_LEN..];
        sdl[0] = sdl_len as u8;
        sdl[1] = libc::AF_LINK as u8;
        sdl[5] = name.len() as u8;
        sdl[8..8 + name.len()].copy_from_slice(name.as_bytes());
        m
    }

    #[test]
    fn layout_matches_kernel_headers() {
        // if_msghdr2 按 4 字节打包：数据区在第 32 字节，ibytes/obytes 在其后 64/72 字节。
        assert_eq!(OFF_DATA, 32);
        assert_eq!(OFF_IBYTES, 96);
        assert_eq!(OFF_OBYTES, 104);
    }

    #[test]
    fn parses_messages_and_skips_others() {
        let mut buf = msg("en0", 1000, 2000);
        // 一条其他类型的消息（RTM_NEWADDR）应被跳过。
        let mut other = vec![0u8; 20];
        other[0..2].copy_from_slice(&20u16.to_ne_bytes());
        other[3] = libc::RTM_NEWADDR as u8;
        buf.extend(other);
        buf.extend(msg("utun3", 5, 6));
        let v = parse_iflist2(&buf);
        assert_eq!(
            v,
            vec![
                IfCounters {
                    name: "en0".into(),
                    index: 3,
                    rx: 1000,
                    tx: 2000
                },
                IfCounters {
                    name: "utun3".into(),
                    index: 5,
                    rx: 5,
                    tx: 6
                }
            ]
        );
    }

    #[test]
    fn truncated_buffer_is_safe() {
        let buf = msg("en0", 1, 2);
        assert!(parse_iflist2(&buf[..buf.len() - 1]).is_empty());
        assert!(parse_iflist2(&[]).is_empty());
        assert!(parse_iflist2(&[0, 0, 0, 0]).is_empty());
    }

    #[test]
    fn delta_counts_only_en_and_skips_resets() {
        let prev: HashMap<String, (u64, u64)> = [
            ("en0".to_string(), (100, 100)),
            ("en1".to_string(), (500, 500)),
        ]
        .into();
        let cur = vec![
            IfCounters {
                name: "en0".into(),
                index: 11,
                rx: 1100,
                tx: 300,
            },
            IfCounters {
                name: "en1".into(),
                index: 8,
                rx: 10,
                tx: 10,
            }, // 重置
            IfCounters {
                name: "en5".into(),
                index: 12,
                rx: 9999,
                tx: 9999,
            }, // 新接口
            IfCounters {
                name: "utun0".into(),
                index: 20,
                rx: 1 << 40,
                tx: 1 << 40,
            },
        ];
        assert_eq!(delta(&prev, &cur), (1000, 200));
    }

    #[test]
    fn tracks_only_active_en_interfaces() {
        let all = vec![
            IfCounters {
                name: "en0".into(),
                index: 11,
                rx: 5,
                tx: 0,
            },
            IfCounters {
                name: "en1".into(),
                index: 8,
                rx: 0,
                tx: 0,
            },
            IfCounters {
                name: "utun0".into(),
                index: 20,
                rx: 9,
                tx: 9,
            },
            IfCounters {
                name: "en4".into(),
                index: 7,
                rx: 0,
                tx: 1,
            },
        ];
        assert_eq!(
            tracked(&all),
            vec![("en0".to_string(), 11), ("en4".to_string(), 7)]
        );
    }

    #[test]
    fn counters_above_u32_are_kept() {
        let prev: HashMap<String, (u64, u64)> = [("en0".to_string(), (u32::MAX as u64, 0))].into();
        let cur = vec![IfCounters {
            name: "en0".into(),
            index: 1,
            rx: u32::MAX as u64 + 10,
            tx: 0,
        }];
        assert_eq!(delta(&prev, &cur), (10, 0));
    }

    #[test]
    #[ignore = "需要真机"]
    fn real_has_en0() {
        let buf = sysctl::iflist2().unwrap_or_default();
        let all = parse_iflist2(&buf);
        let en0 = all.iter().find(|c| c.name == "en0");
        assert!(en0.is_some());
        // 按序号单独取，结果与全量里的同一接口一致。
        if let Some(e) = en0 {
            let one = sysctl::iflist2_for(e.index)
                .map(|b| parse_iflist2(&b))
                .unwrap_or_default();
            assert!(
                one.iter()
                    .any(|c| c.name == "en0" && c.index == e.index && c.rx >= e.rx)
            );
        }
    }
}
