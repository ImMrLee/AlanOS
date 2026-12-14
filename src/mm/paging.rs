//! 内核页表：恒等映射、framebuffer 缓存属性、LAPIC 区域、PCI MMIO 别名。

use core::ptr::{addr_of, addr_of_mut};

use crate::frame;

/// 恒等映射覆盖 0..512GiB（512 个 1GiB 的 PD）
const PD_COUNT: usize = 512;
const TOTAL_PAGES: usize = 2 + PD_COUNT;
/// 如果固件开着 5 级分页（CR4.LA57=1），需要一个 PML5 包一层
pub(crate) const PML5_PAGE: usize = TOTAL_PAGES;
pub(crate) const TOTAL_PAGES_ALL: usize = PML5_PAGE + 1;

/// 用户地址空间基址：PML4[1]，512GiB，紧接在内核恒等映射之后
pub(crate) const USER_BASE: u64 = 0x0000_0080_0000_0000;

/// 建立内核页表：0..512GiB 恒等映射，framebuffer 按需 WC 或强 UC。
pub(crate) fn build_page_tables(pt: *mut u64, fb_base: u64, fb_size: usize, wc: bool) {
    unsafe {
        core::ptr::write_bytes(pt as *mut u8, 0, TOTAL_PAGES_ALL * 4096);

        let pml4 = pt;
        let pdpt = pt.add(512);
        let pds = pdpt.add(512);

        // PML4[0] -> PDPT
        *pml4 = (pdpt as u64) | 0x3;

        // 如果固件开了 5 级分页，PML5[0] 指向这张 PML4
        let pml5 = pt.add(PML5_PAGE * 512);
        *pml5 = (pml4 as u64) | 0x3;

        // 恒等映射 0..512GiB，2MiB 大页
        for i in 0..PD_COUNT {
            let pd = pds.add(i * 512);
            *pdpt.add(i) = (pd as u64) | 0x3;
            for j in 0..512usize {
                let phys = (i as u64) * 0x4000_0000 + (j as u64) * 0x20_0000;
                *pd.add(j) = phys | 0x83; // present | writable | page size
            }
        }

        // framebuffer 所在 2MiB 区段标记为 uncached (PCD | PWT)
        let start = fb_base & !0x1F_FFFFu64;
        let end = (fb_base + fb_size as u64 + 0x1F_FFFF) & !0x1F_FFFFu64;
        let mut a = start;
        while a < end {
            let i = (a / 0x4000_0000) as usize;
            if i < PD_COUNT {
                let j = ((a % 0x4000_0000) / 0x20_0000) as usize;
                let pd = pds.add(i * 512);
                let e = pd.add(j);
                if wc {
                    // 2MiB PDE 的 PAT 位是 bit 12；PAT4=WC
                    *e = (*e & !0x18) | (1 << 12);
                } else {
                    *e |= 0x18; // 没有 PAT 时退回强 UC
                }
            }
            a += 0x20_0000;
        }
    }
}

// ---------------- PCI MMIO 别名 ----------------

/// 内核高半区 PML4 项，用于映射恒等映射范围之外的 PCI BAR。
const MMIO_PML4_INDEX: usize = 400;
const MMIO_BASE: u64 = 0xFFFF_0000_0000_0000 | ((MMIO_PML4_INDEX as u64) << 39);
const MMIO_SLOTS: usize = 8;
const MMIO_SLOT_SIZE: u64 = 0x20_0000; // 2MiB

#[derive(Clone, Copy)]
struct MmioMap {
    phys: u64,
    virt: u64,
}

const EMPTY_MAP: MmioMap = MmioMap { phys: 0, virt: 0 };

static mut MMIO_MAPS: [MmioMap; MMIO_SLOTS] = [EMPTY_MAP; MMIO_SLOTS];
static mut MMIO_COUNT: usize = 0;
static mut MMIO_PD: u64 = 0;

fn zeroed_frame() -> Option<u64> {
    let pa = frame::alloc_frame()? as u64;
    unsafe { core::ptr::write_bytes(pa as *mut u8, 0, 4096) };
    Some(pa)
}

/// 把一个物理 MMIO 区段映射到内核高半区别名，返回可访问的虚拟地址。
///
/// 固件可能把 64 位 PCI BAR 放在 512GiB 以上，恒等映射覆盖不到；
/// 这里按 2MiB 对齐建立独立别名，内核和所有用户地址空间都能访问。
pub(crate) fn map_mmio(phys: u64) -> Option<u64> {
    let region = phys & !(MMIO_SLOT_SIZE - 1);
    unsafe {
        let count = core::ptr::read(addr_of!(MMIO_COUNT));
        let maps = addr_of!(MMIO_MAPS) as *const MmioMap;
        for i in 0..count {
            let map = core::ptr::read(maps.add(i));
            if map.phys == region {
                return Some(map.virt + (phys - region));
            }
        }
        if count >= MMIO_SLOTS {
            return None;
        }

        let pml4 = super::user_space::kernel_pml4();
        if pml4 == 0 {
            return None;
        }
        let pml4 = pml4 as *mut u64;
        let idx4 = ((MMIO_BASE >> 39) & 0x1FF) as usize;
        let idx3 = ((MMIO_BASE >> 30) & 0x1FF) as usize;

        if core::ptr::read(pml4.add(idx4)) == 0 {
            let pdpt = zeroed_frame()?;
            let pd = zeroed_frame()?;
            *pml4.add(idx4) = pdpt | 0x3;
            *(pdpt as *mut u64).add(idx3) = pd | 0x3;
            core::ptr::write(addr_of_mut!(MMIO_PD), pd);
        }

        let pd = core::ptr::read(addr_of!(MMIO_PD)) as *mut u64;
        if pd.is_null() {
            return None;
        }

        let virt = MMIO_BASE + count as u64 * MMIO_SLOT_SIZE;
        let idx2 = ((virt >> 21) & 0x1FF) as usize;
        if core::ptr::read(pd.add(idx2)) != 0 {
            return None;
        }

        let pt = zeroed_frame()?;
        *pd.add(idx2) = pt | 0x3;
        let pt = pt as *mut u64;
        for i in 0..512usize {
            // P | W | PWT | PCD：强不可缓存
            *pt.add(i) = (region + i as u64 * 4096) | 0x1B;
        }

        core::ptr::write(
            (addr_of_mut!(MMIO_MAPS) as *mut MmioMap).add(count),
            MmioMap { phys: region, virt },
        );
        core::ptr::write(addr_of_mut!(MMIO_COUNT), count + 1);
        Some(virt + (phys - region))
    }
}

/// 把某个 2MiB 区段标记成强 UC。
pub(crate) fn mark_uc(pt_phys: u64, addr: u64) {
    let pd_index = (addr / 0x4000_0000) as usize;
    if pd_index >= PD_COUNT {
        return;
    }
    let pd = (pt_phys + ((2 + pd_index) * 4096) as u64) as *mut u64;
    let entry = ((addr % 0x4000_0000) / 0x20_0000) as usize;
    unsafe { *pd.add(entry) |= 0x18 };
}
