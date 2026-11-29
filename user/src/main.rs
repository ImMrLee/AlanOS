#![no_std]
#![no_main]

use core::arch::asm;

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let msg = b"hello from syscall userland\r\n";

    unsafe {
        // rax = 1: write(rdi = ptr, rsi = len)
        asm!(
            "syscall",
            inout("rax") 1u64 => _,
            in("rdi") msg.as_ptr() as u64,
            in("rsi") msg.len() as u64,
            out("rcx") _,
            out("rdx") _,
            out("r8") _,
            out("r9") _,
            out("r10") _,
            out("r11") _,
        );

        // rax = 0: exit
        asm!(
            "syscall",
            inout("rax") 0u64 => _,
            out("rcx") _,
            out("rdx") _,
            out("r8") _,
            out("r9") _,
            out("r10") _,
            out("r11") _,
        );
    }

    loop {
        core::hint::spin_loop();
    }
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
