//! 图形和主题系统调用。

use shared::GfxCmd;

use super::user_path;
use crate::gfx::{gfx_bitmap, gfx_fill_rect, pack_rgb};
use crate::theme;

/// gfx(cmd, len)：用户态绘图（填充 / 文字 / 单色位图）
pub(super) fn cmd(ptr: u64, len: u64) -> u64 {
    let size = core::mem::size_of::<GfxCmd>() as u64;
    if len < size {
        return u64::MAX;
    }
    if super::user_slice(ptr, size).is_none() {
        return u64::MAX;
    }
    let cmd = unsafe { core::ptr::read_unaligned(ptr as *const GfxCmd) };
    match cmd.op {
        0 => gfx_fill_rect(cmd.x, cmd.y, cmd.w, cmd.h, pack_rgb(cmd.fg)),
        1 => {
            let s = match user_path(cmd.ptr, cmd.len) {
                Some(s) => s,
                None => return u64::MAX,
            };
            let fi = unsafe { &*crate::fb_info() };
            crate::draw_text(
                fi.base,
                fi.stride,
                fi.width,
                fi.height,
                cmd.x.max(0) as usize,
                cmd.y.max(0) as usize,
                s,
                pack_rgb(cmd.fg),
                pack_rgb(cmd.bg),
                cmd.scale.clamp(1, 4) as usize,
            );
        }
        2 => {
            let data = match user_path(cmd.ptr, cmd.len) {
                Some(d) => d,
                None => return u64::MAX,
            };
            gfx_bitmap(&cmd, data);
        }
        _ => return u64::MAX,
    }
    0
}

/// theme_get(buf, len) -> 当前主题编号，同时拷贝 Theme 结构
pub(super) fn theme_get(ptr: u64, len: u64) -> u64 {
    let buf = match super::user_slice(ptr, len) {
        Some(b) => b,
        None => return u64::MAX,
    };
    let th = theme::current();
    let bytes = unsafe {
        core::slice::from_raw_parts(
            &th as *const shared::Theme as *const u8,
            core::mem::size_of::<shared::Theme>(),
        )
    };
    if buf.len() < bytes.len() {
        return u64::MAX;
    }
    buf[..bytes.len()].copy_from_slice(bytes);
    theme::index() as u64
}

/// theme_set(index) -> 0 / u64::MAX
pub(super) fn theme_set(index: u64) -> u64 {
    if theme::set(index as usize) {
        0
    } else {
        u64::MAX
    }
}
