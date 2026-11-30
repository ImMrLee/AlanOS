//! 后台程序：每约 1.5 秒打印一次 pid 和 tick，跑 5 轮后退出。

#![no_std]
#![no_main]

use user::sys;

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let pid = sys::getpid();
    for _ in 0..5 {
        let mut info = sys::SysInfo::ZERO;
        sys::sysinfo(&mut info);

        sys::print(b"spin pid ");
        sys::print_dec(pid);
        sys::print(b" tick ");
        sys::print_dec(info.ticks);
        sys::print(b"\r\n");

        sleep_ticks(150);
    }
    sys::exit(7);
}

fn sleep_ticks(n: u64) {
    let mut info = sys::SysInfo::ZERO;
    sys::sysinfo(&mut info);
    let target = info.ticks + n;
    loop {
        let mut now = sys::SysInfo::ZERO;
        sys::sysinfo(&mut now);
        if now.ticks >= target {
            return;
        }
    }
}
