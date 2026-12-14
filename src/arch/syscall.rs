//! syscall 入口的 MSR 配置和 GDT/IDT 加载。

#![allow(unsafe_op_in_unsafe_fn)]

use super::entry;
use super::tables::{self, DescriptorTablePointer};

pub(crate) fn enable_syscall(kstack: u64) {
    unsafe {
        // EFER.SCE = 1
        let lo: u32;
        let hi: u32;
        core::arch::asm!("rdmsr", in("ecx") 0xC000_0080u32, out("eax") lo, out("edx") hi);
        let efer = (((hi as u64) << 32) | lo as u64) | 1;
        core::arch::asm!(
            "wrmsr",
            in("ecx") 0xC000_0080u32,
            in("eax") efer as u32,
            in("edx") (efer >> 32) as u32,
        );

        // STAR：SYSCALL 用 0x08/0x10；SYSRET 用 0x20|3 / 0x18|3
        let star: u64 = (0x10u64 << 48) | (0x08u64 << 32);
        core::arch::asm!(
            "wrmsr",
            in("ecx") 0xC000_0081u32,
            in("eax") star as u32,
            in("edx") (star >> 32) as u32,
        );

        // LSTAR：syscall 入口地址
        let lstar = entry::syscall_entry_addr();
        core::arch::asm!(
            "wrmsr",
            in("ecx") 0xC000_0082u32,
            in("eax") lstar as u32,
            in("edx") (lstar >> 32) as u32,
        );

        // FMASK：进入内核时清 TF / IF / DF
        let fmask: u64 = 0x700;
        core::arch::asm!(
            "wrmsr",
            in("ecx") 0xC000_0084u32,
            in("eax") fmask as u32,
            in("edx") (fmask >> 32) as u32,
        );

        entry::set_kernel_rsp(kstack);
    }
}

pub(crate) fn load_tables(tss_sel: u16) {
    unsafe {
        let gdtr = DescriptorTablePointer {
            limit: (7 * 8 - 1) as u16,
            base: tables::gdt_ptr() as u64,
        };
        core::arch::asm!("lgdt [{0}]", in(reg) &gdtr);
        reload_cs();

        let idtr = DescriptorTablePointer {
            limit: (256 * 16 - 1) as u16,
            base: tables::idt_ptr() as u64,
        };
        core::arch::asm!("lidt [{0}]", in(reg) &idtr);

        core::arch::asm!("ltr ax", in("ax") tss_sel);
    }
}

unsafe extern "C" {
    fn reload_cs();
}
