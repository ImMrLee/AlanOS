//! 进程和调度相关系统调用。

use super::user_path;
use crate::{debug_puts, program_elf, sched};

/// exit(code)，不返回
pub(super) fn exit(code: u64) -> u64 {
    debug_puts("USER: exit\r\n");
    sched::exit(code)
}

/// reboot()，不返回
pub(super) fn reboot() -> u64 {
    sched::reboot()
}

/// poweroff()，不返回
pub(super) fn poweroff() -> u64 {
    sched::poweroff()
}

/// spawn(name, len) -> pid，失败 u64::MAX
pub(super) fn spawn(ptr: u64, len: u64) -> u64 {
    let name = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    let elf = match program_elf(name) {
        Some(e) => e,
        None => return u64::MAX,
    };
    sched::spawn(elf).unwrap_or(u64::MAX)
}

/// exec(name, len)：成功不返回，失败 u64::MAX
pub(super) fn exec(ptr: u64, len: u64) -> u64 {
    let name = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    let elf = match program_elf(name) {
        Some(e) => e,
        None => return u64::MAX,
    };
    sched::exec(elf)
}

/// wait(pid) -> 退出码，失败 u64::MAX
pub(super) fn wait(pid: u64) -> u64 {
    sched::wait(pid)
}

/// getpid() -> pid
pub(super) fn getpid() -> u64 {
    sched::current_pid()
}

/// ps()：内核直接把进程表打印到控制台
pub(super) fn ps() -> u64 {
    sched::ps();
    0
}

/// sleep_ticks(n)：睡到当前 tick + n
pub(super) fn sleep_ticks(n: u64) -> u64 {
    let target = sched::ticks().saturating_add(n);
    while sched::ticks() < target {
        unsafe { core::arch::asm!("sti; hlt; cli") };
    }
    0
}

/// ticks() -> 当前定时器 tick
pub(super) fn ticks() -> u64 {
    sched::ticks()
}

/// setarg(path, len)：设置单参数（兼容旧接口）
pub(super) fn set_arg(ptr: u64, len: u64) -> u64 {
    let path = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    if sched::set_arg(path) { 0 } else { u64::MAX }
}

/// getarg(buf, len) -> 参数长度
pub(super) fn get_arg(ptr: u64, len: u64) -> u64 {
    let buf = match super::user_slice(ptr, len) {
        Some(b) => b,
        None => return u64::MAX,
    };
    sched::get_arg(buf) as u64
}

/// setargv(buf, len)：NUL 分隔
pub(super) fn set_argv(ptr: u64, len: u64) -> u64 {
    let args = match user_path(ptr, len) {
        Some(a) => a,
        None => return u64::MAX,
    };
    if sched::set_argv(args) { 0 } else { u64::MAX }
}

/// getargv(buf, len) -> 原始长度
pub(super) fn get_argv(ptr: u64, len: u64) -> u64 {
    let buf = match super::user_slice(ptr, len) {
        Some(b) => b,
        None => return u64::MAX,
    };
    sched::get_argv(buf) as u64
}
