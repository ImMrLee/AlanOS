//! AlanOS 用户态运行库：所有用户程序共享的 syscall 封装。
//!
//! 每个 bin 只需要定义 `_start`，panic 时统一以退出码 134 结束进程。

#![no_std]

pub mod sys;
pub mod ui;

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    sys::exit(134);
}
