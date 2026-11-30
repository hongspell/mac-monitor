//! IOPowerSources（公开接口）。

use std::ffi::c_void;
use std::ptr::NonNull;

use objc2_core_foundation::{CFArray, CFDictionary, CFRetained, CFType};

use super::cf::dict_to_json;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOPSCopyPowerSourcesInfo() -> *mut c_void;
    fn IOPSCopyPowerSourcesList(blob: *const c_void) -> *mut c_void;
    fn IOPSGetPowerSourceDescription(blob: *const c_void, ps: *const c_void) -> *const c_void;
}

/// 每个电源一份描述字典。
pub fn power_sources() -> Vec<serde_json::Value> {
    // SAFETY: Copy 规则。
    let Some(blob) = NonNull::new(unsafe { IOPSCopyPowerSourcesInfo() }.cast::<CFType>())
        .map(|p| unsafe { CFRetained::from_raw(p) })
    else {
        return Vec::new();
    };
    let bp = CFRetained::as_ptr(&blob).as_ptr().cast::<c_void>();
    // SAFETY: Copy 规则。
    let Some(list) = NonNull::new(unsafe { IOPSCopyPowerSourcesList(bp) }.cast::<CFArray>())
        .map(|p| unsafe { CFRetained::from_raw(p) })
    else {
        return Vec::new();
    };
    // SAFETY: 元素是 CFType。
    let list: &CFArray<CFType> = unsafe { list.cast_unchecked() };
    list.iter()
        .filter_map(|ps| {
            let pp = CFRetained::as_ptr(&ps).as_ptr().cast::<c_void>();
            // SAFETY: Get 规则，不持有；在 blob 存活期间有效。
            let d = unsafe { IOPSGetPowerSourceDescription(bp, pp) };
            let d = NonNull::new(d as *mut CFDictionary)?;
            // SAFETY: 引用在 blob 存活期内有效。
            Some(dict_to_json(unsafe { d.as_ref() }))
        })
        .collect()
}
