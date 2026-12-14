//! 控制台相关系统调用：清屏、光标、标题栏、闪烁、字号、非阻塞输入。

use super::user_slice;
use crate::{console, keyboard};

/// clear()
pub(super) fn clear() -> u64 {
    console::init();
    0
}

/// cursor(enable)
pub(super) fn cursor_enable(enable: u64) -> u64 {
    console::cursor_enable(enable != 0);
    0
}

/// cursor_col(col)
pub(super) fn cursor_col(col: u64) -> u64 {
    console::set_cursor_col(col as usize);
    0
}

/// header(mode)：0 = shell，1 = Settings，2 = Text Editor，3 = Games，4 = Files
pub(super) fn set_header(mode: u64) -> u64 {
    console::set_header(mode as u32);
    0
}

/// blink_set(ticks)
pub(super) fn blink_set(ticks: u64) -> u64 {
    console::set_blink_period(ticks as u32);
    0
}

/// blink_get() -> ticks
pub(super) fn blink_get() -> u64 {
    console::blink_period() as u64
}

/// console_scale_set(scale)
pub(super) fn scale_set(scale: u64) -> u64 {
    console::set_font_scale(scale as usize);
    0
}

/// console_scale_get() -> scale
pub(super) fn scale_get() -> u64 {
    console::font_scale() as u64
}

/// read_nb(fd, buf, len) -> 读到的字节数，0 表示当前没输入
pub(super) fn read_nb(file: u64, ptr: u64, len: u64) -> u64 {
    if file != 0 {
        return u64::MAX;
    }
    let buf = match user_slice(ptr, len) {
        Some(b) => b,
        None => return u64::MAX,
    };
    let mut n = 0usize;
    while n < buf.len() {
        match keyboard::poll() {
            Some(c) => {
                buf[n] = c;
                n += 1;
            }
            None => break,
        }
    }
    n as u64
}
