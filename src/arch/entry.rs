//! 异常桩、syscall 入口、ring3 切换和 halt。

#![allow(unsafe_op_in_unsafe_fn)]

use crate::{debug_hex, debug_puts, debug_u64, fb_info, fill, sched};

// ---------------- 异常桩 ----------------
//
// 注意：x86_64-unknown-uefi 的 C ABI 是 Win64，第一个参数在 RCX，
// 且调用前必须留出 32 字节 shadow space，否则会覆盖异常栈帧。

core::arch::global_asm!(
    r#"
    .section .text
    .global exc_de
    .macro EXC_NOERR num
        mov rcx, \num
        xor edx, edx
        mov r8, [rsp]
        mov r9, [rsp + 8]
        sub rsp, 0x28
        call exception_handler
        hlt
    .endm
    .macro EXC_ERR num
        mov rcx, \num
        mov rdx, [rsp]
        mov r8, [rsp + 8]
        mov r9, [rsp + 16]
        sub rsp, 0x28
        call exception_handler
        hlt
    .endm

    .global exc_de
    exc_de:
        EXC_NOERR 0
    .global exc_ud
    exc_ud:
        EXC_NOERR 6
    .global exc_df
    exc_df:
        EXC_ERR 8
    .global exc_gp
    exc_gp:
        EXC_ERR 13
    .global exc_pf
    exc_pf:
        EXC_ERR 14

    .global reload_cs
    reload_cs:
        push 0x08
        lea rax, [rip + 1f]
        push rax
        retfq
    1:
        mov ax, 0x10
        mov ds, ax
        mov es, ax
        mov ss, ax
        xor eax, eax
        mov fs, ax
        mov gs, ax
        ret

    .global int80_stub
    int80_stub:
        sub rsp, 0x28
        mov r9, rdx        # a2 first, rdx gets overwritten below
        mov rcx, rax
        mov rdx, rdi
        mov r8, rsi
        call syscall_dispatch
        add rsp, 0x28
        iretq

    .section .bss
    .align 8
    .global user_rsp
user_rsp:
        .quad 0
    .global kernel_rsp
kernel_rsp:
        .quad 0

    .section .text
    .global syscall_entry
syscall_entry:
        mov [rip + user_rsp], rsp
        mov rsp, [rip + kernel_rsp]
        push rcx
        push r11
        sub rsp, 0x20
        mov r9, rdx        # a2 first, rdx gets overwritten below
        mov rcx, rax
        mov rdx, rdi
        mov r8, rsi
        call syscall_dispatch
        add rsp, 0x20
        pop r11
        pop rcx
        mov rsp, [rip + user_rsp]
        sysretq
    "#
);

unsafe extern "C" {
    fn syscall_entry();
    static mut kernel_rsp: u64;
    static mut user_rsp: u64;
}

// ---------------- 异常处理 ----------------

#[unsafe(no_mangle)]
pub extern "efiapi" fn exception_handler(vector: u64, err: u64, rip: u64, cs: u64) -> ! {
    let cr2: u64;
    unsafe { core::arch::asm!("mov {}, cr2", out(reg) cr2) };

    if cs & 3 == 3 {
        // 用户态异常：只结束当前进程，让父进程 wait 拿到退出码
        let pid = sched::current_pid();
        debug_puts("USER fault pid=");
        debug_u64(pid);
        debug_puts(" vec=");
        debug_u64(vector);
        debug_puts(" err=");
        debug_hex(err);
        debug_puts(" rip=");
        debug_hex(rip);
        debug_puts(" cr2=");
        debug_hex(cr2);
        debug_puts("\r\n");
        sched::exit(128 + vector);
    }

    debug_puts("KERNEL EXC vector=");
    debug_u64(vector);
    debug_puts(" err=");
    debug_hex(err);
    debug_puts(" rip=");
    debug_hex(rip);
    debug_puts(" cr2=");
    debug_hex(cr2);
    debug_puts("\r\n");
    let fi = fb_info();
    unsafe {
        if !(*fi).base.is_null() {
            fill(
                (*fi).base,
                (*fi).stride,
                (*fi).width,
                (*fi).height,
                (*fi).red,
            );
        }
    }
    halt();
}

pub(crate) fn enter_user(entry: u64, stack_top: u64) -> ! {
    unsafe {
        core::arch::asm!(
            "push rax",
            "push rcx",
            "push rdx",
            "push r8",
            "push r9",
            "iretq",
            in("rax") 0x1b_u64,   // user SS
            in("rcx") stack_top,  // user RSP
            in("rdx") 0x202_u64,  // RFLAGS: IF=1，用户态可以被定时器抢占
            in("r8") 0x23_u64,    // user CS
            in("r9") entry,       // user RIP
            options(noreturn),
        );
    }
}

pub(crate) fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("cli; hlt") };
    }
}

pub(crate) fn set_kernel_rsp(v: u64) {
    unsafe { core::ptr::write(core::ptr::addr_of_mut!(kernel_rsp), v) };
}

pub(crate) fn user_rsp_get() -> u64 {
    unsafe { core::ptr::read(core::ptr::addr_of!(user_rsp)) }
}

pub(crate) fn user_rsp_set(v: u64) {
    unsafe { core::ptr::write(core::ptr::addr_of_mut!(user_rsp), v) };
}

pub(crate) fn syscall_entry_addr() -> u64 {
    syscall_entry as *const () as u64
}
