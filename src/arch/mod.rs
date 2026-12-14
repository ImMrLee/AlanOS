//! x86_64 架构相关模块。

mod cpu;
mod entry;
mod io;
mod syscall;
mod tables;

pub(crate) use cpu::{cpu_has_pat, enable_pat_wc, set_kernel_stack, switch_cr3};
pub(crate) use entry::{enter_user, halt, user_rsp_get, user_rsp_set};
pub(crate) use io::{inb, inl, outb, outl};
pub(crate) use syscall::{enable_syscall, load_tables};
pub(crate) use tables::{IdtEntry, build_gdt, build_idt, idt_ptr, kstack_top, set_idt_entry};
