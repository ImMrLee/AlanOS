//! args：打印当前进程的 argv，用来测试多参数传递。

#![no_std]
#![no_main]

use user::sys;

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let mut buf = [0u8; 256];
    let n = sys::get_argv(&mut buf) as usize;
    let n = n.min(buf.len());

    let mut argc = 0usize;
    for b in buf.iter().take(n) {
        if *b == 0 {
            argc += 1;
        }
    }

    sys::print(b"argc = ");
    sys::print_dec(argc as u64);
    sys::print(b"\r\n");

    let mut start = 0usize;
    let mut index = 0usize;
    for i in 0..=n {
        if i == n || buf[i] == 0 {
            if i > start {
                sys::print(b"argv[");
                sys::print_dec(index as u64);
                sys::print(b"] = ");
                sys::print(&buf[start..i]);
                sys::print(b"\r\n");
                index += 1;
            }
            start = i + 1;
        }
    }
    sys::exit(0);
}
