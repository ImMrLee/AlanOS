//! 物理页帧分配器：用位图管理 4KiB 页帧。
//!
//! 位图大小按 64GiB 内存设计（16M 个页帧，2MiB 位图）。
//! 初始化时把 UEFI 内存图里所有 EfiConventionalMemory 的页帧标记为空闲，
//! 其余（内核镜像、页表、用户页、内存图缓冲区等）保持占用。

use crate::efi::EfiMemoryDescriptor;

const PAGE: usize = 4096;
const MAX_FRAMES: usize = 16 * 1024 * 1024; // 64 GiB
const BITMAP_WORDS: usize = MAX_FRAMES / 64;
const LOW_RESERVED: usize = 0x100; // 保留前 1MiB

struct Globals {
    bitmap: [u64; BITMAP_WORDS],
    frame_count: usize,
    hint: usize,
}

struct SyncCell<T>(core::cell::UnsafeCell<T>);
unsafe impl<T> Sync for SyncCell<T> {}

static FRAME: SyncCell<Globals> = SyncCell(core::cell::UnsafeCell::new(Globals {
    bitmap: [0; BITMAP_WORDS], // 全 0 放 .bss，init 时再置为全占用
    frame_count: 0,
    hint: 0,
}));

fn g() -> *mut Globals {
    FRAME.0.get()
}

pub fn init(map: *const EfiMemoryDescriptor, bytes: usize, desc_size: usize) {
    if desc_size < core::mem::size_of::<EfiMemoryDescriptor>() {
        return;
    }
    let g = g();
    unsafe {
        for w in (*g).bitmap.iter_mut() {
            *w = u64::MAX;
        }
        (*g).frame_count = 0;
        (*g).hint = 0;

        let count = bytes / desc_size;
        for i in 0..count {
            let d = (map as *const u8).add(i * desc_size) as *const EfiMemoryDescriptor;
            if (*d).type_ != 7 {
                continue; // 只使用 EfiConventionalMemory
            }
            let start = (*d).physical_start as usize;
            let end = start + (*d).number_of_pages as usize * PAGE;
            let first = core::cmp::max(start / PAGE, LOW_RESERVED);
            let last = core::cmp::min(end / PAGE, MAX_FRAMES);
            for f in first..last {
                (*g).bitmap[f / 64] &= !(1u64 << (f % 64));
            }
            if last > (*g).frame_count {
                (*g).frame_count = last;
            }
        }
    }
}

unsafe fn try_from(g: *mut Globals, start: usize, end: usize, n: usize) -> Option<usize> {
    unsafe {
        let mut run = 0usize;
        let mut i = start;
        while i < end {
            if (*g).bitmap[i / 64] & (1u64 << (i % 64)) == 0 {
                run += 1;
                if run == n {
                    let first = i + 1 - n;
                    for f in first..=i {
                        (*g).bitmap[f / 64] |= 1u64 << (f % 64);
                    }
                    return Some(first * PAGE);
                }
            } else {
                run = 0;
            }
            i += 1;
        }
        None
    }
}

/// 分配连续 n 个页帧，返回物理起始地址
pub fn alloc_frames(n: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    let g = g();
    unsafe {
        let total = (*g).frame_count;
        if total == 0 || n > total {
            return None;
        }

        let hint = (*g).hint.min(total);
        if let Some(a) = try_from(g, hint, total, n) {
            (*g).hint = a / PAGE + n;
            return Some(a);
        }
        if let Some(a) = try_from(g, 0, hint, n) {
            (*g).hint = a / PAGE + n;
            return Some(a);
        }
        None
    }
}

pub fn alloc_frame() -> Option<usize> {
    alloc_frames(1)
}

pub fn free_frame(addr: usize) {
    let f = addr / PAGE;
    let g = g();
    unsafe {
        if f < (*g).frame_count {
            (*g).bitmap[f / 64] &= !(1u64 << (f % 64));
            if f < (*g).hint {
                (*g).hint = f;
            }
        }
    }
}

pub fn free_count() -> usize {
    let g = g();
    unsafe {
        let mut c = 0usize;
        let words = (*g).frame_count / 64;
        for w in 0..words {
            c += (*g).bitmap[w].count_zeros() as usize;
        }
        let rem = (*g).frame_count % 64;
        if rem != 0 {
            let mask = (1u64 << rem) - 1;
            c += ((*g).bitmap[words] & mask).count_zeros() as usize;
        }
        c
    }
}
