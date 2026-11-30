//! 用户态系统调用封装。
//!
//! 内核 ABI：
//!   rax = sysno, rdi = a0, rsi = a1, rdx = a2, 返回值在 rax
//!
//! `syscall` 会破坏 rcx / r11（返回地址和 RFLAGS），必须声明为 clobber。

#![allow(dead_code)]

pub const STDIN: u64 = 0;
pub const STDOUT: u64 = 1;
pub const STDERR: u64 = 2;

pub const SYS_EXIT: u64 = 0;
pub const SYS_WRITE: u64 = 1;
pub const SYS_READ: u64 = 2;

#[inline(always)]
pub unsafe fn syscall3(n: u64, a0: u64, a1: u64, a2: u64) -> u64 {
    let ret: u64;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") n => ret,
            inlateout("rdi") a0 => _,
            inlateout("rsi") a1 => _,
            inlateout("rdx") a2 => _,
            // syscall 本身破坏 rcx/r11，内核分发器还会用掉 r8/r9/r10
            lateout("rcx") _,
            lateout("r8") _,
            lateout("r9") _,
            lateout("r10") _,
            lateout("r11") _,
        );
    }
    ret
}

/// write(fd, buf) -> 写入字节数，失败返回 u64::MAX
pub fn write(fd: u64, buf: &[u8]) -> u64 {
    unsafe { syscall3(SYS_WRITE, fd, buf.as_ptr() as u64, buf.len() as u64) }
}

/// read(fd, buf) -> 读到的字节数，失败返回 u64::MAX
pub fn read(fd: u64, buf: &mut [u8]) -> u64 {
    unsafe { syscall3(SYS_READ, fd, buf.as_mut_ptr() as u64, buf.len() as u64) }
}

pub fn exit() -> ! {
    unsafe { syscall3(SYS_EXIT, 0, 0, 0) };
    loop {
        core::hint::spin_loop();
    }
}
