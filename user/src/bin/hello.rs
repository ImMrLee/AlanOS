//! 最小的用户程序：打印自己的 pid 后退出。

#![no_std]
#![no_main]

use user::sys;

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    sys::print(b"hello from pid ");
    sys::print_dec(sys::getpid());
    sys::print(b"\r\n");
    sys::exit(42);
}
