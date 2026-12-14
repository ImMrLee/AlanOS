//! 内核页表：恒等映射、framebuffer 缓存属性、LAPIC 区域。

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
