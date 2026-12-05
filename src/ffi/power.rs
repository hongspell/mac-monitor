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
    fn IOPMAssertionCreateWithName(
        kind: *const c_void,
        level: u32,
        name: *const c_void,
        id: *mut u32,
    ) -> i32;
    fn IOPMAssertionRelease(id: u32) -> i32;
}

/// “不让显示器因为闲置而熄灭”的电源断言（公开接口，和 `caffeinate -d` 同一种）。
/// 只在本进程存活期间有效：Drop 时释放，进程退出（包括崩溃）时系统自动收回，不留任何持久改动（D-058）。
/// 不阻止合盖睡眠，也不阻止用户手动锁屏。
pub struct DisplayAwake(u32);

impl DisplayAwake {
    /// `reason` 会显示在 `pmset -g assertions` 里。
    pub fn hold(reason: &str) -> Option<DisplayAwake> {
        let kind = super::cf::cfstr("PreventUserIdleDisplaySleep");
        let name = super::cf::cfstr(reason);
        let mut id: u32 = 0;
        // SAFETY: 两个 CFString 在调用期间存活；id 指向栈上的 u32。255 = kIOPMAssertionLevelOn。
        let rc = unsafe {
            IOPMAssertionCreateWithName(
                CFRetained::as_ptr(&kind).as_ptr().cast::<c_void>(),
                255,
                CFRetained::as_ptr(&name).as_ptr().cast::<c_void>(),
                &mut id,
            )
        };
        (rc == 0).then_some(DisplayAwake(id))
    }
}

impl Drop for DisplayAwake {
    fn drop(&mut self) {
        // SAFETY: id 来自成功的 IOPMAssertionCreateWithName，只释放一次。
        unsafe { IOPMAssertionRelease(self.0) };
    }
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

/// IOPS 给出的内置电池状态（运行期用，类型化读取）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct PsInfo {
    pub current: Option<i64>,
    pub max: Option<i64>,
    pub charging: Option<bool>,
    pub charged: Option<bool>,
    /// "AC Power" / "Battery Power"
    pub source_state: Option<String>,
    /// 分钟；-1 表示系统还在估算。
    pub time_to_empty: Option<i64>,
    pub time_to_full: Option<i64>,
}

/// 找到 Type = InternalBattery 的电源；没有电池（台式机）返回 None。
pub fn internal_battery() -> Option<PsInfo> {
    use super::cf::{dict_bool, dict_i64, dict_string};
    // SAFETY: Copy 规则。
    let blob = NonNull::new(unsafe { IOPSCopyPowerSourcesInfo() }.cast::<CFType>())
        .map(|p| unsafe { CFRetained::from_raw(p) })?;
    let bp = CFRetained::as_ptr(&blob).as_ptr().cast::<c_void>();
    // SAFETY: Copy 规则。
    let list = NonNull::new(unsafe { IOPSCopyPowerSourcesList(bp) }.cast::<CFArray>())
        .map(|p| unsafe { CFRetained::from_raw(p) })?;
    // SAFETY: 元素是 CFType。
    let list: &CFArray<CFType> = unsafe { list.cast_unchecked() };
    list.iter().find_map(|ps| {
        let pp = CFRetained::as_ptr(&ps).as_ptr().cast::<c_void>();
        // SAFETY: Get 规则，不持有；在 blob 存活期间有效。
        let d =
            NonNull::new(unsafe { IOPSGetPowerSourceDescription(bp, pp) } as *mut CFDictionary)?;
        // SAFETY: 引用在 blob 存活期内有效，闭包结束前 blob 一直存活。
        let d = unsafe { d.as_ref() };
        if dict_string(d, "Type").as_deref() != Some("InternalBattery") {
            return None;
        }
        Some(PsInfo {
            current: dict_i64(d, "Current Capacity"),
            max: dict_i64(d, "Max Capacity"),
            charging: dict_bool(d, "Is Charging"),
            charged: dict_bool(d, "Is Charged"),
            source_state: dict_string(d, "Power Source State"),
            time_to_empty: dict_i64(d, "Time to Empty"),
            time_to_full: dict_i64(d, "Time to Full Charge"),
        })
    })
}
