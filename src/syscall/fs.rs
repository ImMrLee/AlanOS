//! 文件相关系统调用：读写、打开关闭、目录操作、cwd。

use shared::Stat;

use super::{user_path, user_slice};
use crate::{console, fd, keyboard, sched, theme, vfs};

/// write(fd, buf, len) -> 写入字节数
pub(super) fn write(file: u64, ptr: u64, len: u64) -> u64 {
    let buf = match user_slice(ptr, len) {
        Some(b) => b,
        None => {
            crate::debug_puts("USER: write bad buffer\r\n");
            return u64::MAX;
        }
    };
    match file {
        1 => console::write(buf),
        2 => {
            console::set_fg(theme::current().error);
            console::write(buf);
            console::reset_fg();
        }
        3 => {
            console::set_fg(theme::current().accent);
            console::write(buf);
            console::reset_fg();
        }
        file if file >= fd::FD_FIRST => {
            let table = unsafe { &mut *sched::current_fds() };
            let (node, pos) = match table.get(file) {
                Some(f) if f.writable() => (f.node, f.pos),
                _ => return u64::MAX,
            };
            return match vfs::write(node, pos, buf) {
                Some(n) => {
                    if let Some(f) = table.get_mut(file) {
                        f.pos = pos + n;
                    }
                    n as u64
                }
                None => u64::MAX,
            };
        }
        _ => {
            crate::debug_puts("USER: write bad fd\r\n");
            return u64::MAX;
        }
    }
    len
}

/// read(fd, buf, len) -> 读到的字节数
pub(super) fn read(file: u64, ptr: u64, len: u64) -> u64 {
    let buf = match user_slice(ptr, len) {
        Some(b) => b,
        None => {
            crate::debug_puts("USER: read bad buffer\r\n");
            return u64::MAX;
        }
    };

    if file >= fd::FD_FIRST {
        let table = unsafe { &mut *sched::current_fds() };
        let (node, pos) = match table.get(file) {
            Some(f) if f.readable() => (f.node, f.pos),
            _ => return u64::MAX,
        };
        let dir = vfs::is_dir(node);
        let read = if dir {
            match vfs::readdir(node, pos, buf) {
                Some(Some(n)) => Some(n),
                Some(None) => Some(0),
                None => None,
            }
        } else {
            vfs::read(node, pos, buf)
        };
        return match read {
            Some(n) => {
                if let Some(f) = table.get_mut(file) {
                    f.pos = if dir { pos + 1 } else { pos + n };
                }
                n as u64
            }
            None => u64::MAX,
        };
    }

    if file != 0 {
        crate::debug_puts("USER: read bad fd\r\n");
        return u64::MAX;
    }
    let first = loop {
        if let Some(c) = keyboard::poll() {
            break c;
        }
        unsafe { core::arch::asm!("sti; hlt; cli") }
    };
    buf[0] = first;
    let mut n = 1;
    while n < buf.len() {
        match keyboard::poll() {
            Some(c) => {
                buf[n] = c;
                n += 1;
            }
            None => break,
        }
    }
    n as u64
}

/// open(path, len, flags) -> fd，失败 u64::MAX
pub(super) fn open(ptr: u64, len: u64, flags: u64) -> u64 {
    let path = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    let flags = flags as u32;
    let cwd = sched::current_cwd();
    let node = match vfs::lookup(cwd, path) {
        Some(n) => n,
        None => {
            if flags & fd::O_CREAT == 0 {
                return u64::MAX;
            }
            match vfs::create(cwd, path, false) {
                Some(n) => n,
                None => return u64::MAX,
            }
        }
    };
    let st = match vfs::stat(node) {
        Some(s) => s,
        None => return u64::MAX,
    };
    if st.is_dir && flags & (fd::O_WRONLY | fd::O_RDWR | fd::O_CREAT | fd::O_TRUNC) != 0 {
        return u64::MAX;
    }
    if !st.is_dir && flags & fd::O_TRUNC != 0 {
        vfs::truncate(node);
    }
    let pos = if flags & fd::O_APPEND != 0 {
        st.size
    } else {
        0
    };
    let table = unsafe { &mut *sched::current_fds() };
    table.alloc(node, pos, flags).unwrap_or(u64::MAX)
}

/// close(fd) -> 0，失败 u64::MAX
pub(super) fn close(file: u64) -> u64 {
    let table = unsafe { &mut *sched::current_fds() };
    if table.close(file) { 0 } else { u64::MAX }
}

/// unlink(path, len) -> 0，失败 u64::MAX
pub(super) fn unlink(ptr: u64, len: u64) -> u64 {
    let path = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    if vfs::unlink(sched::current_cwd(), path) {
        0
    } else {
        u64::MAX
    }
}

/// mkdir(path, len) -> 0，失败 u64::MAX
pub(super) fn mkdir(ptr: u64, len: u64) -> u64 {
    let path = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    if vfs::mkdir(sched::current_cwd(), path) {
        0
    } else {
        u64::MAX
    }
}

/// stat(path, len, buf) -> 0 / u64::MAX
pub(super) fn stat(ptr: u64, len: u64, out: u64) -> u64 {
    let path = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    let size = core::mem::size_of::<Stat>() as u64;
    let buf = match user_slice(out, size) {
        Some(b) => b,
        None => return u64::MAX,
    };
    match vfs::lookup(sched::current_cwd(), path).and_then(vfs::stat) {
        Some(info) => {
            let st = Stat {
                kind: info.is_dir as u32,
                _pad: 0,
                size: info.size as u64,
            };
            let bytes = unsafe {
                core::slice::from_raw_parts(&st as *const Stat as *const u8, size as usize)
            };
            buf[..size as usize].copy_from_slice(bytes);
            0
        }
        None => u64::MAX,
    }
}

/// chdir(path, len) -> 0 / u64::MAX
pub(super) fn chdir(ptr: u64, len: u64) -> u64 {
    let path = match user_path(ptr, len) {
        Some(p) => p,
        None => return u64::MAX,
    };
    let mut abs = [0u8; shared::PATH_MAX];
    let len = match vfs::normalize(sched::current_cwd(), path, &mut abs) {
        Some(n) => n,
        None => return u64::MAX,
    };
    let node = match vfs::lookup(b"/", &abs[..len]) {
        Some(n) => n,
        None => return u64::MAX,
    };
    if !vfs::is_dir(node) {
        return u64::MAX;
    }
    if sched::set_cwd(&abs[..len]) {
        0
    } else {
        u64::MAX
    }
}

/// getcwd(buf, len) -> 长度 / u64::MAX
pub(super) fn getcwd(ptr: u64, len: u64) -> u64 {
    let buf = match user_slice(ptr, len) {
        Some(b) => b,
        None => return u64::MAX,
    };
    let cwd = sched::current_cwd();
    if buf.len() < cwd.len() {
        return u64::MAX;
    }
    buf[..cwd.len()].copy_from_slice(cwd);
    cwd.len() as u64
}
