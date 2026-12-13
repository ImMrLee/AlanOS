//! CMOS RTC 实时时钟。
//!
//! 时间格式固定为 `yyyy-mm-dd hh-mm-ss`，由定时器每 0.5 秒检查一次，
//! 变化时只重画标题栏右侧的时钟区域。

#![allow(unsafe_op_in_unsafe_fn)]

use core::ptr::{addr_of, addr_of_mut};

const CMOS_INDEX: u16 = 0x70;
const CMOS_DATA: u16 = 0x71;
const FORMAT_LEN: usize = 19;

static mut NOW: [u8; FORMAT_LEN] = *b"0000-00-00 00-00-00";
static mut VALID: bool = false;
static mut COUNTER: u32 = 0;
static mut OFFSET_HOURS: i32 = 0;

unsafe fn outb(port: u16, value: u8) {
    core::arch::asm!("out dx, al", in("dx") port, in("al") value);
}

unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    core::arch::asm!("in al, dx", in("dx") port, out("al") v);
    v
}

unsafe fn cmos(reg: u8) -> u8 {
    // bit 7 = 0x80 关闭 NMI
    outb(CMOS_INDEX, 0x80 | reg);
    inb(CMOS_DATA)
}

fn bcd(v: u8) -> u8 {
    (v & 0x0F) + ((v >> 4) * 10)
}

fn put2(out: &mut [u8; FORMAT_LEN], i: usize, v: u8) {
    out[i] = b'0' + v / 10;
    out[i + 1] = b'0' + v % 10;
}

/// 等 RTC 更新结束，读 7 个寄存器（秒/分/时/日/月/年/世纪）
fn read_raw() -> [u8; 7] {
    unsafe {
        for _ in 0..1_000_000 {
            if cmos(0x0A) & 0x80 == 0 {
                break;
            }
        }
        [
            cmos(0x00),
            cmos(0x02),
            cmos(0x04),
            cmos(0x07),
            cmos(0x08),
            cmos(0x09),
            cmos(0x32),
        ]
    }
}

/// 公历日期 -> 1970-01-01 起的天数（Howard Hinnant 算法）
fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = y as i64 - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y / 400 } else { (y - 399) / 400 };
    let yoe = y - era * 400;
    let mp = ((m + 9) % 12) as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i32, u32, u32) {
    let z = z + 719468;
    let era = if z >= 0 { z / 146097 } else { (z - 146096) / 146097 };
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    (y as i32, m as u32, d as u32)
}

fn read_time(out: &mut [u8; FORMAT_LEN]) -> bool {
    // 连读两次，结果一致才采用，避免更新过程中读到半旧半新
    let raw = {
        let mut last = read_raw();
        for _ in 0..3 {
            let next = read_raw();
            if next == last {
                break;
            }
            last = next;
        }
        last
    };

    unsafe {
        let status_b = cmos(0x0B);
        let binary = status_b & 0x04 != 0;
        let h24 = status_b & 0x02 != 0;

        let mut sec = raw[0];
        let mut min = raw[1];
        let mut hour = raw[2] & 0x7F;
        let pm = raw[2] & 0x80 != 0;
        let mut day = raw[3];
        let mut month = raw[4];
        let mut year = raw[5];
        let mut century = raw[6];

        if !binary {
            sec = bcd(sec);
            min = bcd(min);
            hour = bcd(hour);
            day = bcd(day);
            month = bcd(month);
            year = bcd(year);
            century = bcd(century);
        }

        if !h24 {
            if hour == 12 {
                hour = 0;
            }
            if pm {
                hour = hour.saturating_add(12);
            }
        }

        if century < 19 || century > 21 {
            century = 20;
        }

        if month < 1
            || month > 12
            || day < 1
            || day > 31
            || hour > 23
            || min > 59
            || sec > 59
        {
            return false;
        }

        // 加上 UTC 时差，处理跨日/跨月/跨年
        let year = century as i32 * 100 + year as i32;
        let offset = core::ptr::read(addr_of!(OFFSET_HOURS)) as i64;
        let mut total = days_from_civil(year, month as u32, day as u32) * 86400
            + hour as i64 * 3600
            + min as i64 * 60
            + sec as i64
            + offset * 3600;

        let days = total.div_euclid(86400);
        total = total.rem_euclid(86400);
        let (year, month, day) = civil_from_days(days);
        let hour = (total / 3600) as u8;
        let min = ((total % 3600) / 60) as u8;
        let sec = (total % 60) as u8;

        if year < 0 || year > 9999 {
            return false;
        }

        put2(out, 0, (year / 100) as u8);
        put2(out, 2, (year % 100) as u8);
        out[4] = b'-';
        put2(out, 5, month as u8);
        out[7] = b'-';
        put2(out, 8, day as u8);
        out[10] = b' ';
        put2(out, 11, hour);
        out[13] = b'-';
        put2(out, 14, min);
        out[16] = b'-';
        put2(out, 17, sec);
    }
    true
}

pub fn init() {
    let mut buf = [0u8; FORMAT_LEN];
    if read_time(&mut buf) {
        unsafe {
            core::ptr::write(addr_of_mut!(NOW), buf);
            core::ptr::write(addr_of_mut!(VALID), true);
        }
    }
}

/// 当前时间字符串；还没读成功时返回空切片
pub fn now() -> &'static [u8] {
    unsafe {
        if !core::ptr::read(addr_of!(VALID)) {
            return &[];
        }
        core::slice::from_raw_parts(addr_of!(NOW) as *const u8, FORMAT_LEN)
    }
}

pub fn offset() -> i32 {
    unsafe { core::ptr::read(addr_of!(OFFSET_HOURS)) }
}

fn refresh() {
    let mut buf = [0u8; FORMAT_LEN];
    if !read_time(&mut buf) {
        return;
    }
    unsafe {
        core::ptr::write(addr_of_mut!(NOW), buf);
        core::ptr::write(addr_of_mut!(VALID), true);
    }
    crate::console::update_clock();
}

/// 设置整小时 UTC 时差，范围 -12..=14
pub fn set_offset(hours: i32) -> bool {
    if !(-12..=14).contains(&hours) {
        return false;
    }
    unsafe { core::ptr::write(addr_of_mut!(OFFSET_HOURS), hours) };
    refresh();
    true
}

/// 定时器每 tick 调用；每 50 tick 检查一次，变化时重画标题栏
pub fn tick() {
    unsafe {
        let c = core::ptr::read(addr_of!(COUNTER)) + 1;
        if c < 50 {
            core::ptr::write(addr_of_mut!(COUNTER), c);
            return;
        }
        core::ptr::write(addr_of_mut!(COUNTER), 0);
    }

    let mut buf = [0u8; FORMAT_LEN];
    if !read_time(&mut buf) {
        return;
    }

    let changed = unsafe {
        core::ptr::read(addr_of!(NOW)) != buf || !core::ptr::read(addr_of!(VALID))
    };
    if changed {
        unsafe {
            core::ptr::write(addr_of_mut!(NOW), buf);
            core::ptr::write(addr_of_mut!(VALID), true);
        }
        crate::console::update_clock();
    }
}
