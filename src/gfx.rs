//! framebuffer 基础绘图、字体渲染和用户态 gfx 命令实现。

#![allow(unsafe_op_in_unsafe_fn)]

use core::ptr::{addr_of_mut, null_mut};

use shared::GfxCmd;

use crate::font;

// ---------------- 全局状态 ----------------

#[derive(Clone, Copy)]
pub(crate) struct FbInfo {
    pub(crate) base: *mut u32,
    pub(crate) stride: usize,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) blue: u32,
    pub(crate) green: u32,
    pub(crate) red: u32,
    pub(crate) white: u32,
    pub(crate) bg: u32,
    pub(crate) format: u32,
    pub(crate) masks: [u32; 4],
}

static mut FB_INFO: FbInfo = FbInfo {
    base: null_mut(),
    stride: 0,
    width: 0,
    height: 0,
    blue: 0,
    green: 0,
    red: 0,
    white: 0,
    bg: 0,
    format: 0,
    masks: [0; 4],
};

pub(crate) fn fb_info() -> *mut FbInfo {
    addr_of_mut!(FB_INFO)
}

pub(crate) fn pack_rgb(rgb: u32) -> u32 {
    let fi = unsafe { &*fb_info() };
    pack_pixel(
        fi.format,
        &fi.masks,
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

pub(crate) fn gfx_fill_rect(x: i32, y: i32, w: u32, h: u32, color: u32) {
    let fi = unsafe { &*fb_info() };
    let x0 = (x as i64).clamp(0, fi.width as i64) as usize;
    let y0 = (y as i64).clamp(0, fi.height as i64) as usize;
    let x1 = ((x as i64) + w as i64).clamp(0, fi.width as i64) as usize;
    let y1 = ((y as i64) + h as i64).clamp(0, fi.height as i64) as usize;
    if x1 > x0 && y1 > y0 {
        fill_rect(fi.base, fi.stride, x0, y0, x1 - x0, y1 - y0, color);
    }
}

/// 单色位图：每行 `(w + 7) / 8` 字节，最高位是最左像素
pub(crate) fn gfx_bitmap(cmd: &GfxCmd, data: &[u8]) {
    let w = (cmd.w as usize).min(128);
    let h = (cmd.h as usize).min(128);
    let rb = w.div_ceil(8);
    if w == 0 || h == 0 || data.len() < rb * h {
        return;
    }
    let scale = cmd.scale.clamp(1, 8) as i32;
    let fg = pack_rgb(cmd.fg);
    let bg = pack_rgb(cmd.bg);
    for row in 0..h {
        for col in 0..w {
            let on = data[row * rb + col / 8] & (0x80 >> (col % 8)) != 0;
            gfx_fill_rect(
                cmd.x + col as i32 * scale,
                cmd.y + row as i32 * scale,
                scale as u32,
                scale as u32,
                if on { fg } else { bg },
            );
        }
    }
}

pub(crate) fn pack_pixel(fmt: u32, masks: &[u32; 4], r: u8, g: u8, b: u8) -> u32 {
    match fmt {
        0 => (r as u32) | ((g as u32) << 8) | ((b as u32) << 16),
        1 => (b as u32) | ((g as u32) << 8) | ((r as u32) << 16),
        _ => {
            let conv = |mask: u32, v: u8| -> u32 {
                if mask == 0 {
                    return 0;
                }
                let shift = mask.trailing_zeros();
                let max = mask >> shift;
                (((v as u32) * max) / 255) << shift
            };
            conv(masks[0], r) | conv(masks[1], g) | conv(masks[2], b)
        }
    }
}

pub(crate) fn fill(fb: *mut u32, stride: usize, width: usize, height: usize, color: u32) {
    let color64 = (color as u64) | ((color as u64) << 32);
    let qwords = width / 2;
    for y in 0..height {
        let base = y * stride;
        let row = unsafe { fb.add(base) };
        let row64 = row as *mut u64;
        for i in 0..qwords {
            unsafe { row64.add(i).write_volatile(color64) };
        }
        if width & 1 != 0 {
            unsafe { row.add(width - 1).write_volatile(color) };
        }
    }
    unsafe { core::arch::asm!("sfence") };
}

pub(crate) fn fill_rect(
    fb: *mut u32,
    stride: usize,
    x0: usize,
    y0: usize,
    w: usize,
    h: usize,
    color: u32,
) {
    let color64 = (color as u64) | ((color as u64) << 32);
    let qwords = w / 2;
    for y in y0..y0 + h {
        let base = y * stride + x0;
        let row = unsafe { fb.add(base) };
        let row64 = row as *mut u64;
        for i in 0..qwords {
            unsafe { row64.add(i).write_volatile(color64) };
        }
        if w & 1 != 0 {
            unsafe { row.add(w - 1).write_volatile(color) };
        }
    }
    unsafe { core::arch::asm!("sfence") };
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_char(
    fb: *mut u32,
    stride: usize,
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    ch: u8,
    fg: u32,
    bg: u32,
    scale: usize,
) {
    let idx = if (0x20..=0x7e).contains(&ch) {
        (ch - font::FONT_FIRST) as usize
    } else {
        0
    };
    let glyph = &font::GLYPHS[idx];

    for (row, &bits) in glyph.iter().enumerate() {
        for col in 0..font::FONT_WIDTH {
            let on = bits & (0x80 >> col) != 0;
            let color = if on { fg } else { bg };
            let px0 = x + col * scale;
            let py0 = y + row * scale;
            for dy in 0..scale {
                let py = py0 + dy;
                if py >= height {
                    continue;
                }
                let rowptr = unsafe { fb.add(py * stride) };
                for dx in 0..scale {
                    let px = px0 + dx;
                    if px >= width {
                        continue;
                    }
                    unsafe { rowptr.add(px).write_volatile(color) };
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn draw_text(
    fb: *mut u32,
    stride: usize,
    width: usize,
    height: usize,
    mut x: usize,
    mut y: usize,
    s: &[u8],
    fg: u32,
    bg: u32,
    scale: usize,
) -> usize {
    let cw = font::FONT_WIDTH * scale;
    let ch_h = font::FONT_HEIGHT * scale;

    for &ch in s {
        match ch {
            b'\r' => {}
            b'\n' => {
                y += ch_h + scale;
                x = 0;
            }
            _ => {
                if x + cw > width || y + ch_h > height {
                    return x;
                }
                draw_char(fb, stride, width, height, x, y, ch, fg, bg, scale);
                x += cw;
            }
        }
    }
    x
}

pub(crate) fn show_stage(msg: &[u8], fg: u32) {
    let fi = fb_info();
    unsafe {
        if (*fi).base.is_null() {
            return;
        }
        let y = (*fi).height.saturating_sub(40);
        fill_rect((*fi).base, (*fi).stride, 0, y, (*fi).width, 40, (*fi).bg);
        draw_text(
            (*fi).base,
            (*fi).stride,
            (*fi).width,
            (*fi).height,
            8,
            y + 4,
            msg,
            fg,
            (*fi).bg,
            2,
        );
    }
}
