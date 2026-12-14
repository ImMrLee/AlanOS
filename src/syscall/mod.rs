//! 系统调用分发。所有用户指针在进入这里之后都会先做范围校验。

#![allow(unsafe_op_in_unsafe_fn)]

mod console;
mod fs;
mod gfx;
mod misc;
mod proc;

use crate::{USER_BASE, USER_LIMIT, debug_puts};

/// 把用户传来的 (ptr, len) 校验后变成切片，越界一律返回 None
fn user_slice(ptr: u64, len: u64) -> Option<&'static mut [u8]> {
    if len == 0 || ptr < USER_BASE {
        return None;
    }
    let off = ptr - USER_BASE;
    if off.checked_add(len)? > USER_LIMIT {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts_mut(ptr as *mut u8, len as usize) })
}

/// 只读版本，给路径用
fn user_path(ptr: u64, len: u64) -> Option<&'static [u8]> {
    if len == 0 || ptr < USER_BASE {
        return None;
    }
    let off = ptr - USER_BASE;
    if off.checked_add(len)? > USER_LIMIT {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) })
}

#[unsafe(no_mangle)]
pub extern "efiapi" fn syscall_dispatch(sysno: u64, arg0: u64, arg1: u64, arg2: u64) -> u64 {
    match sysno {
        0 => proc::exit(arg0),
        1 => fs::write(arg0, arg1, arg2),
        2 => fs::read(arg0, arg1, arg2),
        3 => console::clear(),
        4 => proc::reboot(),
        5 => proc::poweroff(),
        6 => misc::sysinfo(arg0, arg1),
        7 => fs::open(arg0, arg1, arg2),
        8 => fs::close(arg0),
        9 => fs::unlink(arg0, arg1),
        10 => fs::mkdir(arg0, arg1),
        11 => proc::spawn(arg0, arg1),
        12 => proc::exec(arg0, arg1),
        13 => proc::wait(arg0),
        14 => proc::getpid(),
        15 => proc::ps(),
        16 => console::cursor_enable(arg0),
        17 => console::cursor_col(arg0),
        18 => gfx::cmd(arg0, arg1),
        19 => console::set_header(arg0),
        20 => proc::set_arg(arg0, arg1),
        21 => proc::get_arg(arg0, arg1),
        22 => gfx::theme_get(arg0, arg1),
        23 => gfx::theme_set(arg0),
        24 => console::blink_set(arg0),
        25 => console::blink_get(),
        26 => console::scale_set(arg0),
        27 => console::scale_get(),
        28 => fs::stat(arg0, arg1, arg2),
        29 => misc::tz_get(),
        30 => misc::tz_set(arg0),
        31 => console::read_nb(arg0, arg1, arg2),
        32 => proc::sleep_ticks(arg0),
        33 => proc::ticks(),
        34 => fs::chdir(arg0, arg1),
        35 => fs::getcwd(arg0, arg1),
        36 => proc::set_argv(arg0, arg1),
        37 => proc::get_argv(arg0, arg1),
        _ => {
            debug_puts("USER: unknown syscall\r\n");
            u64::MAX
        }
    }
}
