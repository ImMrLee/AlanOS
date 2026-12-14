//! 系统信息、时区等杂项系统调用。

use super::user_slice;
use crate::{debug_puts, rtc, sysinfo_fill};

/// sysinfo(buf, len) -> 0 成功，u64::MAX 失败
pub(super) fn sysinfo(ptr: u64, len: u64) -> u64 {
    let buf = match user_slice(ptr, len) {
        Some(b) => b,
        None => {
            debug_puts("USER: sysinfo bad buffer\r\n");
            return u64::MAX;
        }
    };
    let size = core::mem::size_of::<shared::SysInfo>();
    if buf.len() < size {
        return u64::MAX;
    }
    let info = sysinfo_fill();
    let bytes =
        unsafe { core::slice::from_raw_parts(&info as *const shared::SysInfo as *const u8, size) };
    buf[..size].copy_from_slice(bytes);
    0
}

/// tz_get() -> 整小时 UTC 时差（有符号）
pub(super) fn tz_get() -> u64 {
    rtc::offset() as i64 as u64
}

/// tz_set(hours) -> 0 / u64::MAX
pub(super) fn tz_set(hours: u64) -> u64 {
    let hours = hours as i64 as i32;
    if rtc::set_offset(hours) { 0 } else { u64::MAX }
}
