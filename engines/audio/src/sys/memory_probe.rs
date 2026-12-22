//! 本机验收测试专用，读取当前进程的实际驻留内存。

unsafe extern "C" {
    static mach_task_self_: u32;
    fn task_info(task: u32, flavor: u32, info: *mut u32, count: *mut u32) -> i32;
}

pub fn resident_bytes() -> (u64, u64) {
    // SDK mach/task_info.h: MACH_TASK_BASIC_INFO = 20，48 字节，
    // 前三个 u64 分别是虚拟、驻留、最大驻留内存字节数。
    let mut info = [0_u64; 6];
    let mut count = 12_u32;
    // 当前进程的 task port 有效，缓冲区有 12 个 natural_t，调用仅填充该缓冲区。
    let status = unsafe { task_info(mach_task_self_, 20, info.as_mut_ptr().cast(), &mut count) };
    assert_eq!(status, 0);
    assert_eq!(count, 12);
    (info[1], info[2])
}
