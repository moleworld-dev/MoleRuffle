//! 运行时内存观测(主要给 iOS):看 app 实际内存足迹 + 距 jetsam 内存墙还剩多少余量。
//! macOS 同样能读取任务用量，只有 iOS 能查询应用可用余量。
//!
//! - [`available_mb`]:`os_proc_available_memory()`——本进程被 jetsam 杀掉前还能再用多少字节。
//!   这是 Apple 官方"距内存墙余量"API,**会自动反映 increased-memory-limit entitlement 抬高后的新上限**,
//!   所以也用它来验证 entitlement 是否真生效(没生效 ≈ 默认 ~3.4GB,生效 ≈ ~9GB)。
//! - [`vm_sample`] 一次系统调用获取同一时刻的多项指标。各项存在重叠，不能相加推断总占用。

/// 同一时刻的任务内存统计，各项单位均为 MiB。
#[derive(Debug, Clone, Copy)]
pub struct VmSample {
    pub footprint: u64,
    pub resident: u64,
    pub internal: u64,
    pub compressed: u64,
    pub reusable: u64,
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
mod imp {
    // 三个符号都由 libSystem 导出,声明即用,无需额外链接指令。
    #[cfg(target_os = "ios")]
    unsafe extern "C" {
        /// 本进程距 per-app 内存上限还剩多少字节(0 = 不可用/不支持)。
        fn os_proc_available_memory() -> usize;
    }
    unsafe extern "C" {
        /// 当前 mach task 端口。C 里 `mach_task_self()` 是读这个全局的宏。
        static mach_task_self_: u32;
        fn task_info(task: u32, flavor: u32, info: *mut i32, count: *mut u32) -> i32;
    }

    const TASK_VM_INFO: u32 = 22;

    /// 镜像 `<mach/task_info.h>` 的 `task_vm_info`,只取到 `phys_footprint` 为止。
    /// `task_info` 按传入的 count 截断填充,所以短结构体也能安全拿到 phys_footprint(它在我们这段的末尾)。
    #[repr(C)]
    #[derive(Default)]
    struct TaskVmInfo {
        virtual_size: u64,
        region_count: i32,
        page_size: i32,
        resident_size: u64,
        resident_size_peak: u64,
        device: u64,
        device_peak: u64,
        internal: u64,
        internal_peak: u64,
        external: u64,
        external_peak: u64,
        reusable: u64,
        reusable_peak: u64,
        purgeable_volatile_pmap: u64,
        purgeable_volatile_resident: u64,
        purgeable_volatile_virtual: u64,
        compressed: u64,
        compressed_peak: u64,
        compressed_lifetime: u64,
        phys_footprint: u64,
    }

    #[cfg(target_os = "ios")]
    pub fn available_mb() -> Option<u64> {
        let b = unsafe { os_proc_available_memory() };
        (b != 0).then(|| b as u64 / (1024 * 1024))
    }

    /// macOS 没有 per-app 内存墙。
    #[cfg(not(target_os = "ios"))]
    pub fn available_mb() -> Option<u64> {
        None
    }

    pub fn vm_sample() -> Option<super::VmSample> {
        let mut info = TaskVmInfo::default();
        let mut count = (core::mem::size_of::<TaskVmInfo>() / core::mem::size_of::<i32>()) as u32;
        let expected = count;
        let kr = unsafe {
            task_info(
                mach_task_self_,
                TASK_VM_INFO,
                &mut info as *mut TaskVmInfo as *mut i32,
                &mut count,
            )
        };
        const MIB: u64 = 1024 * 1024;
        (kr == 0 && count >= expected).then_some(super::VmSample {
            footprint: info.phys_footprint / MIB,
            resident: info.resident_size / MIB,
            internal: info.internal / MIB,
            compressed: info.compressed / MIB,
            reusable: info.reusable / MIB,
        })
    }
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
mod imp {
    pub fn available_mb() -> Option<u64> {
        None
    }
    pub fn vm_sample() -> Option<super::VmSample> {
        None
    }
}

pub use imp::{available_mb, vm_sample};

pub fn footprint_mb() -> Option<u64> {
    vm_sample().map(|sample| sample.footprint)
}

/// 设备总物理内存(MB)。苹果平台用 sysctl，安卓读取内核统计，无法获取时返回 0。
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub fn total_ram_mb() -> u64 {
    use std::os::raw::{c_char, c_int, c_void};
    unsafe extern "C" {
        fn sysctlbyname(
            name: *const c_char,
            oldp: *mut c_void,
            oldlenp: *mut usize,
            newp: *mut c_void,
            newlen: usize,
        ) -> c_int;
    }
    let mut bytes: u64 = 0;
    let mut len = core::mem::size_of::<u64>();
    let name = b"hw.memsize\0".as_ptr() as *const c_char;
    let rc = unsafe {
        sysctlbyname(
            name,
            &mut bytes as *mut u64 as *mut c_void,
            &mut len,
            core::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 || len != core::mem::size_of::<u64>() {
        return 0;
    }
    bytes / (1024 * 1024)
}

#[cfg(any(target_os = "android", test))]
fn meminfo_mb(text: &str) -> Option<u64> {
    let mut fields = text
        .lines()
        .find_map(|line| line.strip_prefix("MemTotal:"))?
        .split_whitespace();
    let kb = fields.next()?.parse::<u64>().ok()?;
    (fields.next()? == "kB").then_some(kb / 1024)
}

#[cfg(target_os = "android")]
pub fn total_ram_mb() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .as_deref()
        .and_then(meminfo_mb)
        .unwrap_or(0)
}

/// 空闲离屏池预算，不含正在使用的纹理。读取失败时采用保守值。
/// 仅移动宿主在引擎读取环境变量后调用，保留显式预算及旧行为回退。
pub fn apply_mobile_pool_budget() {
    let shared = std::env::var("MOLE_MOBILE_POOL").as_deref() != Ok("0");
    ruffle_render::evict::set_shared_pool_budget(shared);
    if std::env::var("MOLE_POOL_BUDGET_MB").is_ok() {
        return;
    }
    let ram = total_ram_mb();
    let budget = if !shared {
        if cfg!(target_os = "android") { 0 } else { 288 }
    } else {
        mobile_budget_mb(ram)
    };
    ruffle_render::evict::set_offscreen_pool_budget_mb(budget);
    tracing::info!("设备内存 {ram} MiB，空闲离屏池预算 {budget} MiB");
}

fn mobile_budget_mb(ram: u64) -> u64 {
    match ram {
        0..=4096 => 96,
        4097..=6144 => 128,
        _ => 288,
    }
}

#[cfg(test)]
mod pool_tests {
    use super::*;

    #[test]
    fn 安卓内存单位和异常输入() {
        assert_eq!(
            meminfo_mb("MemTotal:    3932160 kB\nMemFree: 1 kB"),
            Some(3840)
        );
        assert_eq!(meminfo_mb("MemFree: 10 kB"), None);
        assert_eq!(meminfo_mb("MemTotal: 128 MB"), None);
        assert_eq!(meminfo_mb("MemTotal: -1 kB"), None);
    }

    #[test]
    fn 小内存与未知设备限制空闲纹理() {
        for (ram, mb) in [
            (0, 96),
            (2048, 96),
            (4096, 96),
            (4097, 128),
            (6144, 128),
            (8192, 288),
        ] {
            assert_eq!(mobile_budget_mb(ram), mb);
        }
    }
}

#[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
pub fn total_ram_mb() -> u64 {
    0
}

/// 把 libmalloc 里"已 free 但仍占着物理页"的内存**真正还给系统**。
///
/// 为什么必须显式做:`force_gc` + 清纹理池只是让 Rust 侧 `drop`,`free()` 之后这些页通常还留在
/// libmalloc 的 free list / magazine 里等着复用 —— 它们**仍然计入 `phys_footprint`,也就是仍然
/// 计入 jetsam 的判杀口径**。于是会出现"守卫明明回收了几百 MB,足迹却几乎不降"的现象,
/// 让守卫看起来没用、也真的救不回余量。
///
/// `malloc_zone_pressure_relief(NULL, 0)` 对所有 zone 做一次压力释放(等价系统在内存告警时
/// 对各 zone 做的事),把空闲 span madvise/归还内核。返回值是释放的字节数。
/// 代价:一次遍历 zone 的同步操作(毫秒级),所以只在守卫触发/内存告警这种低频路径调用,
/// 绝不能每帧调。
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub fn relieve_malloc_pressure() -> u64 {
    use std::os::raw::c_void;
    unsafe extern "C" {
        /// `size_t malloc_zone_pressure_relief(malloc_zone_t *zone, size_t goal)`
        /// zone = NULL → 对所有 zone 生效;goal = 0 → 尽可能多地释放。
        fn malloc_zone_pressure_relief(zone: *mut c_void, goal: usize) -> usize;
    }
    // SAFETY: NULL zone + goal 0 是该 API 文档化的"全量释放"用法,无内存所有权转移。
    unsafe { malloc_zone_pressure_relief(core::ptr::null_mut(), 0) as u64 }
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
pub fn relieve_malloc_pressure() -> u64 {
    0
}

/// 所有 malloc zone 当前在用的字节数(MB)。`malloc_zone_statistics(NULL, …)` 汇总全部 zone,
/// 这是分配器报告的逻辑字节数，与物理足迹并非同一口径。
#[cfg(any(target_os = "ios", target_os = "macos"))]
pub fn malloc_in_use_mb() -> u64 {
    use std::os::raw::c_void;
    #[repr(C)]
    #[derive(Default)]
    struct MallocStatistics {
        blocks_in_use: u32,
        size_in_use: usize,
        max_size_in_use: usize,
        size_allocated: usize,
    }
    unsafe extern "C" {
        fn malloc_zone_statistics(zone: *mut c_void, stats: *mut MallocStatistics);
    }
    let mut stats = MallocStatistics::default();
    // SAFETY: NULL zone = 汇总所有 zone;stats 是调用方拥有的输出结构。
    unsafe { malloc_zone_statistics(core::ptr::null_mut(), &mut stats) };
    stats.size_in_use as u64 / (1024 * 1024)
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
pub fn malloc_in_use_mb() -> u64 {
    0
}
