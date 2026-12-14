//! 基于 framebuffer 的简单文本控制台。

#![allow(unsafe_op_in_unsafe_fn)]

use crate::rtc;
use crate::theme;
use crate::{FbInfo, draw_char, draw_text, fb_info, fill, fill_rect};

const HEADER: usize = 36;
/// 光标下划线高度
const CURSOR_H: usize = 3;

/// 控制台字号（1..=4）和光标翻转周期（tick，100Hz）
static mut CONSOLE_SCALE: usize = 2;
static mut BLINK_PERIOD: u32 = 50;

fn scale_value() -> usize {
    unsafe { core::ptr::read(core::ptr::addr_of!(CONSOLE_SCALE)) }
}

fn blink_value() -> u32 {
    unsafe { core::ptr::read(core::ptr::addr_of!(BLINK_PERIOD)) }
}

/// 编译时嵌入的版本号，来源是 Cargo.toml
const SHELL_HEADER: &str = concat!("AlanOS v", env!("CARGO_PKG_VERSION"), "  |  shell");
const SETTINGS_HEADER: &str = concat!(
    "AlanOS v",
    env!("CARGO_PKG_VERSION"),
    "  |  Settings (Beta)"
);
const EDITOR_HEADER: &str = concat!(
    "AlanOS v",
    env!("CARGO_PKG_VERSION"),
    "  |  Text Editor (Beta)"
);
const GAMES_HEADER: &str = concat!("AlanOS v", env!("CARGO_PKG_VERSION"), "  |  Games");
const FILES_HEADER: &str = concat!(
    "AlanOS v",
    env!("CARGO_PKG_VERSION"),
    "  |  Files Manager (Beta)"
);

static mut HEADER_MODE: u32 = 0;

fn header_text() -> &'static str {
    unsafe {
        match core::ptr::read(core::ptr::addr_of!(HEADER_MODE)) {
            1 => SETTINGS_HEADER,
            2 => EDITOR_HEADER,
            3 => GAMES_HEADER,
            4 => FILES_HEADER,
            _ => SHELL_HEADER,
        }
    }
}

fn draw_clock(fi: *mut FbInfo, th: theme::Theme) {
    let clock = rtc::now();
    if clock.is_empty() {
        return;
    }
    let w = clock.len() * 8;
    let x = unsafe { (*fi).width.saturating_sub(w + 10) };
    unsafe {
        draw_text(
            (*fi).base,
            (*fi).stride,
            (*fi).width,
            (*fi).height,
            x,
            6,
            clock,
            th.bg,
            th.accent,
            1,
        );
    }
}

/// 每秒更新一次时钟时，只重画标题栏右侧
pub fn update_clock() {
    let fi = fb_info();
    let th = theme::current();
    let clock = rtc::now();
    if clock.is_empty() {
        return;
    }
    let w = clock.len() * 8;
    let x = unsafe { (*fi).width.saturating_sub(w + 10) };
    unsafe {
        fill_rect(
            (*fi).base,
            (*fi).stride,
            x.saturating_sub(4),
            0,
            w + 12,
            HEADER,
            th.accent,
        );
        draw_text(
            (*fi).base,
            (*fi).stride,
            (*fi).width,
            (*fi).height,
            x,
            6,
            clock,
            th.bg,
            th.accent,
            1,
        );
        core::arch::asm!("sfence");
    }
}

struct State {
    cx: usize,
    cy: usize,
    cols: usize,
    rows: usize,
    width: usize,
    height: usize,
    scale: usize,
    cw: usize,
    ch: usize,
    fg: u32,
    bg: u32,
    cursor_on: bool,
    cursor_shown: bool,
    blink: u32,
}

static mut STATE: State = State {
    cx: 0,
    cy: 0,
    cols: 0,
    rows: 0,
    width: 0,
    height: 0,
    scale: 2,
    cw: 16,
    ch: 32,
    fg: 0,
    bg: 0,
    cursor_on: false,
    cursor_shown: false,
    blink: 0,
};

fn st() -> *mut State {
    core::ptr::addr_of_mut!(STATE)
}

pub fn init() {
    let fi = fb_info();
    unsafe {
        let s = st();
        let th = theme::current();
        let scale = scale_value().clamp(1, 4);
        (*s).width = (*fi).width;
        (*s).height = (*fi).height;
        (*s).scale = scale;
        (*s).cw = 8 * scale;
        (*s).ch = 16 * scale;
        (*s).fg = th.fg;
        (*s).bg = th.bg;
        (*s).cols = (*fi).width / (*s).cw;
        (*s).rows = ((*fi).height - HEADER) / (*s).ch;
        (*s).cx = 0;
        (*s).cy = 0;
        (*s).cursor_on = false;
        (*s).cursor_shown = false;
        (*s).blink = 0;

        fill((*fi).base, (*fi).stride, (*fi).width, (*fi).height, th.bg);
        fill_rect(
            (*fi).base,
            (*fi).stride,
            0,
            0,
            (*fi).width,
            HEADER,
            th.accent,
        );
        draw_text(
            (*fi).base,
            (*fi).stride,
            (*fi).width,
            (*fi).height,
            8,
            6,
            header_text().as_bytes(),
            th.bg,
            th.accent,
            1,
        );
        draw_clock(fi, th);
        core::arch::asm!("sfence");
    }
}

pub fn set_fg(color: u32) {
    unsafe {
        (*st()).fg = color;
    }
}

/// 控制台当前可用的列数
pub fn cols() -> usize {
    unsafe { (*st()).cols }
}

pub fn font_scale() -> usize {
    scale_value()
}

/// 改变控制台字号。会清屏并重画标题栏，调用方通常需要随后重画自己的界面。
pub fn set_font_scale(scale: usize) {
    let s = scale.clamp(1, 4);
    unsafe { core::ptr::write(core::ptr::addr_of_mut!(CONSOLE_SCALE), s) };
    init();
}

/// 光标翻转周期，单位 tick（100Hz）
pub fn blink_period() -> u32 {
    blink_value()
}

pub fn set_blink_period(ticks: u32) {
    unsafe { core::ptr::write(core::ptr::addr_of_mut!(BLINK_PERIOD), ticks.clamp(10, 400)) };
}

/// 切换顶部绿色标题栏上的模式名
pub fn set_header(mode: u32) {
    unsafe {
        core::ptr::write(core::ptr::addr_of_mut!(HEADER_MODE), mode);
        let fi = fb_info();
        let th = theme::current();
        fill_rect(
            (*fi).base,
            (*fi).stride,
            0,
            0,
            (*fi).width,
            HEADER,
            th.accent,
        );
        draw_text(
            (*fi).base,
            (*fi).stride,
            (*fi).width,
            (*fi).height,
            8,
            6,
            header_text().as_bytes(),
            th.bg,
            th.accent,
            1,
        );
        draw_clock(fi, th);
        core::arch::asm!("sfence");
    }
}

pub fn reset_fg() {
    unsafe {
        (*st()).fg = theme::current().fg;
    }
}

unsafe fn erase_cursor(s: *mut State) {
    if !(*s).cursor_shown {
        return;
    }
    let fi = fb_info();
    if (*s).cols == 0 || (*s).rows == 0 {
        (*s).cursor_shown = false;
        return;
    }
    let cx = (*s).cx.min((*s).cols - 1);
    let x = cx * (*s).cw;
    let y = HEADER + (*s).cy * (*s).ch + (*s).ch - CURSOR_H;
    fill_rect((*fi).base, (*fi).stride, x, y, (*s).cw, CURSOR_H, (*s).bg);
    (*s).cursor_shown = false;
}

unsafe fn draw_cursor(s: *mut State) {
    if !(*s).cursor_on || (*s).cols == 0 || (*s).cy >= (*s).rows {
        return;
    }
    let fi = fb_info();
    let cx = (*s).cx.min((*s).cols - 1);
    let x = cx * (*s).cw;
    let y = HEADER + (*s).cy * (*s).ch + (*s).ch - CURSOR_H;
    fill_rect((*fi).base, (*fi).stride, x, y, (*s).cw, CURSOR_H, (*s).fg);
    (*s).cursor_shown = true;
    core::arch::asm!("sfence");
}

pub fn cursor_enable(on: bool) {
    let s = st();
    unsafe {
        erase_cursor(s);
        (*s).cursor_on = on;
        (*s).blink = 0;
        if on {
            draw_cursor(s);
        }
    }
}

/// 把光标移到当前行的第 `col` 列（不擦除字符）
pub fn set_cursor_col(col: usize) {
    let s = st();
    unsafe {
        erase_cursor(s);
        if (*s).cols > 0 {
            (*s).cx = col.min((*s).cols - 1);
        }
        (*s).blink = 0;
        draw_cursor(s);
    }
}

/// 定时器每 tick 调用，按当前闪烁周期翻转光标
pub fn cursor_tick() {
    let s = st();
    unsafe {
        if !(*s).cursor_on {
            return;
        }
        (*s).blink += 1;
        if (*s).blink < blink_value() {
            return;
        }
        (*s).blink = 0;
        if (*s).cursor_shown {
            erase_cursor(s);
        } else {
            draw_cursor(s);
        }
    }
}

unsafe fn scroll(s: *mut State, fi: *mut FbInfo) {
    let width = (*s).width;
    let height = (*s).height;
    let stride = (*fi).stride;
    let fb = (*fi).base;
    let ch = (*s).ch;
    let bottom = height - ch;
    let mut y = HEADER;
    while y < bottom {
        let src = fb.add((y + ch) * stride);
        let dst = fb.add(y * stride);
        core::ptr::copy_nonoverlapping(src, dst, width);
        y += 1;
    }
    fill_rect(fb, stride, 0, height - ch, width, ch, (*s).bg);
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
                    let x = (*s).cx * (*s).cw;
                    let y = HEADER + (*s).cy * (*s).ch;
                    fill_rect((*fi).base, (*fi).stride, x, y, (*s).cw, (*s).ch, (*s).bg);
                }
            }
            _ => {
                if (*s).cx >= (*s).cols {
                    newline(s, fi);
                }
                let x = (*s).cx * (*s).cw;
                let y = HEADER + (*s).cy * (*s).ch;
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
                    (*s).scale,
                );
                (*s).cx += 1;
            }
        }
        core::arch::asm!("sfence");
    }
}

pub fn write(s: &[u8]) {
    let state = st();
    unsafe {
        erase_cursor(state);
        for &c in s {
            putc(c);
        }
        if (*state).cursor_on {
            (*state).blink = 0;
            draw_cursor(state);
        }
    }
}
