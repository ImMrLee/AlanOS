//! 用户态系统调用封装。
//!
//! 内核 ABI：
//!   rax = sysno, rdi = a0, rsi = a1, rdx = a2, 返回值在 rax
//!
//! `syscall` 会破坏 rcx / r11（返回地址和 RFLAGS），内核分发器还会用掉
//! rdx / r8 / r9 / r10，所以全部声明为 clobber。

#![allow(dead_code)]

pub const STDIN: u64 = 0;
pub const STDOUT: u64 = 1;
pub const STDERR: u64 = 2;
pub const STDOUT_GREEN: u64 = 3;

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

pub const GFX_FILL: u32 = 0;
pub const GFX_TEXT: u32 = 1;
pub const GFX_BITMAP: u32 = 2;

/// 必须和内核 `src/main.rs` 的 `GfxCmd` 完全一致
#[repr(C)]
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

/// 方向键在 read() 缓冲区里的编码
pub const KEY_LEFT: u8 = 0x80;
pub const KEY_RIGHT: u8 = 0x81;
pub const KEY_UP: u8 = 0x82;
pub const KEY_DOWN: u8 = 0x83;

/// 文件 fd 从 4 开始，0..=3 是控制台和键盘
pub const FD_FIRST: u64 = 4;

/// 文件名最大长度，和内核 ramfs 一致
pub const NAME_MAX: usize = 32;

pub const O_RDONLY: u32 = 0;
pub const O_WRONLY: u32 = 1;
pub const O_RDWR: u32 = 2;
pub const O_CREAT: u32 = 0x40;
pub const O_TRUNC: u32 = 0x200;
pub const O_APPEND: u32 = 0x400;

/// 必须和内核 `src/main.rs` 的 `SysInfo` 完全一致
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

#[inline(always)]
pub unsafe fn syscall3(n: u64, a0: u64, a1: u64, a2: u64) -> u64 {
    let ret: u64;
    unsafe {
        core::arch::asm!(
            "syscall",
            inlateout("rax") n => ret,
            inlateout("rdi") a0 => _,
            inlateout("rsi") a1 => _,
            inlateout("rdx") a2 => _,
            lateout("rcx") _,
            lateout("r8") _,
            lateout("r9") _,
            lateout("r10") _,
            lateout("r11") _,
        );
    }
    ret
}

/// write(fd, buf) -> 写入字节数，失败返回 u64::MAX
pub fn write(fd: u64, buf: &[u8]) -> u64 {
    unsafe { syscall3(SYS_WRITE, fd, buf.as_ptr() as u64, buf.len() as u64) }
}

/// read(fd, buf) -> 读到的字节数，失败返回 u64::MAX
pub fn read(fd: u64, buf: &mut [u8]) -> u64 {
    unsafe { syscall3(SYS_READ, fd, buf.as_mut_ptr() as u64, buf.len() as u64) }
}

pub fn exit(code: u64) -> ! {
    unsafe { syscall3(SYS_EXIT, code, 0, 0) };
    loop {
        core::hint::spin_loop();
    }
}

pub fn clear() {
    unsafe { syscall3(SYS_CLEAR, 0, 0, 0) };
}

pub fn sysinfo(info: &mut SysInfo) -> u64 {
    unsafe {
        syscall3(
            SYS_SYSINFO,
            info as *mut SysInfo as u64,
            core::mem::size_of::<SysInfo>() as u64,
            0,
        )
    }
}

pub fn reboot() -> ! {
    unsafe { syscall3(SYS_REBOOT, 0, 0, 0) };
    loop {
        core::hint::spin_loop();
    }
}

pub fn poweroff() -> ! {
    unsafe { syscall3(SYS_POWEROFF, 0, 0, 0) };
    loop {
        core::hint::spin_loop();
    }
}

// ---------------- 文件 ----------------

/// open(path, flags) -> fd，失败返回 u64::MAX
pub fn open(path: &[u8], flags: u32) -> u64 {
    unsafe { syscall3(SYS_OPEN, path.as_ptr() as u64, path.len() as u64, flags as u64) }
}

pub fn close(fd: u64) -> u64 {
    unsafe { syscall3(SYS_CLOSE, fd, 0, 0) }
}

pub fn unlink(path: &[u8]) -> u64 {
    unsafe { syscall3(SYS_UNLINK, path.as_ptr() as u64, path.len() as u64, 0) }
}

pub fn mkdir(path: &[u8]) -> u64 {
    unsafe { syscall3(SYS_MKDIR, path.as_ptr() as u64, path.len() as u64, 0) }
}

// ---------------- 实时输入 / 时间 ----------------

/// 非阻塞读；当前没有输入时返回 0
pub fn read_nb(fd: u64, buf: &mut [u8]) -> u64 {
    unsafe { syscall3(SYS_READ_NB, fd, buf.as_mut_ptr() as u64, buf.len() as u64) }
}

/// 睡 n 个 10ms tick；期间定时器和其他进程继续运行
pub fn sleep_ticks(n: u64) -> u64 {
    unsafe { syscall3(SYS_SLEEP_TICKS, n, 0, 0) }
}

pub fn ticks() -> u64 {
    unsafe { syscall3(SYS_TICKS, 0, 0, 0) }
}

// ---------------- 时区 ----------------

/// 当前整小时 UTC 时差，例如 +8
pub fn tz_get() -> i32 {
    unsafe { syscall3(SYS_TZ_GET, 0, 0, 0) as i64 as i32 }
}

/// 设置整小时 UTC 时差，范围 -12..=14
pub fn tz_set(hours: i32) -> u64 {
    unsafe { syscall3(SYS_TZ_SET, hours as i64 as u64, 0, 0) }
}

// ---------------- 文件信息 ----------------

/// 必须和内核 `src/main.rs` 的 `Stat` 完全一致
#[repr(C)]
pub struct Stat {
    pub kind: u32,
    pub _pad: u32,
    pub size: u64,
}

pub const STAT_FILE: u32 = 0;
pub const STAT_DIR: u32 = 1;

impl Stat {
    pub const ZERO: Stat = Stat {
        kind: 0,
        _pad: 0,
        size: 0,
    };
}

/// 取路径信息，成功返回 0
pub fn stat(path: &[u8], out: &mut Stat) -> u64 {
    unsafe {
        syscall3(
            SYS_STAT,
            path.as_ptr() as u64,
            path.len() as u64,
            out as *mut Stat as u64,
        )
    }
}

// ---------------- 主题 / 控制台设置 ----------------

/// 必须和内核 `src/theme.rs` 的 `Theme` 完全一致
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

/// 取当前主题，返回主题编号
pub fn theme_get(th: &mut Theme) -> u64 {
    unsafe {
        syscall3(
            SYS_THEME_GET,
            th as *mut Theme as u64,
            core::mem::size_of::<Theme>() as u64,
            0,
        )
    }
}

pub fn theme_set(index: u64) -> u64 {
    unsafe { syscall3(SYS_THEME_SET, index, 0, 0) }
}

pub fn blink_set(ticks: u64) -> u64 {
    unsafe { syscall3(SYS_BLINK_SET, ticks, 0, 0) }
}

pub fn blink_get() -> u64 {
    unsafe { syscall3(SYS_BLINK_GET, 0, 0, 0) }
}

pub fn console_scale_set(scale: u64) -> u64 {
    unsafe { syscall3(SYS_CONSOLE_SCALE_SET, scale, 0, 0) }
}

pub fn console_scale_get() -> u64 {
    unsafe { syscall3(SYS_CONSOLE_SCALE_GET, 0, 0, 0) }
}

// ---------------- 进程 ----------------

/// 启动一个内核内嵌的程序，返回新进程 pid
pub fn spawn(name: &[u8]) -> u64 {
    unsafe { syscall3(SYS_SPAWN, name.as_ptr() as u64, name.len() as u64, 0) }
}

/// 用新程序替换当前进程映像；成功不返回，失败返回 u64::MAX
pub fn exec(name: &[u8]) -> u64 {
    unsafe { syscall3(SYS_EXEC, name.as_ptr() as u64, name.len() as u64, 0) }
}

/// 等待子进程退出，返回退出码
pub fn wait(pid: u64) -> u64 {
    unsafe { syscall3(SYS_WAIT, pid, 0, 0) }
}

pub fn getpid() -> u64 {
    unsafe { syscall3(SYS_GETPID, 0, 0, 0) }
}

/// 让内核打印进程表
pub fn ps() {
    unsafe { syscall3(SYS_PS, 0, 0, 0) };
}

// ---------------- 控制台光标 ----------------

pub fn cursor(on: bool) {
    unsafe { syscall3(SYS_CURSOR, on as u64, 0, 0) };
}

pub fn cursor_col(col: u64) {
    unsafe { syscall3(SYS_CURSOR_COL, col, 0, 0) };
}

// ---------------- 用户态绘图 ----------------

fn gfx(cmd: &GfxCmd) -> u64 {
    unsafe {
        syscall3(
            SYS_GFX,
            cmd as *const GfxCmd as u64,
            core::mem::size_of::<GfxCmd>() as u64,
            0,
        )
    }
}

pub fn fill_rect(x: i32, y: i32, w: u32, h: u32, rgb: u32) {
    let cmd = GfxCmd {
        op: GFX_FILL,
        x,
        y,
        w,
        h,
        scale: 1,
        fg: rgb & 0xFF_FFFF,
        bg: 0,
        ptr: 0,
        len: 0,
    };
    gfx(&cmd);
}

pub fn text(x: i32, y: i32, scale: u32, fg: u32, bg: u32, s: &[u8]) {
    let cmd = GfxCmd {
        op: GFX_TEXT,
        x,
        y,
        w: 0,
        h: 0,
        scale,
        fg: fg & 0xFF_FFFF,
        bg: bg & 0xFF_FFFF,
        ptr: s.as_ptr() as u64,
        len: s.len() as u64,
    };
    gfx(&cmd);
}

/// bits 每行 `(w + 7) / 8` 字节，最高位是最左像素
pub fn bitmap(x: i32, y: i32, w: u32, h: u32, scale: u32, fg: u32, bg: u32, bits: &[u8]) {
    let cmd = GfxCmd {
        op: GFX_BITMAP,
        x,
        y,
        w,
        h,
        scale,
        fg: fg & 0xFF_FFFF,
        bg: bg & 0xFF_FFFF,
        ptr: bits.as_ptr() as u64,
        len: bits.len() as u64,
    };
    gfx(&cmd);
}

/// 顶部标题栏：0 = shell，1 = Settings，2 = Text Editor，3 = Games
pub fn header(mode: u32) {
    unsafe { syscall3(SYS_HEADER, mode as u64, 0, 0) };
}

// ---------------- 进程参数 ----------------

/// 给随后 spawn 的子进程设置一个参数字符串
pub fn set_arg(s: &[u8]) -> u64 {
    unsafe { syscall3(SYS_SETARG, s.as_ptr() as u64, s.len() as u64, 0) }
}

/// 读取当前进程的参数，返回字节数（0 表示没有参数）
pub fn get_arg(buf: &mut [u8]) -> u64 {
    unsafe { syscall3(SYS_GETARG, buf.as_mut_ptr() as u64, buf.len() as u64, 0) }
}

// ---------------- 输出小工具 ----------------

pub fn print(s: &[u8]) {
    write(STDOUT, s);
}

pub fn print_dec(mut n: u64) {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        while n > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    print(&buf[i..]);
}

pub fn print_hex(n: u64) {
    let mut buf = [0u8; 18];
    buf[0] = b'0';
    buf[1] = b'x';
    let mut i = 2;
    let mut started = false;
    for shift in (0..16).rev() {
        let d = ((n >> (shift * 4)) & 0xF) as u8;
        if d != 0 {
            started = true;
        }
        if started || shift == 0 {
            buf[i] = if d < 10 { b'0' + d } else { b'a' + d - 10 };
            i += 1;
        }
    }
    print(&buf[..i]);
}
