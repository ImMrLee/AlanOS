//! 轮询式 PS/2 键盘驱动（scancode set 1，US 布局）。

#![allow(unsafe_op_in_unsafe_fn)]

/// 方向键用 0x80..=0x83 表示，避免和 ASCII 冲突
pub const KEY_LEFT: u8 = 0x80;
pub const KEY_RIGHT: u8 = 0x81;
pub const KEY_UP: u8 = 0x82;
pub const KEY_DOWN: u8 = 0x83;

static mut SHIFT: bool = false;
static mut CTRL: bool = false;
static mut EXT: bool = false;

unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    core::arch::asm!("in al, dx", in("dx") port, out("al") v);
    v
}

fn map(sc: u8) -> Option<u8> {
    Some(match sc {
        0x02 => b'1',
        0x03 => b'2',
        0x04 => b'3',
        0x05 => b'4',
        0x06 => b'5',
        0x07 => b'6',
        0x08 => b'7',
        0x09 => b'8',
        0x0A => b'9',
        0x0B => b'0',
        0x0C => b'-',
        0x0D => b'=',
        0x10 => b'q',
        0x11 => b'w',
        0x12 => b'e',
        0x13 => b'r',
        0x14 => b't',
        0x15 => b'y',
        0x16 => b'u',
        0x17 => b'i',
        0x18 => b'o',
        0x19 => b'p',
        0x1A => b'[',
        0x1B => b']',
        0x1E => b'a',
        0x1F => b's',
        0x20 => b'd',
        0x21 => b'f',
        0x22 => b'g',
        0x23 => b'h',
        0x24 => b'j',
        0x25 => b'k',
        0x26 => b'l',
        0x27 => b';',
        0x28 => b'\'',
        0x29 => b'`',
        0x2B => b'\\',
        0x2C => b'z',
        0x2D => b'x',
        0x2E => b'c',
        0x2F => b'v',
        0x30 => b'b',
        0x31 => b'n',
        0x32 => b'm',
        0x33 => b',',
        0x34 => b'.',
        0x35 => b'/',
        _ => return None,
    })
}

fn shift(c: u8) -> u8 {
    match c {
        b'1'..=b'9' => b"!@#$%^&*("[(c - b'1') as usize],
        b'0' => b')',
        b'-' => b'_',
        b'=' => b'+',
        b'[' => b'{',
        b']' => b'}',
        b';' => b':',
        b'\'' => b'"',
        b'`' => b'~',
        b'\\' => b'|',
        b',' => b'<',
        b'.' => b'>',
        b'/' => b'?',
        b'a'..=b'z' => c - 32,
        _ => c,
    }
}

pub fn poll() -> Option<u8> {
    unsafe {
        if inb(0x64) & 1 == 0 {
            return None;
        }
        let sc = inb(0x60);

        // 扩展键前缀：方向键等
        if sc == 0xE0 {
            EXT = true;
            return None;
        }
        if sc & 0x80 != 0 {
            if sc == 0xAA || sc == 0xB6 {
                SHIFT = false;
            }
            if sc == 0x9D {
                CTRL = false;
            }
            EXT = false;
            return None;
        }

        if EXT {
            EXT = false;
            return match sc {
                0x1D => {
                    CTRL = true;
                    None
                }
                0x4B => Some(KEY_LEFT),
                0x4D => Some(KEY_RIGHT),
                0x48 => Some(KEY_UP),
                0x50 => Some(KEY_DOWN),
                _ => None,
            };
        }

        match sc {
            0x1D => {
                CTRL = true;
                None
            }
            0x2A | 0x36 => {
                SHIFT = true;
                None
            }
            0x01 => Some(0x1b),
            0x1C => Some(b'\n'),
            0x0F => Some(b'\t'),
            0x0E => Some(8),
            0x39 => Some(b' '),
            _ => {
                let c = map(sc)?;
                if CTRL {
                    if c.is_ascii_alphabetic() {
                        return Some(c.to_ascii_lowercase() - b'a' + 1);
                    }
                }
                Some(if SHIFT { shift(c) } else { c })
            }
        }
    }
}
