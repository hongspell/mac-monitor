//! sysctlbyname 的安全封装。

use std::ffi::{CString, c_void};

fn raw(name: &str) -> Option<Vec<u8>> {
    let c = CString::new(name).ok()?;
    let mut len: usize = 0;
    // SAFETY: 先取长度。
    if unsafe { libc::sysctlbyname(c.as_ptr(), std::ptr::null_mut(), &mut len, std::ptr::null_mut(), 0) } != 0 {
        return None;
    }
    let mut buf = vec![0u8; len];
    // SAFETY: buf 长度为 len。
    if unsafe {
        libc::sysctlbyname(c.as_ptr(), buf.as_mut_ptr().cast::<c_void>(), &mut len, std::ptr::null_mut(), 0)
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
