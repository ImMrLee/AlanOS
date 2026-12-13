//! 内存文件系统（ramfs）：固定 inode 表 + 固定数据池。
//!
//! 路径一律相对根目录，`/a/b` 和 `a/b` 等价。
//! 文件名最长 32 字节，单文件最大 8KiB，最多 32 个 inode。

#![allow(unsafe_op_in_unsafe_fn)]

use core::ptr::addr_of_mut;

pub const MAX_INODES: usize = 32;
pub const NAME_MAX: usize = 32;
pub const FILE_MAX: usize = 8 * 1024;
const POOL_SIZE: usize = MAX_INODES * FILE_MAX;
const MAX_FDS: usize = 16;

/// 文件 fd 从 4 开始，0..=3 留给 stdin/stdout/stderr/绿色输出
pub const FD_FIRST: u64 = 4;

pub const O_RDONLY: u32 = 0;
pub const O_WRONLY: u32 = 1;
pub const O_RDWR: u32 = 2;
pub const O_CREAT: u32 = 0x40;
pub const O_TRUNC: u32 = 0x200;
pub const O_APPEND: u32 = 0x400;

#[derive(Clone, Copy)]
struct Inode {
    used: bool,
    is_dir: bool,
    parent: u16,
    name_len: u8,
    name: [u8; NAME_MAX],
    size: usize,
    offset: usize,
}

const EMPTY: Inode = Inode {
    used: false,
    is_dir: false,
    parent: 0,
    name_len: 0,
    name: [0; NAME_MAX],
    size: 0,
    offset: 0,
};

#[derive(Clone, Copy)]
struct Fd {
    used: bool,
    inode: u16,
    pos: usize,
    flags: u32,
}

const FD_EMPTY: Fd = Fd {
    used: false,
    inode: 0,
    pos: 0,
    flags: 0,
};

static mut INODES: [Inode; MAX_INODES] = [EMPTY; MAX_INODES];
static mut POOL: [u8; POOL_SIZE] = [0; POOL_SIZE];
static mut FDS: [Fd; MAX_FDS] = [FD_EMPTY; MAX_FDS];

fn inode(i: usize) -> *mut Inode {
    unsafe { (addr_of_mut!(INODES) as *mut Inode).add(i) }
}

fn fd(i: usize) -> *mut Fd {
    unsafe { (addr_of_mut!(FDS) as *mut Fd).add(i) }
}

fn pool() -> *mut u8 {
    addr_of_mut!(POOL) as *mut u8
}

/// 初始化根目录，并放一个 /readme.txt
pub fn init() {
    unsafe {
        for i in 0..MAX_INODES {
            *inode(i) = EMPTY;
        }
        for i in 0..MAX_FDS {
            *fd(i) = FD_EMPTY;
        }

        let root = inode(0);
        (*root).used = true;
        (*root).is_dir = true;
        (*root).parent = 0;
        (*root).name[0] = b'/';
        (*root).name_len = 1;
    }

    if let Some(f) = open(b"/readme.txt", O_WRONLY | O_CREAT | O_TRUNC) {
        write_fd(f, b"Welcome to AlanOS, Made With Rust And Heart.\r\n");
        close(f);
    }
}

fn name_eq(ino: *const Inode, name: &[u8]) -> bool {
    unsafe {
        let i = &*ino;
        i.name_len as usize == name.len() && &i.name[..name.len()] == name
    }
}

fn find_child(dir: usize, name: &[u8]) -> Option<usize> {
    for i in 1..MAX_INODES {
        let ino = inode(i);
        unsafe {
            if (*ino).used && (*ino).parent as usize == dir && name_eq(ino, name) {
                return Some(i);
            }
        }
    }
    None
}

/// 解析路径，返回 inode 下标；不存在返回 None
pub fn lookup(path: &[u8]) -> Option<usize> {
    let mut cur = 0usize;
    let mut i = 0usize;
    while i < path.len() {
        while i < path.len() && path[i] == b'/' {
            i += 1;
        }
        let start = i;
        while i < path.len() && path[i] != b'/' {
            i += 1;
        }
        if start == i {
            break;
        }
        let comp = &path[start..i];
        if comp == b"." {
            continue;
        }
        if comp == b".." {
            cur = unsafe { (*inode(cur)).parent as usize };
            continue;
        }
        if comp.len() > NAME_MAX || !unsafe { (*inode(cur)).is_dir } {
            return None;
        }
        cur = find_child(cur, comp)?;
    }
    Some(cur)
}

/// 把路径拆成 (父目录 inode, 最后一段名字)
fn split_path(path: &[u8]) -> Option<(usize, &[u8])> {
    let mut end = path.len();
    while end > 0 && path[end - 1] == b'/' {
        end -= 1;
    }
    if end == 0 {
        return None;
    }
    let path = &path[..end];
    let slash = path.iter().rposition(|&c| c == b'/');
    let (dir, name) = match slash {
        Some(i) => (&path[..i], &path[i + 1..]),
        None => (&path[..0], path),
    };
    Some((lookup(dir)?, name))
}

fn create(path: &[u8], is_dir: bool) -> Option<usize> {
    let (dir, name) = split_path(path)?;
    if name.is_empty() || name.len() > NAME_MAX || name == b"." || name == b".." {
        return None;
    }
    if !unsafe { (*inode(dir)).is_dir } || find_child(dir, name).is_some() {
        return None;
    }

    for i in 1..MAX_INODES {
        let ino = inode(i);
        unsafe {
            if (*ino).used {
                continue;
            }
            *ino = EMPTY;
            (*ino).used = true;
            (*ino).is_dir = is_dir;
            (*ino).parent = dir as u16;
            (*ino).name_len = name.len() as u8;
            (&mut (*ino).name)[..name.len()].copy_from_slice(name);
            (*ino).offset = i * FILE_MAX;
            return Some(i);
        }
    }
    None
}

pub fn mkdir(path: &[u8]) -> bool {
    create(path, true).is_some()
}

pub fn unlink(path: &[u8]) -> bool {
    let Some(idx) = lookup(path) else {
        return false;
    };
    if idx == 0 {
        return false;
    }

    let ino = inode(idx);
    unsafe {
        if (*ino).is_dir {
            for i in 1..MAX_INODES {
                let c = inode(i);
                if (*c).used && (*c).parent as usize == idx {
                    return false;
                }
            }
        }
        (*ino).used = false;
        (*ino).size = 0;
        (*ino).name_len = 0;
    }
    true
}

/// 返回 (是否目录, 文件大小)
pub fn stat(path: &[u8]) -> Option<(bool, usize)> {
    let idx = lookup(path)?;
    let ino = inode(idx);
    unsafe { Some(((*ino).is_dir, (*ino).size)) }
}

pub fn open(path: &[u8], flags: u32) -> Option<u64> {
    let idx = match lookup(path) {
        Some(i) => i,
        None => {
            if flags & O_CREAT == 0 {
                return None;
            }
            create(path, false)?
        }
    };

    let ino = inode(idx);
    unsafe {
        if (*ino).is_dir && flags & (O_WRONLY | O_RDWR | O_CREAT | O_TRUNC) != 0 {
            return None;
        }
        if !(*ino).is_dir && flags & O_TRUNC != 0 {
            (*ino).size = 0;
        }
    }

    let slot = (0..MAX_FDS).find(|&i| unsafe { !(*fd(i)).used })?;
    let pos = if flags & O_APPEND != 0 {
        unsafe { (*ino).size }
    } else {
        0
    };
    unsafe {
        *fd(slot) = Fd {
            used: true,
            inode: idx as u16,
            pos,
            flags,
        };
    }
    Some(FD_FIRST + slot as u64)
}

pub fn close(fd_no: u64) -> bool {
    if fd_no < FD_FIRST {
        return false;
    }
    let slot = (fd_no - FD_FIRST) as usize;
    if slot >= MAX_FDS {
        return false;
    }
    let f = fd(slot);
    unsafe {
        if !(*f).used {
            return false;
        }
        *f = FD_EMPTY;
    }
    true
}

/// 读文件或目录。目录每一次读返回一个子项名字，读完后返回 0。
pub fn read_fd(fd_no: u64, buf: &mut [u8]) -> Option<usize> {
    if fd_no < FD_FIRST {
        return None;
    }
    let slot = (fd_no - FD_FIRST) as usize;
    if slot >= MAX_FDS {
        return None;
    }

    let f = fd(slot);
    unsafe {
        if !(*f).used {
            return None;
        }
        if (*f).flags & 3 == O_WRONLY {
            return None;
        }
        let idx = (*f).inode as usize;
        let ino = inode(idx);

        if (*ino).is_dir {
            let mut seen = 0usize;
            for i in 1..MAX_INODES {
                let c = inode(i);
                if (*c).used && (*c).parent as usize == idx {
                    if seen == (*f).pos {
                        let n = ((*c).name_len as usize).min(buf.len());
                        buf[..n].copy_from_slice(&(&(*c).name)[..n]);
                        (*f).pos += 1;
                        return Some(n);
                    }
                    seen += 1;
                }
            }
            return Some(0);
        }

        let size = (*ino).size;
        let pos = (*f).pos;
        if pos >= size {
            return Some(0);
        }
        let n = (size - pos).min(buf.len());
        core::ptr::copy_nonoverlapping(pool().add((*ino).offset + pos), buf.as_mut_ptr(), n);
        (*f).pos = pos + n;
        Some(n)
    }
}

pub fn write_fd(fd_no: u64, buf: &[u8]) -> Option<usize> {
    if fd_no < FD_FIRST {
        return None;
    }
    let slot = (fd_no - FD_FIRST) as usize;
    if slot >= MAX_FDS {
        return None;
    }

    let f = fd(slot);
    unsafe {
        if !(*f).used {
            return None;
        }
        if (*f).flags & 3 == O_RDONLY {
            return None;
        }
        let ino = inode((*f).inode as usize);
        if (*ino).is_dir {
            return None;
        }
        let pos = (*f).pos.min(FILE_MAX);
        let n = buf.len().min(FILE_MAX - pos);
        core::ptr::copy_nonoverlapping(buf.as_ptr(), pool().add((*ino).offset + pos), n);
        (*f).pos = pos + n;
        if (*f).pos > (*ino).size {
            (*ino).size = (*f).pos;
        }
        Some(n)
    }
}
