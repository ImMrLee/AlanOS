//! CPU 控制：CR3、内核栈、PAT。

#![allow(unsafe_op_in_unsafe_fn)]

use super::{entry, tables};

pub(crate) fn switch_cr3(root: u64) {
    unsafe { core::arch::asm!("mov cr3, {}", in(reg) root) };
}

/// 更新 syscall 入口和 TSS.RSP0 使用的内核栈顶
pub(crate) fn set_kernel_stack(top: u64) {
    entry::set_kernel_rsp(top);
    tables::set_tss_rsp0(top);
}

pub(crate) fn cpu_has_pat() -> bool {
    let info = core::arch::x86_64::__cpuid(1);
    (info.edx & (1 << 16)) != 0
}

/// 把 PAT4 设成 WC，并打开 CR4.PAT；配合 2MiB PDE 的 PAT 位使用
pub(crate) fn enable_pat_wc() {
    unsafe {
        let cr4: u64;
        core::arch::asm!("mov {}, cr4", out(reg) cr4);
        core::arch::asm!("mov cr4, {}", in(reg) cr4 | (1 << 16));

        // PAT0=WB, PAT1=WT, PAT2=UC-, PAT3=UC, PAT4=WC, PAT5=WT, PAT6=UC-, PAT7=UC
        let pat: u64 = 0x0007_0401_0007_0406;
        core::arch::asm!(
            "wrmsr",
            in("ecx") 0x277u32,
            in("eax") pat as u32,
            in("edx") (pat >> 32) as u32,
            options(nostack, preserves_flags),
        );
    }
}
