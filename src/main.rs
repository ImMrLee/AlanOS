#![no_std]
#![no_main]

extern crate alloc;

mod arch;
mod boot;
mod console;
mod drivers;
mod efi;
mod fat32;
mod fd;
mod font;
mod frame;
mod gfx;
mod heap;
mod mm;
mod ramfs;
mod sched;
mod syscall;
mod theme;
mod vfs;

pub(crate) use drivers::{keyboard, rtc, virtio_blk};

pub(crate) use arch::{
    IdtEntry, build_gdt, build_idt, cpu_has_pat, enable_pat_wc, enable_syscall, enter_user, halt,
    idt_ptr, kstack_top, load_tables, set_idt_entry, set_kernel_stack, switch_cr3, user_rsp_get,
    user_rsp_set,
};

pub(crate) use mm::{
    EMPTY_SPACE, PML5_PAGE, TOTAL_PAGES_ALL, USER_BASE, USER_LIMIT, UserSpace, build_page_tables,
    free_user_space, init_user_spaces, load_elf, map_user_stack, mark_uc, new_user_space,
};

pub(crate) use gfx::{
    FbInfo, draw_char, draw_text, fb_info, fill, fill_rect, pack_pixel, show_stage,
};

use core::ptr::addr_of_mut;

use shared::SysInfo;

#[global_allocator]
static GLOBAL_ALLOC: heap::KernelAllocator = heap::KernelAllocator;

/// 系统版本号：唯一来源是 Cargo.toml 的 `version`
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 内核内嵌的用户程序表。`cargo build` 前必须先构建 `user/`。
struct Program {
    name: &'static [u8],
    elf: &'static [u8],
}

static PROGRAMS: &[Program] = &[
    Program {
        name: b"shell",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/shell"),
    },
    Program {
        name: b"hello",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/hello"),
    },
    Program {
        name: b"spin",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/spin"),
    },
    Program {
        name: b"osconf",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/osconf"),
    },
    Program {
        name: b"edit",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/edit"),
    },
    Program {
        name: b"games",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/games"),
    },
    Program {
        name: b"args",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/args"),
    },
    Program {
        name: b"crash",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/crash"),
    },
    Program {
        name: b"files",
        elf: include_bytes!("../user/target/x86_64-unknown-none/release/files"),
    },
];

pub(crate) fn program_elf(name: &[u8]) -> Option<&'static [u8]> {
    PROGRAMS.iter().find(|p| p.name == name).map(|p| p.elf)
}

pub(crate) const SHELL_NAME: &[u8] = b"shell";

#[derive(Clone, Copy)]
pub(crate) struct KernelInfo {
    pub(crate) free_frames: usize,
    pub(crate) heap_base: usize,
    pub(crate) heap_pages: usize,
    pub(crate) fb_width: usize,
    pub(crate) fb_height: usize,
    pub(crate) pixel_format: u32,
    pub(crate) pat: bool,
    pub(crate) la57: bool,
}

static mut KINFO: KernelInfo = KernelInfo {
    free_frames: 0,
    heap_base: 0,
    heap_pages: 0,
    fb_width: 0,
    fb_height: 0,
    pixel_format: 0,
    pat: false,
    la57: false,
};

pub(crate) fn kinfo() -> *mut KernelInfo {
    addr_of_mut!(KINFO)
}

// ---------------- 用户态 ----------------

pub(crate) fn sysinfo_fill() -> SysInfo {
    let k = unsafe { &*kinfo() };
    let mut version = [0u8; 16];
    let v = VERSION.as_bytes();
    let n = v.len().min(version.len());
    version[..n].copy_from_slice(&v[..n]);

    SysInfo {
        version,
        free_frames: frame::free_count() as u64,
        heap_base: k.heap_base as u64,
        heap_pages: k.heap_pages as u64,
        fb_width: k.fb_width as u64,
        fb_height: k.fb_height as u64,
        pixel_format: k.pixel_format as u64,
        pat: k.pat as u64,
        la57: k.la57 as u64,
        lapic_hz: sched::lapic_freq(),
        tick_hz: sched::tick_hz(),
        ticks: sched::ticks(),
        console_cols: console::cols() as u64,
        console_scale: console::font_scale() as u64,
    }
}

// ---------------- 绘图 / 日志 ----------------

fn debug_byte(b: u8) {
    unsafe { core::arch::asm!("out 0xE9, al", in("al") b) };
}

pub(crate) fn debug_puts(s: &str) {
    for b in s.bytes() {
        debug_byte(b);
    }
}

pub(crate) fn debug_u64(mut n: u64) {
    if n == 0 {
        debug_byte(b'0');
        return;
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    while n > 0 {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
    }
    for &b in &buf[i..] {
        debug_byte(b);
    }
}

pub(crate) fn debug_hex(n: u64) {
    debug_puts("0x");
    let mut started = false;
    for i in (0..16).rev() {
        let d = ((n >> (i * 4)) & 0xF) as u8;
        if d != 0 {
            started = true;
        }
        if started || i == 0 {
            let c = if d < 10 { b'0' + d } else { b'a' + d - 10 };
            debug_byte(c);
        }
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    debug_puts("PANIC\r\n");
    halt();
}
