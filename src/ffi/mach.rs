//! mach 主机统计：每核 CPU tick、虚拟内存统计、负载。

use std::sync::OnceLock;

/// 每核四种状态的累计 tick：user、system、idle、nice。
pub type CoreTicks = [u32; 4];

// libc 里这两个封装已标记弃用（建议换 mach2 crate），直接声明，不加依赖。
unsafe extern "C" {
    fn mach_host_self() -> libc::mach_port_t;
    static mach_task_self_: libc::mach_port_t;
}

/// mach_host_self() 每次调用都会多一个 send right 引用，只取一次，进程内共用。
fn host() -> libc::mach_port_t {
    static HOST: OnceLock<libc::mach_port_t> = OnceLock::new();
    // SAFETY: 无参数，总是返回当前主机端口。
    *HOST.get_or_init(|| unsafe { mach_host_self() })
}

fn task_self() -> libc::mach_port_t {
    // SAFETY: 读取进程常量。
    unsafe { mach_task_self_ }
}

/// host_processor_info 返回的数组由内核分配在本进程地址空间，必须 vm_deallocate。
struct VmArray {
    addr: libc::vm_address_t,
    size: libc::vm_size_t,
}

impl Drop for VmArray {
    fn drop(&mut self) {
        if self.addr != 0 {
            // SAFETY: 这块内存由内核分配给我们，只释放一次。
            unsafe { libc::vm_deallocate(task_self(), self.addr, self.size) };
        }
    }
}

/// 每个逻辑核的累计 tick，按 CPU 编号排序（与 IORegistry 的 logical-cpu-id 对应）。
pub fn cpu_ticks() -> Option<Vec<CoreTicks>> {
    let mut ncpu: libc::natural_t = 0;
    let mut info: libc::processor_info_array_t = std::ptr::null_mut();
    let mut count: libc::mach_msg_type_number_t = 0;
    // SAFETY: 输出指针均有效。
    let kr = unsafe {
        libc::host_processor_info(
            host(),
            libc::PROCESSOR_CPU_LOAD_INFO,
            &mut ncpu,
            &mut info,
            &mut count,
        )
    };
    if kr != libc::KERN_SUCCESS || info.is_null() {
        return None;
    }
    let guard = VmArray {
        addr: info as libc::vm_address_t,
        size: count as usize * std::mem::size_of::<libc::integer_t>(),
    };
    let n = ncpu as usize;
    if (count as usize) < n * 4 {
        return None;
    }
    // SAFETY: 内核保证数组有 count 个 integer_t，且至少 ncpu*4 个。
    let raw = unsafe { std::slice::from_raw_parts(info as *const i32, count as usize) };
    let out = (0..n)
        .map(|i| {
            let b = i * 4;
            [
                raw[b] as u32,
                raw[b + 1] as u32,
                raw[b + 2] as u32,
                raw[b + 3] as u32,
            ]
        })
        .collect();
    drop(guard);
    Some(out)
}

/// 虚拟内存统计里用得到的字段，单位：页。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct VmPages {
    pub free: u64,
    pub active: u64,
    pub inactive: u64,
    pub speculative: u64,
    pub wired: u64,
    pub purgeable: u64,
    pub external: u64,
    pub internal: u64,
    pub compressor: u64,
}

pub fn vm_pages() -> Option<VmPages> {
    // SAFETY: 全零是 vm_statistics64 的合法值（纯整数字段）。
    let mut s: libc::vm_statistics64 = unsafe { std::mem::zeroed() };
    let mut count = libc::HOST_VM_INFO64_COUNT;
    // SAFETY: 缓冲区大小与 count 一致；内核按 count 截断。
    let kr = unsafe {
        libc::host_statistics64(
            host(),
            libc::HOST_VM_INFO64,
            (&mut s as *mut libc::vm_statistics64).cast::<libc::integer_t>(),
            &mut count,
        )
    };
    if kr != libc::KERN_SUCCESS {
        return None;
    }
    Some(VmPages {
        free: s.free_count as u64,
        active: s.active_count as u64,
        inactive: s.inactive_count as u64,
        speculative: s.speculative_count as u64,
        wired: s.wire_count as u64,
        purgeable: s.purgeable_count as u64,
        external: s.external_page_count as u64,
        internal: s.internal_page_count as u64,
        compressor: s.compressor_page_count as u64,
    })
}

/// 1、5、15 分钟平均负载。
pub fn load_average() -> Option<[f64; 3]> {
    let mut v = [0f64; 3];
    // SAFETY: 缓冲区 3 个 double。
    let n = unsafe { libc::getloadavg(v.as_mut_ptr(), 3) };
    (n == 3).then_some(v)
}
