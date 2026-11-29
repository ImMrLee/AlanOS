//! 内核堆：首次适配 + 前后合并的空闲链表分配器。
//!
//! 每个块头部 16 字节：size（低 bit 为 1 表示已用，块大小是 16 的倍数）+ next。
//! 由于头部 16 字节、块按 16 字节对齐，返回给调用者的地址天然 16 字节对齐，
//! 因此只支持 align <= 16 的分配（内核里足够用）。

use core::alloc::{GlobalAlloc, Layout};
use core::cell::UnsafeCell;
use core::ptr;

const HEADER: usize = 16;
const MIN_SPLIT: usize = 32;

#[repr(C)]
struct Block {
    size: usize,
    next: *mut Block,
}

struct HeapState {
    head: *mut Block,
    start: usize,
    end: usize,
}

struct SyncCell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for SyncCell<T> {}

static HEAP: SyncCell<HeapState> = SyncCell(UnsafeCell::new(HeapState {
    head: ptr::null_mut(),
    start: 0,
    end: 0,
}));

fn state() -> *mut HeapState {
    HEAP.0.get()
}

pub fn init(start: usize, size: usize) {
    let size = size & !0xF;
    if size < HEADER + 16 {
        return;
    }
    let s = state();
    unsafe {
        let h = start as *mut Block;
        (*h).size = size; // 低 bit 0 = 空闲
        (*h).next = ptr::null_mut();
        (*s).head = h;
        (*s).start = start;
        (*s).end = start + size;
    }
}

fn align_up(x: usize, a: usize) -> usize {
    (x + a - 1) & !(a - 1)
}

pub unsafe fn alloc(layout: Layout) -> *mut u8 {
    unsafe {
        let s = state();
        if (*s).head.is_null() {
            return ptr::null_mut();
        }
        if layout.align() > 16 {
            return ptr::null_mut();
        }

        let need = match layout.size().checked_add(HEADER) {
            Some(n) => align_up(n, 16).max(HEADER + 16),
            None => return ptr::null_mut(),
        };

        let mut cur = (*s).head;
        while !cur.is_null() {
            let raw = (*cur).size;
            let bsize = raw & !1;
            if (raw & 1) == 0 && bsize >= need {
                if bsize - need >= MIN_SPLIT {
                    let nb = cur.cast::<u8>().add(need).cast::<Block>();
                    (*nb).size = bsize - need; // 空闲
                    (*nb).next = (*cur).next;
                    (*cur).next = nb;
                    (*cur).size = need | 1; // 已用
                } else {
                    (*cur).size = bsize | 1;
                }
                return cur.cast::<u8>().add(HEADER);
            }
            cur = (*cur).next;
        }
        ptr::null_mut()
    }
}

pub unsafe fn dealloc(p: *mut u8) {
    unsafe {
        if p.is_null() {
            return;
        }
        let b = p.sub(HEADER).cast::<Block>();
        (*b).size &= !1; // 标记空闲

        // 与后一块合并
        let next = (*b).next;
        if !next.is_null() && ((*next).size & 1) == 0 {
            (*b).size = ((*b).size & !1) + ((*next).size & !1);
            (*b).next = (*next).next;
        }

        // 找到前一块并合并
        let s = state();
        let mut prev: *mut Block = ptr::null_mut();
        let mut cur = (*s).head;
        let mut found = false;
        while !cur.is_null() {
            if cur == b {
                found = true;
                break;
            }
            prev = cur;
            cur = (*cur).next;
        }

        if found && !prev.is_null() && ((*prev).size & 1) == 0 {
            (*prev).size = ((*prev).size & !1) + ((*b).size & !1);
            (*prev).next = (*b).next;
        }
    }
}

pub struct KernelAllocator;

unsafe impl GlobalAlloc for KernelAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        unsafe { alloc(layout) }
    }

    unsafe fn dealloc(&self, p: *mut u8, _layout: Layout) {
        unsafe { dealloc(p) }
    }
}
