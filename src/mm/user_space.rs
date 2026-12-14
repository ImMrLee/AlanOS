//! 每进程用户地址空间：私有 PML4/PDPT/PD/PT、页分配、用户栈。

use super::paging::USER_BASE;
use crate::frame;

/// 用户地址空间里已映射的范围：1MiB 程序段 + 16KiB 用户栈
pub(crate) const USER_LIMIT: u64 = 0x0010_4000;

/// 一个进程的页表。内核恒等映射部分与主内核表共享，
/// 用户部分（PML4[1]）是每个进程私有的。
#[derive(Clone, Copy)]
pub(crate) struct UserSpace {
    pub root: u64, // CR3：4 级时是 PML4，5 级时是 PML5
    pub pml4: u64,
    pub pml5: u64, // 4 级时为 0
    pub pdpt: u64,
    pub pd: u64,
    pub pt: u64,
}

pub(crate) const EMPTY_SPACE: UserSpace = UserSpace {
    root: 0,
    pml4: 0,
    pml5: 0,
    pdpt: 0,
    pd: 0,
    pt: 0,
};

static mut KERNEL_ROOT: u64 = 0;
static mut KERNEL_PML4: u64 = 0;
static mut LA57: bool = false;

/// 记住启动时建立的内核页表，后面每个进程都复制它的内核部分
pub(crate) fn init_user_spaces(cr3: u64, la57: bool) {
    unsafe {
        KERNEL_ROOT = cr3;
        KERNEL_PML4 = if la57 {
            let pml5 = cr3 as *const u64;
            core::ptr::read_volatile(pml5) & !0xFFF
        } else {
            cr3
        };
        LA57 = la57;
    }
}

fn alloc_zeroed_page() -> Option<u64> {
    let pa = frame::alloc_frame()? as u64;
    unsafe { core::ptr::write_bytes(pa as *mut u8, 0, 4096) };
    Some(pa)
}

pub(super) fn kernel_pml4() -> u64 {
    unsafe { core::ptr::read(core::ptr::addr_of!(KERNEL_PML4)) }
}

/// 新建一个进程地址空间：复制内核 PML4，再建立私有的用户 PDPT/PD/PT
pub(crate) fn new_user_space() -> Option<UserSpace> {
    unsafe {
        let pml4 = alloc_zeroed_page()?;
        let pdpt = alloc_zeroed_page()?;
        let pd = alloc_zeroed_page()?;
        let pt = alloc_zeroed_page()?;

        // 内核恒等映射、堆、framebuffer 都在 PML4[0]，直接复制整张主表
        core::ptr::copy_nonoverlapping(KERNEL_PML4 as *const u8, pml4 as *mut u8, 4096);

        // PML4[1] -> 本进程用户 PDPT（512GiB 起）
        *(pml4 as *mut u64).add(1) = pdpt | 0x7;
        *(pdpt as *mut u64) = pd | 0x7;
        *(pd as *mut u64) = pt | 0x7;

        let mut space = UserSpace {
            root: pml4,
            pml4,
            pml5: 0,
            pdpt,
            pd,
            pt,
        };

        if LA57 {
            let pml5 = alloc_zeroed_page()?;
            *(pml5 as *mut u64) = pml4 | 0x3;
            space.root = pml5;
            space.pml5 = pml5;
        }

        Some(space)
    }
}

/// 释放一个地址空间。调用前必须已经切走 CR3。
pub(crate) fn free_user_space(space: &UserSpace) {
    if space.pt == 0 {
        return;
    }
    unsafe {
        let pt = space.pt as *const u64;
        for i in 0..512 {
            let e = core::ptr::read_volatile(pt.add(i));
            if e & 1 != 0 {
                frame::free_frame((e & !0xFFF) as usize);
            }
        }
        frame::free_frame(space.pt as usize);
        frame::free_frame(space.pd as usize);
        frame::free_frame(space.pdpt as usize);
        frame::free_frame(space.pml4 as usize);
        if space.pml5 != 0 {
            frame::free_frame(space.pml5 as usize);
        }
    }
}

fn user_pte(space: &UserSpace, va: u64) -> u64 {
    let pt = space.pt as *const u64;
    let idx = ((va - USER_BASE) / 4096) as usize;
    unsafe { core::ptr::read_volatile(pt.add(idx)) }
}

fn map_user_page(space: &UserSpace, va: u64, pa: u64) {
    let pt = space.pt as *mut u64;
    let idx = ((va - USER_BASE) / 4096) as usize;
    unsafe { core::ptr::write_volatile(pt.add(idx), (pa & !0xFFF) | 0x7) }; // P | W | U
}

/// 返回页面的物理地址，以及这个页是不是刚分配的。
pub(super) fn get_or_alloc_page(space: &UserSpace, va: u64) -> Option<(u64, bool)> {
    let pte = user_pte(space, va);
    if pte & 1 != 0 {
        Some((pte & !0xFFF, false))
    } else {
        let frame = frame::alloc_frame()?;
        map_user_page(space, va, frame as u64);
        Some((frame as u64, true))
    }
}

/// 在程序段之后映射 4 个用户栈页，返回栈顶。
pub(crate) fn map_user_stack(space: &UserSpace) -> Option<u64> {
    let base = USER_BASE + 0x0010_0000;
    for i in 0..4u64 {
        let va = base + i * 4096;
        let (pa, is_new) = get_or_alloc_page(space, va)?;
        if is_new {
            unsafe { core::ptr::write_bytes(pa as *mut u8, 0, 4096) };
        }
    }
    Some(base + 4 * 4096)
}
