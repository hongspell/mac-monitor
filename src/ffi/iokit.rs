//! IOKit 注册表和服务的 RAII 封装。

use std::ffi::{CStr, CString, c_char, c_void};
use std::ptr::NonNull;

use objc2_core_foundation::{CFDictionary, CFRetained, CFString, CFType};

#[allow(non_camel_case_types)]
pub type io_object_t = u32;
#[allow(non_camel_case_types)]
pub type io_connect_t = u32;
#[allow(non_camel_case_types)]
type kern_return_t = i32;

/// kIOMainPortDefault 等于 MACH_PORT_NULL。
const MAIN_PORT_DEFAULT: u32 = 0;

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingServices(
        main: u32,
        matching: *mut c_void,
        it: *mut io_object_t,
    ) -> kern_return_t;
    fn IOIteratorNext(it: io_object_t) -> io_object_t;
    fn IOObjectRelease(obj: io_object_t) -> kern_return_t;
    fn IOObjectGetClass(obj: io_object_t, name: *mut c_char) -> kern_return_t;
    fn IORegistryEntryGetName(obj: io_object_t, name: *mut c_char) -> kern_return_t;
    fn IORegistryEntryFromPath(main: u32, path: *const c_char) -> io_object_t;
    fn IORegistryEntryGetChildIterator(
        obj: io_object_t,
        plane: *const c_char,
        it: *mut io_object_t,
    ) -> kern_return_t;
    fn IORegistryEntryCreateCFProperties(
        obj: io_object_t,
        props: *mut *mut c_void,
        alloc: *const c_void,
        options: u32,
    ) -> kern_return_t;
    fn IORegistryEntryCreateCFProperty(
        obj: io_object_t,
        key: &CFString,
        alloc: *const c_void,
        options: u32,
    ) -> *mut c_void;
    pub(super) fn IOServiceOpen(
        service: io_object_t,
        task: u32,
        kind: u32,
        connect: *mut io_connect_t,
    ) -> kern_return_t;
    pub(super) fn IOServiceClose(connect: io_connect_t) -> kern_return_t;
    pub(super) fn IOConnectCallStructMethod(
        connect: io_connect_t,
        selector: u32,
        input: *const c_void,
        input_size: usize,
        output: *mut c_void,
        output_size: *mut usize,
    ) -> kern_return_t;
}

unsafe extern "C" {
    // mach_task_self() 宏背后的全局变量；libc 的封装函数已标记弃用。
    static mach_task_self_: u32;
}

/// 持有一个 io_object_t，离开作用域时 IOObjectRelease。
pub struct IoObject(io_object_t);

impl Drop for IoObject {
    fn drop(&mut self) {
        if self.0 != 0 {
            // SAFETY: 我们拥有这个引用。
            unsafe { IOObjectRelease(self.0) };
        }
    }
}

/// io_name_t 是 128 字节。
fn read_name(f: impl FnOnce(*mut c_char) -> kern_return_t) -> Option<String> {
    let mut buf = [0 as c_char; 128];
    if f(buf.as_mut_ptr()) != 0 {
        return None;
    }
    // SAFETY: 成功时系统写入以 NUL 结尾的字符串。
    Some(
        unsafe { CStr::from_ptr(buf.as_ptr()) }
            .to_string_lossy()
            .into_owned(),
    )
}

impl IoObject {
    pub(super) fn raw(&self) -> io_object_t {
        self.0
    }

    pub fn name(&self) -> Option<String> {
        // SAFETY: 缓冲区 128 字节，符合 io_name_t。
        read_name(|p| unsafe { IORegistryEntryGetName(self.0, p) })
    }

    pub fn class(&self) -> Option<String> {
        // SAFETY: 同上。
        read_name(|p| unsafe { IOObjectGetClass(self.0, p) })
    }

    /// 全部属性，Create 规则，返回值由 CFRetained 负责释放。
    pub fn properties(&self) -> Option<CFRetained<CFDictionary>> {
        let mut out: *mut c_void = std::ptr::null_mut();
        // SAFETY: out 是有效的输出指针。
        let kr =
            unsafe { IORegistryEntryCreateCFProperties(self.0, &mut out, std::ptr::null(), 0) };
        if kr != 0 {
            return None;
        }
        // SAFETY: 成功时返回一个 +1 的 CFDictionary。
        NonNull::new(out.cast()).map(|p| unsafe { CFRetained::from_raw(p) })
    }

    pub fn property(&self, key: &str) -> Option<CFRetained<CFType>> {
        let k = CFString::from_str(key);
        // SAFETY: Create 规则，返回 +1 或 NULL。
        let p = unsafe { IORegistryEntryCreateCFProperty(self.0, &k, std::ptr::null(), 0) };
        NonNull::new(p.cast()).map(|p| unsafe { CFRetained::from_raw(p) })
    }

    /// CFDictionary 属性。
    pub fn property_dict(&self, key: &str) -> Option<CFRetained<CFDictionary>> {
        self.property(key)?.downcast::<CFDictionary>().ok()
    }

    /// CFData 属性的字节。
    pub fn property_bytes(&self, key: &str) -> Option<Vec<u8>> {
        let v = self.property(key)?;
        v.downcast_ref::<objc2_core_foundation::CFData>()
            .map(|d| d.to_vec())
    }

    /// CFNumber 属性（整数）。
    pub fn property_i64(&self, key: &str) -> Option<i64> {
        let v = self.property(key)?;
        v.downcast_ref::<objc2_core_foundation::CFNumber>()
            .and_then(|n| n.as_i64())
    }

    pub fn children(&self, plane: &str) -> Vec<IoObject> {
        let Ok(plane) = CString::new(plane) else {
            return Vec::new();
        };
        let mut it: io_object_t = 0;
        // SAFETY: it 是有效的输出指针。
        if unsafe { IORegistryEntryGetChildIterator(self.0, plane.as_ptr(), &mut it) } != 0 {
            return Vec::new();
        }
        drain(IoObject(it))
    }
}

fn drain(it: IoObject) -> Vec<IoObject> {
    let mut out = Vec::new();
    loop {
        // SAFETY: it 是有效的迭代器；返回的对象是 +1。
        let o = unsafe { IOIteratorNext(it.0) };
        if o == 0 {
            break;
        }
        out.push(IoObject(o));
    }
    out
}

/// 按类名匹配所有服务。
pub fn matching_services(class: &str) -> Vec<IoObject> {
    let Ok(c) = CString::new(class) else {
        return Vec::new();
    };
    // SAFETY: 返回的字典会被 IOServiceGetMatchingServices 消费掉一个引用。
    let matching = unsafe { IOServiceMatching(c.as_ptr()) };
    if matching.is_null() {
        return Vec::new();
    }
    let mut it: io_object_t = 0;
    // SAFETY: matching 的所有权交给系统。
    if unsafe { IOServiceGetMatchingServices(MAIN_PORT_DEFAULT, matching, &mut it) } != 0 {
        return Vec::new();
    }
    drain(IoObject(it))
}

/// 例如 "IODeviceTree:/cpus"。
pub fn entry_from_path(path: &str) -> Option<IoObject> {
    let c = CString::new(path).ok()?;
    // SAFETY: 返回 +1 或 0。
    let o = unsafe { IORegistryEntryFromPath(MAIN_PORT_DEFAULT, c.as_ptr()) };
    (o != 0).then_some(IoObject(o))
}

/// 持有一个用户客户端连接，离开作用域时 IOServiceClose。
pub struct IoConnect(pub(super) io_connect_t);

impl Drop for IoConnect {
    fn drop(&mut self) {
        // SAFETY: 我们拥有这个连接。
        unsafe { IOServiceClose(self.0) };
    }
}

impl IoConnect {
    pub fn open(service: &IoObject, kind: u32) -> Result<IoConnect, i32> {
        let mut conn: io_connect_t = 0;
        // SAFETY: mach_task_self 总是有效；conn 是输出指针。
        let kr = unsafe { IOServiceOpen(service.raw(), mach_task_self_, kind, &mut conn) };
        if kr == 0 {
            Ok(IoConnect(conn))
        } else {
            Err(kr)
        }
    }
}
