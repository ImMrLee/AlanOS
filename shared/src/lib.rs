#![no_std]

//! 内核和用户态共享的 ABI 定义。
//! 这个 crate 不包含任何实现，只放结构体、常量和错误码。

pub const ERR: u64 = u64::MAX;

// ---------------- syscall 编号 ----------------

pub const SYS_EXIT: u64 = 0;
pub const SYS_WRITE: u64 = 1;
pub const SYS_READ: u64 = 2;
pub const SYS_CLEAR: u64 = 3;
pub const SYS_REBOOT: u64 = 4;
pub const SYS_POWEROFF: u64 = 5;
pub const SYS_SYSINFO: u64 = 6;
pub const SYS_OPEN: u64 = 7;
pub const SYS_CLOSE: u64 = 8;
pub const SYS_UNLINK: u64 = 9;
pub const SYS_MKDIR: u64 = 10;
pub const SYS_SPAWN: u64 = 11;
pub const SYS_EXEC: u64 = 12;
pub const SYS_WAIT: u64 = 13;
pub const SYS_GETPID: u64 = 14;
pub const SYS_PS: u64 = 15;
pub const SYS_CURSOR: u64 = 16;
pub const SYS_CURSOR_COL: u64 = 17;
pub const SYS_GFX: u64 = 18;
pub const SYS_HEADER: u64 = 19;
pub const SYS_SETARG: u64 = 20;
pub const SYS_GETARG: u64 = 21;
pub const SYS_THEME_GET: u64 = 22;
pub const SYS_THEME_SET: u64 = 23;
pub const SYS_BLINK_SET: u64 = 24;
pub const SYS_BLINK_GET: u64 = 25;
pub const SYS_CONSOLE_SCALE_SET: u64 = 26;
pub const SYS_CONSOLE_SCALE_GET: u64 = 27;
pub const SYS_STAT: u64 = 28;
pub const SYS_TZ_GET: u64 = 29;
pub const SYS_TZ_SET: u64 = 30;
pub const SYS_READ_NB: u64 = 31;
pub const SYS_SLEEP_TICKS: u64 = 32;
pub const SYS_TICKS: u64 = 33;
pub const SYS_CHDIR: u64 = 34;
pub const SYS_GETCWD: u64 = 35;
pub const SYS_SETARGV: u64 = 36;
pub const SYS_GETARGV: u64 = 37;

// ---------------- 文件 ----------------

pub const MAX_FDS: usize = 16;
pub const FD_FIRST: u64 = 4;
pub const NAME_MAX: usize = 32;
pub const PATH_MAX: usize = 128;
pub const ARG_MAX: usize = 256;

pub const O_RDONLY: u32 = 0;
pub const O_WRONLY: u32 = 1;
pub const O_RDWR: u32 = 2;
pub const O_CREAT: u32 = 0x40;
pub const O_TRUNC: u32 = 0x200;
pub const O_APPEND: u32 = 0x400;

pub const STAT_FILE: u32 = 0;
pub const STAT_DIR: u32 = 1;

/// 文件信息，内核和用户态共用
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Stat {
    pub kind: u32,
    pub _pad: u32,
    pub size: u64,
}

impl Stat {
    pub const ZERO: Stat = Stat {
        kind: 0,
        _pad: 0,
        size: 0,
    };
}

// ---------------- 绘图 ----------------

pub const GFX_FILL: u32 = 0;
pub const GFX_TEXT: u32 = 1;
pub const GFX_BITMAP: u32 = 2;

/// 用户态绘图命令
#[repr(C)]
#[derive(Clone, Copy)]
pub struct GfxCmd {
    pub op: u32,
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
    pub scale: u32,
    pub fg: u32,
    pub bg: u32,
    pub ptr: u64,
    pub len: u64,
}

// ---------------- 主题 ----------------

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

impl Theme {
    pub const ZERO: Theme = Theme {
        bg: 0,
        panel: 0,
        fg: 0,
        accent: 0,
        dim: 0,
        error: 0,
    };
}

// ---------------- 系统信息 ----------------

/// 传给用户态的系统信息，布局必须与内核填充顺序一致
#[repr(C)]
#[derive(Clone, Copy)]
pub struct SysInfo {
    pub version: [u8; 16],
    pub free_frames: u64,
    pub heap_base: u64,
    pub heap_pages: u64,
    pub fb_width: u64,
    pub fb_height: u64,
    pub pixel_format: u64,
    pub pat: u64,
    pub la57: u64,
    pub lapic_hz: u64,
    pub tick_hz: u64,
    pub ticks: u64,
    pub console_cols: u64,
    pub console_scale: u64,
}

impl SysInfo {
    pub const ZERO: SysInfo = SysInfo {
        version: [0; 16],
        free_frames: 0,
        heap_base: 0,
        heap_pages: 0,
        fb_width: 0,
        fb_height: 0,
        pixel_format: 0,
        pat: 0,
        la57: 0,
        lapic_hz: 0,
        tick_hz: 0,
        ticks: 0,
        console_cols: 0,
        console_scale: 0,
    };
}

// ---------------- 键盘 ----------------

pub const KEY_LEFT: u8 = 0x80;
pub const KEY_RIGHT: u8 = 0x81;
pub const KEY_UP: u8 = 0x82;
pub const KEY_DOWN: u8 = 0x83;
pub const KEY_ESC: u8 = 0x1b;
pub const KEY_TAB: u8 = b'\t';
pub const KEY_CTRL_C: u8 = 0x03;
pub const KEY_CTRL_S: u8 = 0x13;
