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

pub use shared::{
    ARG_MAX, FD_FIRST, GFX_BITMAP, GFX_FILL, GFX_TEXT, GfxCmd, KEY_CTRL_C, KEY_CTRL_S, KEY_DOWN,
    KEY_ESC, KEY_LEFT, KEY_RIGHT, KEY_TAB, KEY_UP, MAX_FDS, NAME_MAX, O_APPEND, O_CREAT, O_RDONLY,
    O_RDWR, O_TRUNC, O_WRONLY, PATH_MAX, STAT_DIR, STAT_FILE, SYS_BLINK_GET, SYS_BLINK_SET,
    SYS_CHDIR, SYS_CLEAR, SYS_CLOSE, SYS_CONSOLE_SCALE_GET, SYS_CONSOLE_SCALE_SET, SYS_CURSOR,
    SYS_CURSOR_COL, SYS_EXEC, SYS_EXIT, SYS_GETARG, SYS_GETARGV, SYS_GETCWD, SYS_GETPID, SYS_GFX,
    SYS_HEADER, SYS_MKDIR, SYS_OPEN, SYS_POWEROFF, SYS_PS, SYS_READ, SYS_READ_NB, SYS_REBOOT,
    SYS_SETARG, SYS_SETARGV, SYS_SLEEP_TICKS, SYS_SPAWN, SYS_STAT, SYS_SYSINFO, SYS_THEME_GET,
    SYS_THEME_SET, SYS_TICKS, SYS_TZ_GET, SYS_TZ_SET, SYS_UNLINK, SYS_WAIT, SYS_WRITE, Stat,
    SysInfo, Theme,
};

/// 发起 3 参数系统调用。
///
/// # Safety
/// 调用方必须保证 `n` 是有效的 syscall 编号，且参数符合该调用的约定。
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
    unsafe {
        syscall3(
            SYS_OPEN,
            path.as_ptr() as u64,
            path.len() as u64,
            flags as u64,
        )
    }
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

// ---------------- argv / cwd ----------------

/// 设置当前进程 argv，`args` 是 NUL 分隔的原始字节
pub fn set_argv(args: &[u8]) -> u64 {
    unsafe { syscall3(SYS_SETARGV, args.as_ptr() as u64, args.len() as u64, 0) }
}

/// 读取当前进程 argv 原始字节，返回长度
pub fn get_argv(buf: &mut [u8]) -> u64 {
    unsafe { syscall3(SYS_GETARGV, buf.as_mut_ptr() as u64, buf.len() as u64, 0) }
}

pub fn chdir(path: &[u8]) -> u64 {
    unsafe { syscall3(SYS_CHDIR, path.as_ptr() as u64, path.len() as u64, 0) }
}

/// 读取 cwd，返回长度
pub fn getcwd(buf: &mut [u8]) -> u64 {
    unsafe { syscall3(SYS_GETCWD, buf.as_mut_ptr() as u64, buf.len() as u64, 0) }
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
#[allow(clippy::too_many_arguments)]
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

/// 顶部标题栏：0 = shell，1 = Settings，2 = Text Editor，3 = Games，4 = Files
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
