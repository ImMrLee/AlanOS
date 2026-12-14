//! crash：用户态故障演示程序。
//!
//! 用法：
//!   run crash          交互菜单
//!   run crash page     页错误
//!   run crash div      除零
//!   run crash ud       非法指令
//!   run crash gp       General Protection
//!
//! 进程会被内核的异常隔离逻辑结束，shell 继续运行。

#![no_std]
#![no_main]

use user::sys;

const MENU: &[u8] = br"Crash Test
  1) page fault      2) divide by zero
  3) invalid opcode  4) general protection
press 1-4 or Esc
";

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let mut argv = [0u8; 256];
    let n = sys::get_argv(&mut argv) as usize;
    let n = n.min(argv.len());

    let mut i = 0usize;
    while i < n && argv[i] != 0 {
        i += 1;
    }
    if i < n {
        i += 1;
    }
    let start = i;
    while i < n && argv[i] != 0 {
        i += 1;
    }

    if start < i {
        let arg = &argv[start..i];
        if arg == b"page" || arg == b"1" {
            page_fault();
        }
        if arg == b"div" || arg == b"2" {
            divide_by_zero();
        }
        if arg == b"ud" || arg == b"3" {
            invalid_opcode();
        }
        if arg == b"gp" || arg == b"4" {
            general_protection();
        }
        sys::print(b"crash: unknown fault, use page/div/ud/gp\r\n");
        sys::exit(2);
    }

    sys::print(MENU);
    let mut key = [0u8; 1];
    loop {
        if sys::read(sys::STDIN, &mut key) != 1 {
            continue;
        }
        match key[0] {
            b'1' => page_fault(),
            b'2' => divide_by_zero(),
            b'3' => invalid_opcode(),
            b'4' => general_protection(),
            0x1b | 0x03 => sys::exit(0),
            _ => {}
        }
    }
}

fn page_fault() -> ! {
    sys::print(b"crash: write to 0xdead0000\r\n");
    unsafe {
        core::ptr::write_volatile(0xDEAD_0000 as *mut u64, 1);
    }
    sys::exit(1);
}

fn divide_by_zero() -> ! {
    sys::print(b"crash: divide by zero\r\n");
    unsafe {
        core::arch::asm!(
            "xor edx, edx",
            "xor eax, eax",
            "xor ecx, ecx",
            "div ecx",
            options(nomem, nostack),
        );
    }
    sys::exit(1);
}

fn invalid_opcode() -> ! {
    sys::print(b"crash: invalid opcode\r\n");
    unsafe {
        core::arch::asm!("ud2", options(nomem, nostack));
    }
    sys::exit(1);
}

fn general_protection() -> ! {
    sys::print(b"crash: hlt in ring 3\r\n");
    unsafe {
        core::arch::asm!("hlt", options(nomem, nostack));
    }
    sys::exit(1);
}
