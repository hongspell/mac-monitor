//! IOHID 事件系统的温度传感器（未公开接口）。

use std::ffi::c_void;
use std::ptr::NonNull;
use std::time::Instant;

use objc2_core_foundation::{CFArray, CFNumber, CFRetained, CFString, CFType};

use super::cf::{cfstr, to_json};

const EVENT_TYPE_TEMPERATURE: i64 = 15;
const FIELD_TEMPERATURE: i32 = 15 << 16;
const USAGE_PAGE_VENDOR: i32 = 0xff00;
const USAGE_TEMPERATURE: i32 = 5;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOHIDEventSystemClientCreate(alloc: *const c_void) -> *mut c_void;
    fn IOHIDEventSystemClientSetMatching(client: *mut c_void, matching: *const c_void) -> i32;
    fn IOHIDEventSystemClientCopyServices(client: *mut c_void) -> *mut c_void;
    fn IOHIDServiceClientCopyProperty(service: *const c_void, key: &CFString) -> *mut c_void;
    fn IOHIDServiceClientCopyEvent(
        service: *const c_void,
        kind: i64,
        options: i32,
        timestamp: i64,
    ) -> *mut c_void;
    fn IOHIDEventGetFloatValue(event: *const c_void, field: i32) -> f64;
}

/// 取得 +1 引用的 CF 对象；NULL 返回 None。
fn adopt(p: *mut c_void) -> Option<CFRetained<CFType>> {
    // SAFETY: 调用方保证 p 是 Create/Copy 规则返回的 CF 对象。
    NonNull::new(p.cast()).map(|p| unsafe { CFRetained::from_raw(p) })
}

pub struct HidSensor {
    pub name: String,
    pub location_id: Option<serde_json::Value>,
    pub value: Option<f64>,
    pub read_us: u128,
}

pub struct HidScan {
    pub sensors: Vec<HidSensor>,
    pub services: usize,
}

/// 列出全部温度服务并各读一次。
pub fn scan_temperatures() -> Result<HidScan, String> {
    // SAFETY: 传入默认分配器；返回 +1 或 NULL。
    let client = adopt(unsafe { IOHIDEventSystemClientCreate(std::ptr::null()) })
        .ok_or("IOHIDEventSystemClientCreate 返回 NULL")?;
    let client_ptr = CFRetained::as_ptr(&client).as_ptr().cast::<c_void>();

    let page = CFNumber::new_i32(USAGE_PAGE_VENDOR);
    let usage = CFNumber::new_i32(USAGE_TEMPERATURE);
    let k1 = cfstr("PrimaryUsagePage");
    let k2 = cfstr("PrimaryUsage");
    let matching = objc2_core_foundation::CFDictionary::<CFString, CFNumber>::from_slices(
        &[&*k1, &*k2],
        &[&*page, &*usage],
    );
    // SAFETY: client 与 matching 都有效。
    unsafe {
        IOHIDEventSystemClientSetMatching(
            client_ptr,
            CFRetained::as_ptr(&matching).as_ptr().cast::<c_void>(),
        )
    };

    // SAFETY: Copy 规则。
    let services = adopt(unsafe { IOHIDEventSystemClientCopyServices(client_ptr) })
        .ok_or("IOHIDEventSystemClientCopyServices 返回 NULL")?;
    let services = services
        .downcast::<CFArray>()
        .map_err(|_| "服务列表不是 CFArray".to_string())?;
    // SAFETY: 元素都是 IOHIDServiceClient（CFType）。
    let services: &CFArray<CFType> = unsafe { services.cast_unchecked() };

    let product = cfstr("Product");
    let location = cfstr("LocationID");
    let mut out = Vec::new();
    for svc in services.iter() {
        let sp = CFRetained::as_ptr(&svc).as_ptr().cast::<c_void>();
        // SAFETY: sp 是有效的服务对象；Copy 规则。
        let name = adopt(unsafe { IOHIDServiceClientCopyProperty(sp, &product) })
            .and_then(|v| v.downcast_ref::<CFString>().map(|s| s.to_string()))
            .unwrap_or_else(|| "<无名称>".into());
        // SAFETY: 同上。
        let location_id = adopt(unsafe { IOHIDServiceClientCopyProperty(sp, &location) })
            .map(|v| to_json(&v));
        let t0 = Instant::now();
        // SAFETY: Copy 规则；可能返回 NULL。
        let event = adopt(unsafe { IOHIDServiceClientCopyEvent(sp, EVENT_TYPE_TEMPERATURE, 0, 0) });
        let value = event.map(|e| {
            // SAFETY: e 是有效的温度事件。
            unsafe {
                IOHIDEventGetFloatValue(
                    CFRetained::as_ptr(&e).as_ptr().cast::<c_void>(),
                    FIELD_TEMPERATURE,
                )
            }
        });
        let read_us = t0.elapsed().as_micros();
        out.push(HidSensor { name, location_id, value, read_us });
    }
    Ok(HidScan { services: out.len(), sensors: out })
}
