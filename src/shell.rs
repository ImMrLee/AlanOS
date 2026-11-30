//! 最简单的 shell：轮询键盘，执行几个内置命令。

use crate::{console, frame, keyboard, sched};

pub fn run() -> ! {
    unsafe { core::arch::asm!("sti") };

    console::set_header(console::SHELL_HEADER);
    console::init();
    console::write(b"Welcome to AlanOS v");
    console::write(crate::VERSION.as_bytes());
    console::write(b", Type 'help' for commands.\r\n");
    prompt();

    let mut buf = [0u8; 128];
    let mut len = 0usize;

    loop {
        if let Some(c) = keyboard::poll() {
            match c {
                b'\n' => {
                    console::putc(b'\n');
                    let cmd = core::str::from_utf8(&buf[..len]).unwrap_or("");
                    execute(cmd);
                    len = 0;
                    prompt();
                }
                8 => {
                    if len > 0 {
                        len -= 1;
                        console::putc(8);
                    }
                }
                0x20..=0x7e => {
                    if len < buf.len() - 1 {
                        buf[len] = c;
                        len += 1;
                        console::putc(c);
                    }
                }
                _ => {}
            }
        }
    }
}

fn prompt() {
    console::set_fg(unsafe { (*crate::fb_info()).green });
    console::write(b"alanos> ");
    console::reset_fg();
}

fn execute(cmd: &str) {
    match cmd.trim() {
        "" => {}
        "help" => console::write(b"commands: help ver sysinfo ticks timer heap clear reboot poweroff\r\n"),
        "ver" => {
            console::write(b"AlanOS v");
            console::write(crate::VERSION.as_bytes());
            console::write(b"\r\n");
        }
        "sysinfo" => crate::print_sysinfo(),
        "ticks" => {
            console::write(b"ticks: ");
            num(sched::ticks());
            console::write(b"\r\n");
        }
        "timer" => {
            console::write(b"lapic: ");
            num(sched::lapic_freq());
            console::write(b" Hz, tick ");
            num(sched::tick_hz());
            console::write(b" Hz\r\n");
        }
        "heap" => {
            console::write(b"free frames: ");
            num(frame::free_count() as u64);
            console::write(b"\r\n");
        }
        "clear" => console::init(),
        "reboot" => sched::reboot(),
        "poweroff" => confirm_poweroff(),
        other => {
            console::set_fg(unsafe { (*crate::fb_info()).red });
            console::write(b"unknown: ");
            console::write(other.as_bytes());
            console::write(b"\r\n");
            console::reset_fg();
        }
    }
}

fn confirm_poweroff() {
    console::write(b"Power Off Now? (Y/n) ");
    loop {
        if let Some(c) = keyboard::poll() {
            match c {
                b'y' | b'Y' | b'\n' => {
                    if c != b'\n' {
                        console::putc(c);
                    }
                    console::write(b"\r\nPowering off...\r\n");
                    sched::poweroff();
                }
                b'n' | b'N' => {
                    console::putc(c);
                    console::write(b"\r\nCancelled.\r\n");
                    return;
                }
                _ => {}
            }
        }
    }
}

fn num(mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        while n > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    console::write(&buf[i..]);
}
