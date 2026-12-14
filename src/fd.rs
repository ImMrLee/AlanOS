//! 每进程文件描述符表。

use crate::vfs::{NODE_NONE, Node};

pub use shared::{FD_FIRST, MAX_FDS, O_APPEND, O_CREAT, O_RDONLY, O_RDWR, O_TRUNC, O_WRONLY};

#[derive(Clone, Copy)]
pub struct Fd {
    pub used: bool,
    pub node: Node,
    pub pos: usize,
    pub flags: u32,
}

pub const FD_EMPTY: Fd = Fd {
    used: false,
    node: NODE_NONE,
    pos: 0,
    flags: 0,
};

impl Fd {
    pub fn readable(&self) -> bool {
        self.flags & 3 != O_WRONLY
    }

    pub fn writable(&self) -> bool {
        self.flags & 3 != O_RDONLY
    }
}

#[derive(Clone, Copy)]
pub struct FdTable {
    pub items: [Fd; MAX_FDS],
}

impl FdTable {
    pub const fn new() -> FdTable {
        FdTable {
            items: [FD_EMPTY; MAX_FDS],
        }
    }

    pub fn alloc(&mut self, node: Node, pos: usize, flags: u32) -> Option<u64> {
        for (i, slot) in self.items.iter_mut().enumerate() {
            if !slot.used {
                *slot = Fd {
                    used: true,
                    node,
                    pos,
                    flags,
                };
                return Some(FD_FIRST + i as u64);
            }
        }
        None
    }

    pub fn get(&self, fd: u64) -> Option<&Fd> {
        if fd < FD_FIRST {
            return None;
        }
        let i = (fd - FD_FIRST) as usize;
        let f = self.items.get(i)?;
        if f.used { Some(f) } else { None }
    }

    pub fn get_mut(&mut self, fd: u64) -> Option<&mut Fd> {
        if fd < FD_FIRST {
            return None;
        }
        let i = (fd - FD_FIRST) as usize;
        let f = self.items.get_mut(i)?;
        if f.used { Some(f) } else { None }
    }

    pub fn close(&mut self, fd: u64) -> bool {
        match self.get_mut(fd) {
            Some(f) => {
                *f = FD_EMPTY;
                true
            }
            None => false,
        }
    }
}
