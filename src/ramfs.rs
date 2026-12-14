//! 内存文件系统（ramfs）：固定 inode 表 + 固定数据池。
//!
//! 通过 `vfs::FileSystem` 接口挂载到根目录。
//! 文件名最长 32 字节，单文件最大 8KiB，最多 32 个 inode。

#![allow(unsafe_op_in_unsafe_fn)]

use core::ptr::addr_of_mut;

use crate::vfs::{FileId, FileSystem, Stat};

pub const MAX_INODES: usize = 32;
pub use shared::NAME_MAX;
pub const FILE_MAX: usize = 8 * 1024;
const POOL_SIZE: usize = MAX_INODES * FILE_MAX;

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

static mut INODES: [Inode; MAX_INODES] = [EMPTY; MAX_INODES];
static mut POOL: [u8; POOL_SIZE] = [0; POOL_SIZE];

fn inode(i: usize) -> *mut Inode {
    unsafe { (addr_of_mut!(INODES) as *mut Inode).add(i) }
}

fn pool() -> *mut u8 {
    addr_of_mut!(POOL) as *mut u8
}

pub struct RamFs;

/// 初始化根目录，并放一个 /readme.txt
pub fn init() {
    unsafe {
        for i in 0..MAX_INODES {
            *inode(i) = EMPTY;
        }

        let root = inode(0);
        (*root).used = true;
        (*root).is_dir = true;
        (*root).parent = 0;
        (*root).name[0] = b'/';
        (*root).name_len = 1;
    }

    // 有 FAT32 磁盘时，在根目录放一个挂载点占位
    if crate::fat32::mounted() {
        let _ = create(b"/disk", true);
    }

    if let Some(id) = create(b"/readme.txt", false) {
        let msg = b"Welcome to AlanOS, Made With Rust And Heart.\r\n";
        let ino = inode(id);
        unsafe {
            core::ptr::copy_nonoverlapping(msg.as_ptr(), pool().add((*ino).offset), msg.len());
            (*ino).size = msg.len();
        }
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
fn lookup(path: &[u8]) -> Option<usize> {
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

fn unlink(path: &[u8]) -> bool {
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

fn mkdir(path: &[u8]) -> bool {
    create(path, true).is_some()
}

impl FileSystem for RamFs {
    fn lookup(&self, path: &[u8]) -> Option<FileId> {
        lookup(path).map(|i| i as FileId)
    }

    fn create(&self, path: &[u8], dir: bool) -> Option<FileId> {
        create(path, dir).map(|i| i as FileId)
    }

    fn stat(&self, id: FileId) -> Option<Stat> {
        let idx = id as usize;
        if idx >= MAX_INODES {
            return None;
        }
        let ino = inode(idx);
        unsafe {
            if !(*ino).used {
                return None;
            }
            Some(Stat {
                is_dir: (*ino).is_dir,
                size: (*ino).size,
            })
        }
    }

    fn read(&self, id: FileId, offset: usize, buf: &mut [u8]) -> Option<usize> {
        let idx = id as usize;
        if idx >= MAX_INODES {
            return None;
        }
        let ino = inode(idx);
        unsafe {
            if !(*ino).used || (*ino).is_dir {
                return None;
            }
            if offset >= (*ino).size {
                return Some(0);
            }
            let n = ((*ino).size - offset).min(buf.len());
            core::ptr::copy_nonoverlapping(pool().add((*ino).offset + offset), buf.as_mut_ptr(), n);
            Some(n)
        }
    }

    fn write(&self, id: FileId, offset: usize, buf: &[u8]) -> Option<usize> {
        let idx = id as usize;
        if idx >= MAX_INODES {
            return None;
        }
        let ino = inode(idx);
        unsafe {
            if !(*ino).used || (*ino).is_dir {
                return None;
            }
            let pos = offset.min(FILE_MAX);
            let n = buf.len().min(FILE_MAX - pos);
            core::ptr::copy_nonoverlapping(buf.as_ptr(), pool().add((*ino).offset + pos), n);
            let end = pos + n;
            if end > (*ino).size {
                (*ino).size = end;
            }
            Some(n)
        }
    }

    fn truncate(&self, id: FileId) -> bool {
        let idx = id as usize;
        if idx >= MAX_INODES {
            return false;
        }
        let ino = inode(idx);
        unsafe {
            if !(*ino).used || (*ino).is_dir {
                return false;
            }
            (*ino).size = 0;
            true
        }
    }

    fn readdir(&self, id: FileId, index: usize, buf: &mut [u8]) -> Result<Option<usize>, ()> {
        let idx = id as usize;
        if idx >= MAX_INODES {
            return Err(());
        }
        let dir = inode(idx);
        if unsafe { !(*dir).used || !(*dir).is_dir } {
            return Err(());
        }
        let mut seen = 0usize;
        for i in 1..MAX_INODES {
            let c = inode(i);
            unsafe {
                if (*c).used && (*c).parent as usize == idx {
                    if seen == index {
                        let n = ((*c).name_len as usize).min(buf.len());
                        buf[..n].copy_from_slice(&(&(*c).name)[..n]);
                        return Ok(Some(n));
                    }
                    seen += 1;
                }
            }
        }
        Ok(None)
    }

    fn unlink(&self, path: &[u8]) -> bool {
        unlink(path)
    }

    fn mkdir(&self, path: &[u8]) -> bool {
        mkdir(path)
    }
}
