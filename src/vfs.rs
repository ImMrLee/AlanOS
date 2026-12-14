//! 虚拟文件系统（VFS）层。
//!
//! 当前只有 ramfs 一个后端，但接口按多后端设计：
//! - 路径先相对于进程 cwd 归一化
//! - 按最长挂载前缀选择文件系统
//! - 文件描述符表按进程保存（见 `fd.rs`）

#![allow(unsafe_op_in_unsafe_fn)]

pub use shared::PATH_MAX;
pub type FileId = u64;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Node {
    pub fs: usize,
    pub id: FileId,
}

pub const NODE_NONE: Node = Node { fs: 0, id: 0 };

#[derive(Clone, Copy)]
pub struct Stat {
    pub is_dir: bool,
    pub size: usize,
}

pub trait FileSystem: Sync {
    fn lookup(&self, path: &[u8]) -> Option<FileId>;
    fn create(&self, path: &[u8], dir: bool) -> Option<FileId>;
    fn stat(&self, id: FileId) -> Option<Stat>;
    fn read(&self, id: FileId, offset: usize, buf: &mut [u8]) -> Option<usize>;
    fn write(&self, id: FileId, offset: usize, buf: &[u8]) -> Option<usize>;
    fn truncate(&self, id: FileId) -> bool;
    fn readdir(&self, id: FileId, index: usize, buf: &mut [u8]) -> Result<Option<usize>, ()>;
    fn unlink(&self, path: &[u8]) -> bool;
    fn mkdir(&self, path: &[u8]) -> bool;
}

pub struct Mount {
    pub prefix: &'static [u8],
    pub fs: &'static dyn FileSystem,
}

static RAMFS: crate::ramfs::RamFs = crate::ramfs::RamFs;

static MOUNTS: &[Mount] = &[
    Mount {
        prefix: b"/disk",
        fs: &crate::fat32::FAT32,
    },
    Mount {
        prefix: b"/",
        fs: &RAMFS,
    },
];

fn fs_at(index: usize) -> Option<&'static dyn FileSystem> {
    MOUNTS.get(index).map(|m| m.fs)
}

/// 把 cwd + path 归一化成绝对路径，处理 `.`、`..` 和重复 `/`
pub fn normalize(cwd: &[u8], path: &[u8], out: &mut [u8; PATH_MAX]) -> Option<usize> {
    let mut len: usize;
    if path.first() == Some(&b'/') || cwd.is_empty() || cwd[0] != b'/' {
        out[0] = b'/';
        len = 1;
    } else {
        if cwd.len() > PATH_MAX {
            return None;
        }
        out[..cwd.len()].copy_from_slice(cwd);
        len = cwd.len();
    }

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
            while len > 1 && out[len - 1] != b'/' {
                len -= 1;
            }
            if len > 1 {
                len -= 1;
            }
            continue;
        }
        if len == 1 {
            if 1 + comp.len() > PATH_MAX {
                return None;
            }
            out[1..1 + comp.len()].copy_from_slice(comp);
            len = 1 + comp.len();
        } else {
            if len + 1 + comp.len() > PATH_MAX {
                return None;
            }
            out[len] = b'/';
            len += 1;
            out[len..len + comp.len()].copy_from_slice(comp);
            len += comp.len();
        }
    }
    Some(len)
}

fn mount_for(abs: &[u8]) -> Option<(usize, usize)> {
    let mut best: Option<(usize, usize)> = None;
    for (i, m) in MOUNTS.iter().enumerate() {
        let p = m.prefix;
        let ok =
            p == b"/" || (abs.starts_with(p) && (abs.len() == p.len() || abs[p.len()] == b'/'));
        if ok && best.is_none_or(|(_, l)| p.len() > l) {
            best = Some((i, p.len()));
        }
    }
    best
}

fn rel_slice(abs: &[u8; PATH_MAX], len: usize, index: usize) -> &[u8] {
    let plen = MOUNTS[index].prefix.len();
    if plen == 1 {
        &abs[..len]
    } else if len == plen {
        b"/"
    } else {
        &abs[plen..len]
    }
}

pub fn lookup(cwd: &[u8], path: &[u8]) -> Option<Node> {
    let mut abs = [0u8; PATH_MAX];
    let len = normalize(cwd, path, &mut abs)?;
    let (index, _) = mount_for(&abs[..len])?;
    let rel = rel_slice(&abs, len, index);
    let id = fs_at(index)?.lookup(rel)?;
    Some(Node { fs: index, id })
}

pub fn create(cwd: &[u8], path: &[u8], dir: bool) -> Option<Node> {
    let mut abs = [0u8; PATH_MAX];
    let len = normalize(cwd, path, &mut abs)?;
    let (index, _) = mount_for(&abs[..len])?;
    let rel = rel_slice(&abs, len, index);
    let id = fs_at(index)?.create(rel, dir)?;
    Some(Node { fs: index, id })
}

pub fn stat(node: Node) -> Option<Stat> {
    fs_at(node.fs)?.stat(node.id)
}

pub fn is_dir(node: Node) -> bool {
    stat(node).map(|s| s.is_dir).unwrap_or(false)
}

pub fn read(node: Node, offset: usize, buf: &mut [u8]) -> Option<usize> {
    fs_at(node.fs)?.read(node.id, offset, buf)
}

pub fn write(node: Node, offset: usize, buf: &[u8]) -> Option<usize> {
    fs_at(node.fs)?.write(node.id, offset, buf)
}

pub fn truncate(node: Node) -> bool {
    fs_at(node.fs)
        .map(|fs| fs.truncate(node.id))
        .unwrap_or(false)
}

pub fn readdir(node: Node, index: usize, buf: &mut [u8]) -> Option<Option<usize>> {
    fs_at(node.fs)?.readdir(node.id, index, buf).ok()
}

pub fn unlink(cwd: &[u8], path: &[u8]) -> bool {
    let mut abs = [0u8; PATH_MAX];
    let Some(len) = normalize(cwd, path, &mut abs) else {
        return false;
    };
    let Some((index, _)) = mount_for(&abs[..len]) else {
        return false;
    };
    let rel = rel_slice(&abs, len, index);
    fs_at(index).map(|fs| fs.unlink(rel)).unwrap_or(false)
}

pub fn mkdir(cwd: &[u8], path: &[u8]) -> bool {
    let mut abs = [0u8; PATH_MAX];
    let Some(len) = normalize(cwd, path, &mut abs) else {
        return false;
    };
    let Some((index, _)) = mount_for(&abs[..len]) else {
        return false;
    };
    let rel = rel_slice(&abs, len, index);
    fs_at(index).map(|fs| fs.mkdir(rel)).unwrap_or(false)
}
