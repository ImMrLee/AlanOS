//! GDT/IDT/TSS 数据结构和表构建。

#![allow(unsafe_op_in_unsafe_fn)]

use core::ptr::{addr_of, addr_of_mut};

// ---------------- 描述符表 ----------------

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct IdtEntry {
    offset_low: u16,
    selector: u16,
    ist: u8,
    type_attr: u8,
    offset_mid: u16,
    offset_high: u32,
    zero: u32,
}

impl IdtEntry {
    const EMPTY: IdtEntry = IdtEntry {
        offset_low: 0,
        selector: 0,
        ist: 0,
        type_attr: 0,
        offset_mid: 0,
        offset_high: 0,
        zero: 0,
    };
}

#[repr(C, packed)]
pub(crate) struct DescriptorTablePointer {
    pub(crate) limit: u16,
    pub(crate) base: u64,
}

#[repr(C, align(16))]
struct Tss([u8; 104]);

#[repr(C, align(16))]
struct Stack([u8; 16384]);

static mut GDT: [u64; 7] = [0; 7];
static mut TSS: Tss = Tss([0; 104]);
static mut IDT: [IdtEntry; 256] = [IdtEntry::EMPTY; 256];
static mut KSTACK: Stack = Stack([0; 16384]);
static mut DF_STACK: Stack = Stack([0; 16384]);

pub(crate) fn build_gdt() -> u16 {
    unsafe {
        let gdt = addr_of_mut!(GDT) as *mut u64;
        *gdt.add(0) = 0;
        *gdt.add(1) = 0x00AF_9A00_0000_FFFF; // kernel code
        *gdt.add(2) = 0x00CF_9200_0000_FFFF; // kernel data
        *gdt.add(3) = 0x00CF_F200_0000_FFFF; // user data
        *gdt.add(4) = 0x00AF_FA00_0000_FFFF; // user code

        let tss = addr_of_mut!(TSS) as *mut u8;
        let kstack_top = addr_of_mut!(KSTACK) as u64 + 16384;
        (tss.add(4) as *mut u64).write_unaligned(kstack_top); // rsp0
        (tss.add(102) as *mut u16).write_unaligned(104); // iomap_base

        let df_top = addr_of_mut!(DF_STACK) as u64 + 16384;
        (tss.add(36) as *mut u64).write_unaligned(df_top); // ist1

        let base = tss as u64;
        let limit = 103u64;
        let low = (limit & 0xFFFF)
            | ((base & 0xFF_FFFF) << 16)
            | (0x89u64 << 40)
            | (((limit >> 16) & 0xF) << 48)
            | (((base >> 24) & 0xFF) << 56);
        let high = base >> 32;
        *gdt.add(5) = low;
        *gdt.add(6) = high;

        0x28
    }
}

pub(crate) fn idt_ptr() -> *mut IdtEntry {
    addr_of_mut!(IDT) as *mut IdtEntry
}

pub(crate) fn build_idt() {
    unsafe {
        let idt = addr_of_mut!(IDT) as *mut IdtEntry;
        core::ptr::write_bytes(idt as *mut u8, 0, 256 * core::mem::size_of::<IdtEntry>());

        set_idt_entry(idt, 0, exc_de as *const () as u64, 0, 0);
        set_idt_entry(idt, 6, exc_ud as *const () as u64, 0, 0);
        set_idt_entry(idt, 8, exc_df as *const () as u64, 1, 0);
        set_idt_entry(idt, 13, exc_gp as *const () as u64, 0, 0);
        set_idt_entry(idt, 14, exc_pf as *const () as u64, 0, 0);
        set_idt_entry(idt, 0x80, int80_stub as *const () as u64, 0, 3);
    }
}

pub(crate) fn set_idt_entry(idt: *mut IdtEntry, vector: usize, handler: u64, ist: u8, dpl: u8) {
    unsafe {
        let e = &mut *idt.add(vector);
        e.offset_low = handler as u16;
        e.selector = 0x08;
        e.ist = ist & 7;
        e.type_attr = 0x8E | ((dpl & 3) << 5); // present + DPL + 64-bit interrupt gate
        e.offset_mid = (handler >> 16) as u16;
        e.offset_high = (handler >> 32) as u32;
        e.zero = 0;
    }
}

pub(crate) fn kstack_top() -> u64 {
    addr_of!(KSTACK) as u64 + 16384
}

pub(crate) fn gdt_ptr() -> *const u64 {
    addr_of!(GDT) as *const u64
}

pub(crate) fn set_tss_rsp0(top: u64) {
    unsafe {
        let tss = addr_of_mut!(TSS) as *mut u8;
        (tss.add(4) as *mut u64).write_unaligned(top);
    }
}

unsafe extern "C" {
    fn exc_de();
    fn exc_ud();
    fn exc_df();
    fn exc_gp();
    fn exc_pf();
    fn int80_stub();
}
