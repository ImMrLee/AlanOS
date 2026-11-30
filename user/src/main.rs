#![no_std]
#![no_main]

mod sys;

use sys::{exit, read, write, STDIN, STDOUT};

/// Milestone A 验收程序：读键盘并回显，按 q 退出。
#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    write(STDOUT, b"AlanOS userland: read/write syscall test\r\n");
    write(STDOUT, b"type keys, q to quit\r\n");

    let mut buf = [0u8; 16];
    loop {
        let n = read(STDIN, &mut buf);
        if n == u64::MAX {
            write(STDOUT, b"read failed\r\n");
            break;
        }
        let n = (n as usize).min(buf.len());
        if n == 0 {
            continue;
        }

        let s = &buf[..n];
        if s.contains(&b'q') {
            break;
        }

        if s == b"\n" {
            write(STDOUT, b"\r\n");
            continue;
        }

        write(STDOUT, b"echo: ");
        write(STDOUT, s);
        if s.last() != Some(&b'\n') {
            write(STDOUT, b"\r\n");
        }
    }

    write(STDOUT, b"userland: bye\r\n");
    exit();
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
