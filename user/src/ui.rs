//! 用户态共享 UI 小工具：面板、箭头、居中文字、底部提示、数字格式化。

#![allow(dead_code)]

use crate::sys;
use shared::Theme;

/// 强调色边框 + 面板底色
pub fn panel(x: i32, y: i32, w: i32, h: i32, th: Theme) {
    sys::fill_rect(x, y, w as u32, h as u32, th.accent);
    sys::fill_rect(x + 3, y + 3, (w - 6) as u32, (h - 6) as u32, th.panel);
}

/// 左右箭头，宽 28、高 24
pub fn arrow(x: i32, y: i32, left: bool, color: u32) {
    if left {
        sys::fill_rect(x, y + 9, 4, 6, color);
        sys::fill_rect(x + 4, y + 6, 4, 12, color);
        sys::fill_rect(x + 8, y + 3, 4, 18, color);
        sys::fill_rect(x + 12, y, 4, 24, color);
        sys::fill_rect(x + 16, y + 9, 12, 6, color);
    } else {
        sys::fill_rect(x, y + 9, 12, 6, color);
        sys::fill_rect(x + 12, y, 4, 24, color);
        sys::fill_rect(x + 16, y + 3, 4, 18, color);
        sys::fill_rect(x + 20, y + 6, 4, 12, color);
        sys::fill_rect(x + 24, y + 9, 4, 6, color);
    }
}

/// 在底部居中显示一行提示
pub fn hint(w: i32, h: i32, th: Theme, text: &[u8]) {
    let tw = text.len() as i32 * 16;
    sys::text((w - tw) / 2, h - 46, 2, th.dim, th.bg, text);
}

/// 在给定宽度内居中画文字
pub fn text_center(x: i32, y: i32, width: i32, scale: u32, fg: u32, bg: u32, text: &[u8]) {
    let tw = text.len() as i32 * 8 * scale as i32;
    sys::text(x + (width - tw) / 2, y, scale, fg, bg, text);
}

/// 十进制格式化到调用方缓冲区
pub fn fmt_u32(mut v: u32, buf: &mut [u8; 12]) -> &[u8] {
    let mut i = buf.len();
    if v == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        while v > 0 {
            i -= 1;
            buf[i] = b'0' + (v % 10) as u8;
            v /= 10;
        }
    }
    &buf[i..]
}
