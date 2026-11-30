//! AlanOS 用户态 shell：运行在 ring 3，只通过系统调用和内核交互。

#![no_std]
#![no_main]

mod sys;

use sys::{print, print_dec, print_hex, read, sysinfo, SysInfo, STDIN, STDOUT_GREEN};

const LINE_MAX: usize = 128;

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    sys::clear();
    welcome();

    let mut line = [0u8; LINE_MAX];
    let mut len = 0usize;
    let mut keys = [0u8; 16];

    loop {
        let n = read(STDIN, &mut keys);
        if n == u64::MAX {
            continue;
        }
        let n = (n as usize).min(keys.len());

        for &c in &keys[..n] {
            match c {
                b'\n' => {
                    print(b"\r\n");
                    let mut info = SysInfo::ZERO;
                    sysinfo(&mut info);
                    execute(&line[..len], &info);
                    len = 0;
                    prompt();
                }
                8 => {
                    if len > 0 {
                        len -= 1;
                        print(b"\x08");
                    }
                }
                0x20..=0x7e => {
                    if len + 1 < LINE_MAX {
                        line[len] = c;
                        len += 1;
                        print(&[c]);
                    }
                }
                _ => {}
            }
        }
    }
}

fn welcome() {
    let mut info = SysInfo::ZERO;
    sysinfo(&mut info);
    print(b"Welcome to AlanOS v");
    print(version(&info));
    print(b", Type 'help' for commands.\r\n");
    prompt();
}

fn prompt() {
    sys::write(STDOUT_GREEN, b"alanos> ");
}

fn version(info: &SysInfo) -> &[u8] {
    let mut n = 0;
    while n < info.version.len() && info.version[n] != 0 {
        n += 1;
    }
    &info.version[..n]
}

fn execute(line: &[u8], info: &SysInfo) {
    let cmd = trim(line);
    match cmd {
        b"" => {}
        b"help" => print(b"commands: help ver sysinfo ticks timer heap clear reboot poweroff\r\n"),
        b"ver" => {
            print(b"AlanOS v");
            print(version(info));
            print(b"\r\n");
        }
        b"sysinfo" => cmd_sysinfo(info),
        b"ticks" => {
            print(b"ticks: ");
            print_dec(info.ticks);
            print(b"\r\n");
        }
        b"timer" => {
            print(b"lapic: ");
            print_dec(info.lapic_hz);
            print(b" Hz, tick ");
            print_dec(info.tick_hz);
            print(b" Hz\r\n");
        }
        b"heap" => {
            print(b"free frames: ");
            print_dec(info.free_frames);
            print(b"\r\n");
        }
        b"clear" => sys::clear(),
        b"reboot" => sys::reboot(),
        b"poweroff" => confirm_poweroff(),
        other => {
            sys::write(sys::STDERR, b"unknown: ");
            sys::write(sys::STDERR, other);
            print(b"\r\n");
        }
    }
}

fn cmd_sysinfo(info: &SysInfo) {
    print(b"AlanOS v");
    print(version(info));
    print(b"\r\nfree frames: ");
    print_dec(info.free_frames);
    print(b"\r\nheap base  : ");
    print_hex(info.heap_base);
    print(b"\r\nheap pages : ");
    print_dec(info.heap_pages);
    print(b"\r\nscreen     : ");
    print_dec(info.fb_width);
    print(b"x");
    print_dec(info.fb_height);
    print(b"\r\npixel fmt  : ");
    let fmt: &[u8] = match info.pixel_format {
        0 => b"RGBX",
        1 => b"BGRX",
        2 => b"BITMASK",
        _ => b"?",
    };
    print(fmt);
    print(b"\r\nPAT / LA57 : ");
    print_dec(info.pat);
    print(b" / ");
    print_dec(info.la57);
    print(b"\r\nlapic      : ");
    print_dec(info.lapic_hz);
    print(b" Hz\r\nticks      : ");
    print_dec(info.ticks);
    print(b"\r\n");
}

fn confirm_poweroff() {
    print(b"Power Off Now? (Y/n) ");
    let mut b = [0u8; 1];
    loop {
        if read(STDIN, &mut b) != 1 {
            continue;
        }
        match b[0] {
            b'y' | b'Y' | b'\n' => {
                if b[0] != b'\n' {
                    print(&b);
                }
                print(b"\r\nPowering off...\r\n");
                sys::poweroff();
            }
            b'n' | b'N' => {
                print(&b);
                print(b"\r\nCancelled.\r\n");
                return;
            }
            _ => {}
        }
    }
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let Some((&b' ', rest)) = s.split_first() {
        s = rest;
    }
    while let Some((&b' ', rest)) = s.split_last() {
        s = rest;
    }
    s
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {
        core::hint::spin_loop();
    }
}
