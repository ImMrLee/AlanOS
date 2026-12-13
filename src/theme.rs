//! 全局配色主题。控制台和所有 CUI 程序共用同一套颜色。

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: u32,
    pub panel: u32,
    pub fg: u32,
    pub accent: u32,
    pub dim: u32,
    pub error: u32,
}

const fn t(bg: u32, panel: u32, fg: u32, accent: u32, dim: u32, error: u32) -> Theme {
    Theme {
        bg,
        panel,
        fg,
        accent,
        dim,
        error,
    }
}

pub const THEMES: [Theme; 4] = [
    // Teal
    t(0x10_18_20, 0x0B_14_1C, 0xD8_F8_F0, 0x35_C0_A8, 0x92_B8_B0, 0xE0_60_50),
    // Amber
    t(0x18_10_08, 0x24_18_08, 0xFF_E8_C0, 0xE0_A0_30, 0xB0_90_60, 0xE0_60_50),
    // Blue
    t(0x0A_10_20, 0x10_1A_30, 0xD0_E8_FF, 0x40_80_E0, 0x80_A0_C8, 0xE0_60_60),
    // Mono
    t(0x10_10_10, 0x1A_1A_1A, 0xE0_E0_E0, 0xC0_C0_C0, 0x90_90_90, 0xE0_60_60),
];

static mut CURRENT: usize = 0;

pub fn index() -> usize {
    unsafe { core::ptr::read(core::ptr::addr_of!(CURRENT)) }
}

pub fn set(i: usize) -> bool {
    if i >= THEMES.len() {
        return false;
    }
    unsafe { core::ptr::write(core::ptr::addr_of_mut!(CURRENT), i) };
    true
}

pub fn current() -> Theme {
    THEMES[index()]
}
