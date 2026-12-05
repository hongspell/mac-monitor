//! sysctlbyname 的安全封装。

use std::ffi::{CString, c_void};

fn raw(name: &str) -> Option<Vec<u8>> {
    let c = CString::new(name).ok()?;
    let mut len: usize = 0;
    // SAFETY: 先取长度。
    if unsafe {
        libc::sysctlbyname(
            c.as_ptr(),
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    let mut buf = vec![0u8; len];
    // SAFETY: buf 长度为 len。
    if unsafe {
        libc::sysctlbyname(
            c.as_ptr(),
            buf.as_mut_ptr().cast::<c_void>(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    } != 0
    {
        return None;
    }
    buf.truncate(len);
    Some(buf)
}

pub fn string(name: &str) -> Option<String> {
    let b = raw(name)?;
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    Some(String::from_utf8_lossy(&b[..end]).into_owned())
}

/// 整数类 sysctl，按返回长度解释（4 或 8 字节，本机小端）。
pub fn int(name: &str) -> Option<i64> {
    let b = raw(name)?;
    match b.len() {
        4 => Some(i32::from_ne_bytes(b[..4].try_into().ok()?) as i64),
        8 => Some(i64::from_ne_bytes(b[..8].try_into().ok()?)),
        _ => None,
    }
}

/// 按 MIB 读取（NET_RT_IFLIST2 这类没有名字的节点）。
pub fn raw_mib(mib: &[libc::c_int]) -> Option<Vec<u8>> {
    let mut mib = mib.to_vec();
    let mut len: usize = 0;
    // SAFETY: 先取长度。
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    // 两次调用之间接口可能增加，多留一些余量。
    len += len / 8 + 256;
    let mut buf = vec![0u8; len];
    // SAFETY: buf 长度为 len。
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast::<c_void>(),
            &mut len,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    buf.truncate(len);
    Some(buf)
}

/// 接口列表（含 64 位计数），交给 sampler::network 解析。
pub fn iflist2() -> Option<Vec<u8>> {
    raw_mib(&[libc::CTL_NET, libc::PF_ROUTE, 0, 0, libc::NET_RT_IFLIST2, 0])
}

/// 只取一个接口（按序号）。
pub fn iflist2_for(index: u16) -> Option<Vec<u8>> {
    raw_mib(&[
        libc::CTL_NET,
        libc::PF_ROUTE,
        0,
        0,
        libc::NET_RT_IFLIST2,
        libc::c_int::from(index),
    ])
}

/// 开机时刻（kern.boottime，Unix 秒）。返回的是 struct timeval，前 8 字节是秒。
pub fn boot_time() -> Option<i64> {
    let b = raw("kern.boottime")?;
    let secs = i64::from_ne_bytes(b.get(..8)?.try_into().ok()?);
    (secs > 0).then_some(secs)
}

/// 已开机多少秒（含睡眠时间，和 `uptime` 命令一致）。时钟被调到开机时刻之前时返回 None。
pub fn uptime_secs() -> Option<u64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    now.checked_sub(u64::try_from(boot_time()?).ok()?)
}

/// vm.swapusage 原始字节（struct xsw_usage）。
pub fn bytes(name: &str) -> Option<Vec<u8>> {
    raw(name)
}
