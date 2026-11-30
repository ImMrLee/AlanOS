//! 基于 framebuffer 的简单文本控制台。

#![allow(unsafe_op_in_unsafe_fn)]

use crate::{FbInfo, draw_char, draw_text, fb_info, fill, fill_rect};

const SCALE: usize = 2;
const CW: usize = 8 * SCALE;
const CH: usize = 16 * SCALE;
const HEADER: usize = 36;

/// 编译时嵌入的版本号，来源是 Cargo.toml
pub const SHELL_HEADER: &str = concat!("AlanOS v", env!("CARGO_PKG_VERSION"), "  |  shell");
pub const USER_HEADER: &str = concat!("AlanOS v", env!("CARGO_PKG_VERSION"), "  |  userland");

/// 当前标题栏文字，`set_header` 可切换
static mut HEADER_TEXT: &[u8] = SHELL_HEADER.as_bytes();

struct State {
    cx: usize,
    cy: usize,
    cols: usize,
    rows: usize,
    width: usize,
    height: usize,
    fg: u32,
    bg: u32,
}

static mut STATE: State = State {
    cx: 0,
    cy: 0,
    cols: 0,
    rows: 0,
    width: 0,
    height: 0,
    fg: 0,
    bg: 0,
};

fn st() -> *mut State {
    core::ptr::addr_of_mut!(STATE)
}

pub fn set_header(text: &'static str) {
    unsafe {
        HEADER_TEXT = text.as_bytes();
    }
}

pub fn init() {
    let fi = fb_info();
    unsafe {
        let s = st();
        (*s).width = (*fi).width;
        (*s).height = (*fi).height;
        (*s).fg = (*fi).white;
        (*s).bg = (*fi).bg;
        (*s).cols = (*fi).width / CW;
        (*s).rows = ((*fi).height - HEADER) / CH;
        (*s).cx = 0;
        (*s).cy = 0;

        fill((*fi).base, (*fi).stride, (*fi).width, (*fi).height, (*fi).bg);
        fill_rect((*fi).base, (*fi).stride, 0, 0, (*fi).width, HEADER, (*fi).green);
        draw_text(
            (*fi).base,
            (*fi).stride,
            (*fi).width,
            (*fi).height,
            8,
            6,
            HEADER_TEXT,
            (*fi).bg,
            (*fi).green,
            1,
        );
        core::arch::asm!("sfence");
    }
}

pub fn set_fg(color: u32) {
    unsafe {
        (*st()).fg = color;
    }
}

pub fn reset_fg() {
    unsafe {
        (*st()).fg = (*fb_info()).white;
    }
}

unsafe fn scroll(s: *mut State, fi: *mut FbInfo) {
    let width = (*s).width;
    let height = (*s).height;
    let stride = (*fi).stride;
    let fb = (*fi).base;
    let bottom = height - CH;
    let mut y = HEADER;
    while y < bottom {
        let src = fb.add((y + CH) * stride);
        let dst = fb.add(y * stride);
        core::ptr::copy_nonoverlapping(src, dst, width);
        y += 1;
    }
    fill_rect(fb, stride, 0, height - CH, width, CH, (*s).bg);
}

unsafe fn newline(s: *mut State, fi: *mut FbInfo) {
    (*s).cx = 0;
    (*s).cy += 1;
    if (*s).cy >= (*s).rows {
        scroll(s, fi);
        (*s).cy = (*s).rows - 1;
    }
}

pub fn putc(c: u8) {
    let fi = fb_info();
    let s = st();
    unsafe {
        match c {
            b'\n' => newline(s, fi),
            b'\r' => (*s).cx = 0,
            8 => {
                if (*s).cx > 0 {
                    (*s).cx -= 1;
                    let x = (*s).cx * CW;
                    let y = HEADER + (*s).cy * CH;
                    fill_rect((*fi).base, (*fi).stride, x, y, CW, CH, (*s).bg);
                }
            }
            _ => {
                if (*s).cx >= (*s).cols {
                    newline(s, fi);
                }
                let x = (*s).cx * CW;
                let y = HEADER + (*s).cy * CH;
                draw_char(
                    (*fi).base,
                    (*fi).stride,
                    (*fi).width,
                    (*fi).height,
                    x,
                    y,
                    c,
                    (*s).fg,
                    (*s).bg,
                    SCALE,
                );
                (*s).cx += 1;
            }
        }
        core::arch::asm!("sfence");
    }
}

pub fn write(s: &[u8]) {
    for &c in s {
        putc(c);
    }
}
