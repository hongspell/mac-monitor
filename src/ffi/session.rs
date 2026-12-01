//! 登录会话状态（CoreGraphics 公开接口）：启动时判断是否已锁屏。
//! 锁屏/解锁之后靠分布式通知 com.apple.screenIsLocked/Unlocked 跟踪，这里只补启动那一刻。

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_core_foundation::{CFDictionary, CFRetained};

use super::cf::dict_bool;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGSessionCopyCurrentDictionary() -> *mut c_void;
}

/// 当前会话是否锁屏。拿不到会话信息时按未锁处理。
pub fn screen_locked() -> bool {
    // SAFETY: Copy 规则，返回 +1 或 NULL。
    let Some(d) = NonNull::new(unsafe { CGSessionCopyCurrentDictionary() }.cast::<CFDictionary>())
        .map(|p| unsafe { CFRetained::from_raw(p) })
    else {
        return false;
    };
    dict_bool(&d, "CGSSessionScreenIsLocked").unwrap_or(false)
}
