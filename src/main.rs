#![no_std]
#![no_main]

extern crate alloc;

mod efi;
mod font;
mod frame;
mod heap;
mod sched;
mod console;
mod keyboard;
mod shell;

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr::{addr_of, addr_of_mut, null_mut};

use efi::{
    EFI_LOADER_DATA, EFI_SUCCESS, EfiBootServices, EfiGraphicsOutputModeInformation,
    EfiGraphicsOutputProtocol, EfiHandle, EfiMemoryDescriptor, EfiStatus, EfiSystemTable, GOP_GUID,
};

#[global_allocator]
static GLOBAL_ALLOC: heap::KernelAllocator = heap::KernelAllocator;

/// 系统版本号：唯一来源是 Cargo.toml 的 `version`
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 编译进内核的用户态 ELF（`cargo build` 前先生成）
static USER_ELF: &[u8] = include_bytes!("../user/target/x86_64-unknown-none/release/user");

/// 用户地址空间基址：PML4[1]，512GiB，紧接在内核恒等映射之后
const USER_BASE: u64 = 0x0000_0080_0000_0000;

/// 恒等映射覆盖 0..512GiB（512 个 1GiB 的 PD）
const PD_COUNT: usize = 512;
const USER_PDPT_PAGE: usize = 2 + PD_COUNT;
const USER_PD_PAGE: usize = USER_PDPT_PAGE + 1;
const USER_PT_PAGE: usize = USER_PDPT_PAGE + 2;
const TOTAL_PAGES: usize = USER_PT_PAGE + 1;
/// 如果固件开着 5 级分页（CR4.LA57=1），需要一个 PML5 包一层
const PML5_PAGE: usize = TOTAL_PAGES;
const TOTAL_PAGES_ALL: usize = PML5_PAGE + 1;

// ---------------- 全局状态 ----------------

#[derive(Clone, Copy)]
pub(crate) struct FbInfo {
    pub(crate) base: *mut u32,
    pub(crate) stride: usize,
    pub(crate) width: usize,
    pub(crate) height: usize,
    pub(crate) blue: u32,
    pub(crate) green: u32,
    pub(crate) red: u32,
    pub(crate) white: u32,
    pub(crate) bg: u32,
}

static mut FB_INFO: FbInfo = FbInfo {
    base: null_mut(),
    stride: 0,
    width: 0,
    height: 0,
    blue: 0,
    green: 0,
    red: 0,
    white: 0,
    bg: 0,
};

pub(crate) fn fb_info() -> *mut FbInfo {
    addr_of_mut!(FB_INFO)
}

#[derive(Clone, Copy)]
struct KernelInfo {
    free_frames: usize,
    heap_base: usize,
    heap_pages: usize,
    fb_width: usize,
    fb_height: usize,
    pixel_format: u32,
    pat: bool,
    la57: bool,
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

fn kinfo() -> *mut KernelInfo {
    addr_of_mut!(KINFO)
}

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
struct DescriptorTablePointer {
    limit: u16,
    base: u64,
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

// ---------------- 异常桩 ----------------
//
// 注意：x86_64-unknown-uefi 的 C ABI 是 Win64，第一个参数在 RCX，
// 且调用前必须留出 32 字节 shadow space，否则会覆盖异常栈帧。

core::arch::global_asm!(
    r#"
    .section .text
    .global exc_de
    exc_de:
        sub rsp, 0x28
        mov rcx, 0
        call exception_handler
        hlt
    .global exc_ud
    exc_ud:
        sub rsp, 0x28
        mov rcx, 6
        call exception_handler
        hlt
    .global exc_df
    exc_df:
        sub rsp, 0x28
        mov rcx, 8
        call exception_handler
        hlt
    .global exc_gp
    exc_gp:
        sub rsp, 0x28
        mov rcx, 13
        call exception_handler
        hlt
    .global exc_pf
    exc_pf:
        sub rsp, 0x28
        mov rcx, 14
        call exception_handler
        hlt

    .global reload_cs
    reload_cs:
        push 0x08
        lea rax, [rip + 1f]
        push rax
        retfq
    1:
        mov ax, 0x10
        mov ds, ax
        mov es, ax
        mov ss, ax
        xor eax, eax
        mov fs, ax
        mov gs, ax
        ret

    .global int80_stub
    int80_stub:
        sub rsp, 0x28
        mov rcx, rax
        mov rdx, rdi
        mov r8, rsi
        call syscall_dispatch
        add rsp, 0x28
        iretq

    .section .bss
    .align 8
    .global user_rsp
user_rsp:
        .quad 0
    .global kernel_rsp
kernel_rsp:
        .quad 0

    .section .text
    .global syscall_entry
syscall_entry:
        mov [rip + user_rsp], rsp
        mov rsp, [rip + kernel_rsp]
        push rcx
        push r11
        sub rsp, 0x20
        mov rcx, rax
        mov rdx, rdi
        mov r8, rsi
        call syscall_dispatch
        add rsp, 0x20
        pop r11
        pop rcx
        mov rsp, [rip + user_rsp]
        sysretq
    "#
);

unsafe extern "C" {
    fn exc_de();
    fn exc_ud();
    fn exc_df();
    fn exc_gp();
    fn exc_pf();
    fn reload_cs();
    fn int80_stub();
    fn syscall_entry();
    static mut kernel_rsp: u64;
}

// ---------------- 入口 ----------------

#[unsafe(no_mangle)]
pub extern "efiapi" fn efi_main(image: EfiHandle, st: *mut EfiSystemTable) -> EfiStatus {
    unsafe { run(image, st) }
}

unsafe fn run(image: EfiHandle, st: *mut EfiSystemTable) -> ! {
    unsafe {
        let bs: *mut EfiBootServices = (*st).boot_services;

        debug_puts("stage1: entered\r\n");
        let t0 = rdtsc();
        ((*bs).set_watchdog_timer)(0, 0, 0, null_mut());

        // ---- 1. 找到 GOP ----
        let mut gop_ptr: *mut c_void = null_mut();
        let status = ((*bs).locate_protocol)(&GOP_GUID, null_mut(), &mut gop_ptr);
        if status != EFI_SUCCESS || gop_ptr.is_null() {
            debug_puts("gop: NOT FOUND\r\n");
            halt();
        }

        let gop = gop_ptr as *mut EfiGraphicsOutputProtocol;
        let mode = (*gop).mode;
        let info: *mut EfiGraphicsOutputModeInformation = (*mode).info;

        let width = (*info).horizontal_resolution as usize;
        let height = (*info).vertical_resolution as usize;
        let stride = (*info).pixels_per_scan_line as usize;
        let fmt = (*info).pixel_format;
        let masks = (*info).pixel_information;
        let fb_base = (*mode).frame_buffer_base;
        let fb_size = (*mode).frame_buffer_size as usize;

        debug_puts("gop: ");
        debug_u64(width as u64);
        debug_puts("x");
        debug_u64(height as u64);
        debug_puts(" stride=");
        debug_u64(stride as u64);
        debug_puts(" fmt=");
        debug_u64(fmt as u64);
        debug_puts(" fb=");
        debug_hex(fb_base);
        debug_puts(" size=");
        debug_hex(fb_size as u64);
        debug_puts("\r\n");

        let fb = fb_base as *mut u32;
        let pack = |r: u8, g: u8, b: u8| pack_pixel(fmt, &masks, r, g, b);

        let fi = fb_info();
        (*fi).base = fb;
        (*fi).stride = stride;
        (*fi).width = width;
        (*fi).height = height;
        (*fi).blue = pack(0, 0, 120);
        (*fi).green = pack(0, 180, 0);
        (*fi).red = pack(220, 0, 0);
        (*fi).white = pack(255, 255, 255);
        (*fi).bg = pack(12, 12, 12);

        // ---- 2. M1 动画：绿 -> 蓝 -> 彩条 ----
        // 默认保留动画；加 `--features fast-boot` 编译或 2K+ 大屏时跳过
        let big_screen = width.saturating_mul(height) > 1920 * 1080;
        let anim = !cfg!(feature = "fast-boot") && !big_screen;
        debug_puts("stage1: big_screen=");
        debug_u64(big_screen as u64);
        debug_puts(" anim=");
        debug_u64(anim as u64);
        debug_puts("\r\n");
        if anim {
            fill(fb, stride, width, height, pack(0, 160, 0));
            ((*bs).stall)(300_000);

            fill(fb, stride, width, height, pack(0, 0, 200));
            ((*bs).stall)(300_000);

            fill(fb, stride, width, height, pack(24, 24, 24));
            let colors = [
                pack(255, 255, 255),
                pack(255, 255, 0),
                pack(0, 255, 255),
                pack(0, 255, 0),
                pack(255, 0, 255),
                pack(255, 0, 0),
                pack(0, 0, 255),
                pack(0, 0, 0),
            ];
            let bar_w = width / colors.len();
            for (i, c) in colors.iter().enumerate() {
                fill_rect(fb, stride, i * bar_w, 0, bar_w, height / 6, *c);
            }

            let square = 300.min(width).min(height);
            fill_rect(
                fb,
                stride,
                (width - square) / 2,
                (height - square) / 2,
                square,
                square,
                pack(255, 255, 255),
            );
        }

        // ---- 3. 内存图 ----
        show_stage(b"S3 memmap", (*fi).white);
        let mut map_size = 0usize;
        let mut map_key = 0usize;
        let mut desc_size = 0usize;
        let mut desc_ver = 0u32;

        // 有些固件不接受 NULL 缓冲区，用一个小栈缓冲区探测所需大小
        let mut probe_buf = [0u64; 4];
        let probe = ((*bs).get_memory_map)(
            &mut map_size,
            probe_buf.as_mut_ptr() as *mut EfiMemoryDescriptor,
            &mut map_key,
            &mut desc_size,
            &mut desc_ver,
        );
        debug_puts("memmap: probe status=");
        debug_hex(probe as u64);
        debug_puts(" size=");
        debug_u64(map_size as u64);
        debug_puts(" desc=");
        debug_u64(desc_size as u64);
        debug_puts("\r\n");

        let map_cap = map_size + desc_size * 4;
        let mut map_buf: *mut c_void = null_mut();
        let alloc_status = ((*bs).allocate_pool)(EFI_LOADER_DATA, map_cap, &mut map_buf);
        debug_puts("memmap: alloc status=");
        debug_hex(alloc_status as u64);
        debug_puts("\r\n");
        if alloc_status != EFI_SUCCESS || map_buf.is_null() {
            debug_puts("memmap: alloc failed\r\n");
            show_stage(b"FAIL memmap alloc", (*fi).red);
            halt();
        }

        let mut used = map_cap;
        let status2 = ((*bs).get_memory_map)(
            &mut used,
            map_buf as *mut EfiMemoryDescriptor,
            &mut map_key,
            &mut desc_size,
            &mut desc_ver,
        );
        let count = if desc_size == 0 { 0 } else { used / desc_size };
        debug_puts("memmap: status=");
        debug_hex(status2 as u64);
        debug_puts(" entries=");
        debug_u64(count as u64);
        debug_puts(" key=");
        debug_hex(map_key as u64);
        debug_puts("\r\n");
        show_stage(b"S3 memmap ok", (*fi).white);

        // ---- 4. M2：分配页表 ----
        show_stage(b"S4 alloc pages", (*fi).white);
        let mut pt_phys: u64 = 0;
        let pt_status = ((*bs).allocate_pages)(0, EFI_LOADER_DATA, TOTAL_PAGES_ALL, &mut pt_phys);
        if pt_status != EFI_SUCCESS || pt_phys == 0 {
            debug_puts("stage2: page table alloc failed\r\n");
            show_stage(b"FAIL pages alloc", (*fi).red);
            halt();
        }
        debug_puts("stage2: page tables @");
        debug_hex(pt_phys);
        debug_puts("\r\n");
        show_stage(b"S4 pages ok", (*fi).white);

        let wc = cpu_has_pat();
        debug_puts("stage2: pat=");
        debug_u64(wc as u64);
        debug_puts("\r\n");
        build_page_tables(pt_phys as *mut u64, fb_base, fb_size, wc);

        build_user_tables(pt_phys as *mut u64);

        show_stage(b"S5 tables ok", (*fi).white);

        // ---- 5. M2：GDT / IDT / TSS ----
        show_stage(b"S6 gdt/idt", (*fi).white);
        let tss_sel = build_gdt();
        build_idt();

        // 当前栈必须落在恒等映射范围内
        show_stage(b"S7 rsp", (*fi).white);
        let rsp: u64;
        core::arch::asm!("mov {}, rsp", out(reg) rsp);
        debug_puts("stage2: rsp=");
        debug_hex(rsp);
        debug_puts("\r\n");
        if rsp >= USER_BASE {
            debug_puts("stage2: stack outside identity map\r\n");
            show_stage(b"FAIL rsp high", (*fi).red);
            halt();
        }
        show_stage(b"S7 rsp ok", (*fi).white);

        // ---- 6. M2：退出 Boot Services ----
        show_stage(b"S8 exit", (*fi).white);
        debug_puts("stage2: exiting boot services\r\n");
        core::arch::asm!("cli");
        let attempts = exit_boot_services(bs, image, map_buf, map_cap);
        if attempts == 0 {
            debug_puts("stage2: ExitBootServices failed\r\n");
            show_stage(b"FAIL exit", (*fi).red);
            halt();
        }
        debug_puts("stage2: boot services gone\r\n");
        show_stage(b"S8 exit ok", (*fi).green);

        // ---- 7. M2：切换自己的页表 ----
        let cr4: u64;
        core::arch::asm!("mov {}, cr4", out(reg) cr4);
        let la57 = (cr4 & (1 << 12)) != 0;
        let cr3 = if la57 {
            pt_phys + (PML5_PAGE * 4096) as u64
        } else {
            pt_phys
        };
        debug_puts("stage2: la57=");
        debug_u64(la57 as u64);
        debug_puts(" cr3=");
        debug_hex(cr3);
        debug_puts("\r\n");
        if la57 {
            show_stage(b"S9 cr3 (5-level)", (*fi).white);
        } else {
            show_stage(b"S9 cr3 (4-level)", (*fi).white);
        }
        if wc {
            enable_pat_wc();
        }
        core::arch::asm!("mov cr3, {}", in(reg) cr3);
        debug_puts("stage2: cr3 switched\r\n");

        // ---- 8. M2：加载 GDT / IDT / TSS ----
        show_stage(b"S10 gdt load", (*fi).white);
        load_tables(tss_sel);
        enable_syscall(kstack_top());
        sched::init(pt_phys, addr_of_mut!(IDT) as *mut IdtEntry);
        debug_puts("stage2: gdt/idt/tss ready, syscall+timer enabled\r\n");
        show_stage(b"S10 gdt load ok", (*fi).green);

        // ---- 8.5 页帧分配器 + 内核堆 ----
        show_stage(b"S11 heap", (*fi).white);
        frame::init(map_buf as *const EfiMemoryDescriptor, used, desc_size);
        debug_puts("heap: free frames=");
        debug_u64(frame::free_count() as u64);
        debug_puts("\r\n");

        let heap_pages = 256; // 1 MiB
        let heap_base = match frame::alloc_frames(heap_pages) {
            Some(h) => {
                heap::init(h, heap_pages * 4096);
                debug_puts("heap: @");
                debug_hex(h as u64);
                debug_puts("\r\n");
                h
            }
            None => {
                show_stage(b"FAIL heap frames", (*fi).red);
                halt();
            }
        };

        // 页帧分配器冒烟测试：释放后应复用同一帧
        let f1 = frame::alloc_frame().unwrap_or(0);
        let f2 = frame::alloc_frame().unwrap_or(0);
        frame::free_frame(f1);
        let f3 = frame::alloc_frame().unwrap_or(0);
        debug_puts("heap: frames ");
        debug_hex(f1 as u64);
        debug_puts(" ");
        debug_hex(f2 as u64);
        debug_puts(" reuse=");
        debug_hex(f3 as u64);
        debug_puts("\r\n");

        // 内核堆冒烟测试
        let v: Vec<u64> = alloc::vec![0x1111, 0x2222, 0x3333];
        debug_puts("heap: vec ptr=");
        debug_hex(v.as_ptr() as u64);
        debug_puts(" len=");
        debug_u64(v.len() as u64);
        debug_puts("\r\n");

        let b = Box::new(0xdead_beefu64);
        debug_puts("heap: box ptr=");
        debug_hex(&*b as *const u64 as u64);
        debug_puts(" val=");
        debug_hex(*b);
        debug_puts("\r\n");
        drop(v);
        drop(b);

        let v2: Vec<u64> = alloc::vec![7, 8, 9];
        debug_puts("heap: vec2 ptr=");
        debug_hex(v2.as_ptr() as u64);
        debug_puts("\r\n");
        drop(v2);
        show_stage(b"S11 heap ok", (*fi).green);

        // ---- 8.6 ELF 加载 ----
        show_stage(b"S12 elf", (*fi).white);
        let user_entry = match load_elf(pt_phys, USER_ELF) {
            Some(e) => e,
            None => {
                show_stage(b"FAIL elf", (*fi).red);
                halt();
            }
        };
        let user_stack_top = match map_user_stack(pt_phys) {
            Some(s) => s,
            None => {
                show_stage(b"FAIL stack", (*fi).red);
                halt();
            }
        };
        debug_puts("elf: entry=");
        debug_hex(user_entry);
        debug_puts(" stack=");
        debug_hex(user_stack_top);
        debug_puts("\r\n");
        show_stage(b"S12 elf ok", (*fi).green);

        let ki = kinfo();
        (*ki).free_frames = frame::free_count();
        (*ki).heap_base = heap_base;
        (*ki).heap_pages = heap_pages;
        (*ki).fb_width = width;
        (*ki).fb_height = height;
        (*ki).pixel_format = fmt;
        (*ki).pat = wc;
        (*ki).la57 = la57;

        // 能写显存，说明新页表把 framebuffer 也映射对了
        fill(fb, stride, width, height, (*fi).blue);

        // ---- 9. M5：进入用户态 ----
        let t1 = rdtsc();
        debug_puts("stage2: setup cycles=");
        debug_u64(t1 - t0);
        debug_puts("\r\n");
        show_stage(b"S11 ring3", (*fi).green);
        debug_puts("stage2: entering ring 3\r\n");
        enter_user(user_entry, user_stack_top);
    }
}

// ---------------- 页表 ----------------

fn build_page_tables(pt: *mut u64, fb_base: u64, fb_size: usize, wc: bool) {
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

// ---------------- 用户地址空间 ----------------

fn build_user_tables(pt: *mut u64) {
    unsafe {
        let pml4 = pt;
        let user_pdpt = pt.add(USER_PDPT_PAGE * 512);
        let user_pd = pt.add(USER_PD_PAGE * 512);
        let user_pt = pt.add(USER_PT_PAGE * 512);

        // PML4[1] -> 用户 PDPT（512GiB 起，避开内核恒等映射）
        *pml4.add(1) = user_pdpt as u64 | 0x7;
        *user_pdpt = user_pd as u64 | 0x7;
        *user_pd = user_pt as u64 | 0x7;

        core::ptr::write_bytes(user_pt as *mut u8, 0, 4096);
    }
}

fn user_pte(pt_phys: u64, va: u64) -> u64 {
    let pt = (pt_phys + (USER_PT_PAGE * 4096) as u64) as *mut u64;
    let idx = ((va - USER_BASE) / 4096) as usize;
    unsafe { *pt.add(idx) }
}

fn map_user_page(pt_phys: u64, va: u64, pa: u64) {
    let pt = (pt_phys + (USER_PT_PAGE * 4096) as u64) as *mut u64;
    let idx = ((va - USER_BASE) / 4096) as usize;
    unsafe { *pt.add(idx) = (pa & !0xFFF) | 0x7 }; // P | W | U
}

fn get_or_alloc_page(pt_phys: u64, va: u64) -> Option<(u64, bool)> {
    let pte = user_pte(pt_phys, va);
    if pte & 1 != 0 {
        Some((pte & !0xFFF, false))
    } else {
        let frame = frame::alloc_frame()?;
        map_user_page(pt_phys, va, frame as u64);
        Some((frame as u64, true))
    }
}

#[repr(C)]
struct Elf64Ehdr {
    e_ident: [u8; 16],
    e_type: u16,
    e_machine: u16,
    e_version: u32,
    e_entry: u64,
    e_phoff: u64,
    e_shoff: u64,
    e_flags: u32,
    e_ehsize: u16,
    e_phentsize: u16,
    e_phnum: u16,
    e_shentsize: u16,
    e_shnum: u16,
    e_shstrndx: u16,
}

#[repr(C)]
struct Elf64Phdr {
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_paddr: u64,
    p_filesz: u64,
    p_memsz: u64,
    p_align: u64,
}

/// 把 ELF64 的 PT_LOAD 段加载到用户地址空间。
/// 多个段可能共享同一个虚拟页，所以页已经存在时直接复用，不能重新清零。
fn load_elf(pt_phys: u64, bytes: &[u8]) -> Option<u64> {
    unsafe {
        if bytes.len() < core::mem::size_of::<Elf64Ehdr>() {
            return None;
        }
        let hdr = &*(bytes.as_ptr() as *const Elf64Ehdr);
        if &hdr.e_ident[0..4] != b"\x7fELF" || hdr.e_ident[4] != 2 || hdr.e_ident[5] != 1 {
            return None;
        }
        if hdr.e_machine != 0x3E {
            return None;
        }
        if hdr.e_phentsize as usize != core::mem::size_of::<Elf64Phdr>() {
            return None;
        }

        let user_end = USER_BASE + 0x0010_0000;

        for i in 0..hdr.e_phnum as usize {
            let off = hdr.e_phoff as usize + i * hdr.e_phentsize as usize;
            if off + core::mem::size_of::<Elf64Phdr>() > bytes.len() {
                return None;
            }
            let ph = &*(bytes.as_ptr().add(off) as *const Elf64Phdr);
            if ph.p_type != 1 || ph.p_memsz == 0 {
                continue;
            }
            if ph.p_vaddr < USER_BASE || ph.p_vaddr + ph.p_memsz > user_end {
                return None;
            }
            if ph.p_offset + ph.p_filesz > bytes.len() as u64 {
                return None;
            }

            let pstart = ph.p_vaddr & !0xFFF;
            let pend = (ph.p_vaddr + ph.p_memsz + 0xFFF) & !0xFFF;
            let seg_file_end = ph.p_vaddr + ph.p_filesz;

            let mut va = pstart;
            while va < pend {
                let (pa, is_new) = get_or_alloc_page(pt_phys, va)?;
                let page = pa as *mut u8;
                if is_new {
                    core::ptr::write_bytes(page, 0, 4096);
                }
                let lo = core::cmp::max(va, ph.p_vaddr);
                let hi = core::cmp::min(va + 4096, seg_file_end);
                if lo < hi {
                    let src = bytes
                        .as_ptr()
                        .add((ph.p_offset + (lo - ph.p_vaddr)) as usize);
                    let dst = page.add((lo - va) as usize);
                    core::ptr::copy_nonoverlapping(src, dst, (hi - lo) as usize);
                }
                va += 4096;
            }
        }

        Some(hdr.e_entry)
    }
}

fn map_user_stack(pt_phys: u64) -> Option<u64> {
    let base = USER_BASE + 0x0010_0000;
    for i in 0..4u64 {
        let va = base + i * 4096;
        let (pa, is_new) = get_or_alloc_page(pt_phys, va)?;
        if is_new {
            unsafe { core::ptr::write_bytes(pa as *mut u8, 0, 4096) };
        }
    }
    Some(base + 4 * 4096)
}

pub(crate) fn mark_uc(pt_phys: u64, addr: u64) {
    let pd_index = (addr / 0x4000_0000) as usize;
    if pd_index >= PD_COUNT {
        return;
    }
    let pd = (pt_phys + ((2 + pd_index) * 4096) as u64) as *mut u64;
    let entry = ((addr % 0x4000_0000) / 0x20_0000) as usize;
    unsafe { *pd.add(entry) |= 0x18 };
}

// ---------------- GDT / IDT / TSS ----------------

fn build_gdt() -> u16 {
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

fn build_idt() {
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

fn kstack_top() -> u64 {
    addr_of!(KSTACK) as u64 + 16384
}

fn enable_syscall(kstack: u64) {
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
        let lstar = syscall_entry as *const () as u64;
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

        core::ptr::write(addr_of_mut!(kernel_rsp), kstack);
    }
}

fn load_tables(tss_sel: u16) {
    unsafe {
        let gdtr = DescriptorTablePointer {
            limit: (7 * 8 - 1) as u16,
            base: addr_of!(GDT) as u64,
        };
        core::arch::asm!("lgdt [{0}]", in(reg) &gdtr);
        reload_cs();

        let idtr = DescriptorTablePointer {
            limit: (256 * 16 - 1) as u16,
            base: addr_of!(IDT) as u64,
        };
        core::arch::asm!("lidt [{0}]", in(reg) &idtr);

        core::arch::asm!("ltr ax", in("ax") tss_sel);
    }
}

// ---------------- ExitBootServices ----------------

fn exit_boot_services(
    bs: *mut EfiBootServices,
    image: EfiHandle,
    mut buf: *mut c_void,
    mut cap: usize,
) -> usize {
    unsafe {
        for attempt in 0..6 {
            let mut size = cap;
            let mut key = 0usize;
            let mut desc_size = 0usize;
            let mut desc_ver = 0u32;
            let s = ((*bs).get_memory_map)(
                &mut size,
                buf as *mut EfiMemoryDescriptor,
                &mut key,
                &mut desc_size,
                &mut desc_ver,
            );
            if s != EFI_SUCCESS {
                debug_puts("exit: get_memory_map failed ");
                debug_hex(s as u64);
                debug_puts("\r\n");

                // EFI_BUFFER_TOO_SMALL：按固件给出的新尺寸重新分配
                if (s & 0x7FFF_FFFF_FFFF_FFFF) == 5 && size > cap {
                    let need = size + 4096;
                    let mut new_buf: *mut c_void = null_mut();
                    if ((*bs).allocate_pool)(EFI_LOADER_DATA, need, &mut new_buf) == EFI_SUCCESS
                        && !new_buf.is_null()
                    {
                        buf = new_buf;
                        cap = need;
                    }
                }
                continue;
            }

            let e = ((*bs).exit_boot_services)(image, key);
            if e == EFI_SUCCESS {
                return attempt + 1;
            }
            debug_puts("exit: retry status=");
            debug_hex(e as u64);
            debug_puts("\r\n");
        }
        0
    }
}

// ---------------- 异常处理 ----------------

#[unsafe(no_mangle)]
pub extern "efiapi" fn exception_handler(vector: u64) -> ! {
    debug_puts("EXC vector=");
    debug_u64(vector);
    debug_puts("\r\n");

    let fi = fb_info();
    unsafe {
        if !(*fi).base.is_null() {
            fill(
                (*fi).base,
                (*fi).stride,
                (*fi).width,
                (*fi).height,
                (*fi).red,
            );
        }
    }
    halt();
}

// ---------------- 用户态 ----------------

#[unsafe(no_mangle)]
pub extern "efiapi" fn syscall_dispatch(sysno: u64, arg0: u64, arg1: u64) -> u64 {
    debug_puts("USER: sys=");
    debug_u64(sysno);
    debug_puts("\r\n");

    match sysno {
        1 => {
            let len = arg1 as usize;
            let fi = fb_info();

            unsafe {
                if !(*fi).base.is_null() {
                    fill(
                        (*fi).base,
                        (*fi).stride,
                        (*fi).width,
                        (*fi).height,
                        (*fi).bg,
                    );
                    fill_rect((*fi).base, (*fi).stride, 0, 0, (*fi).width, 8, (*fi).green);
                }
            }

            debug_puts("USER: ");
            if arg0 >= USER_BASE && arg0 < USER_BASE + 0x0010_0000 && len <= 4096 {
                let ptr = arg0 as *const u8;
                for i in 0..len {
                    debug_byte(unsafe { *ptr.add(i) });
                }

                unsafe {
                    if !(*fi).base.is_null() {
                        let fb = (*fi).base;
                        let stride = (*fi).stride;
                        let w = (*fi).width;
                        let h = (*fi).height;
                        let fg = (*fi).white;
                        let bg = (*fi).bg;
                        let accent = (*fi).green;

                        let msg = core::slice::from_raw_parts(ptr, len);
                        draw_text(fb, stride, w, h, 48, 64, msg, fg, bg, 4);
                        draw_text(fb, stride, w, h, 48, 176, b"CPL=3  syscall ok", fg, bg, 2);

                        let ki = kinfo();
                        let mut y = 260;

                        draw_text(fb, stride, w, h, 48, y, b"ALANOS kernel", accent, bg, 2);
                        y += 36;

                        let mut x = draw_text(fb, stride, w, h, 48, y, b"free frames: ", fg, bg, 2);
                        draw_dec(fb, stride, w, h, x, y, (*ki).free_frames as u64, fg, bg, 2);
                        y += 36;

                        x = draw_text(fb, stride, w, h, 48, y, b"heap base  : ", fg, bg, 2);
                        draw_hex(fb, stride, w, h, x, y, (*ki).heap_base as u64, fg, bg, 2);
                        y += 36;

                        x = draw_text(fb, stride, w, h, 48, y, b"heap pages : ", fg, bg, 2);
                        draw_dec(fb, stride, w, h, x, y, (*ki).heap_pages as u64, fg, bg, 2);
                        y += 36;

                        x = draw_text(fb, stride, w, h, 48, y, b"screen     : ", fg, bg, 2);
                        x = draw_dec(fb, stride, w, h, x, y, (*ki).fb_width as u64, fg, bg, 2);
                        x = draw_text(fb, stride, w, h, x, y, b"x", fg, bg, 2);
                        draw_dec(fb, stride, w, h, x, y, (*ki).fb_height as u64, fg, bg, 2);
                        y += 36;

                        x = draw_text(fb, stride, w, h, 48, y, b"pixel fmt  : ", fg, bg, 2);
                        let fmt_name: &[u8] = match (*ki).pixel_format {
                            0 => b"RGBX",
                            1 => b"BGRX",
                            2 => b"BITMASK",
                            _ => b"?",
                        };
                        draw_text(fb, stride, w, h, x, y, fmt_name, fg, bg, 2);
                        y += 36;

                        x = draw_text(fb, stride, w, h, 48, y, b"PAT / LA57 : ", fg, bg, 2);
                        x = draw_dec(fb, stride, w, h, x, y, (*ki).pat as u64, fg, bg, 2);
                        x = draw_text(fb, stride, w, h, x, y, b" / ", fg, bg, 2);
                        draw_dec(fb, stride, w, h, x, y, (*ki).la57 as u64, fg, bg, 2);
                    }
                }
            } else {
                debug_puts("<bad ptr>\r\n");
            }
            0
        }
        0 => {
            debug_puts("USER: exit\r\n");
            crate::sched::start();
        }
        _ => {
            debug_puts("USER: unknown syscall\r\n");
            halt();
        }
    }
}

fn enter_user(entry: u64, stack_top: u64) -> ! {
    unsafe {
        core::arch::asm!(
            "push rax",
            "push rcx",
            "push rdx",
            "push r8",
            "push r9",
            "iretq",
            in("rax") 0x1b_u64,   // user SS
            in("rcx") stack_top,  // user RSP
            in("rdx") 0x2_u64,    // RFLAGS: IF=0
            in("r8") 0x23_u64,    // user CS
            in("r9") entry,       // user RIP
            options(noreturn),
        );
    }
}

// ---------------- 绘图 / 日志 ----------------

fn pack_pixel(fmt: u32, masks: &[u32; 4], r: u8, g: u8, b: u8) -> u32 {
    match fmt {
        0 => (r as u32) | ((g as u32) << 8) | ((b as u32) << 16),
        1 => (b as u32) | ((g as u32) << 8) | ((r as u32) << 16),
        _ => {
            let conv = |mask: u32, v: u8| -> u32 {
                if mask == 0 {
                    return 0;
                }
                let shift = mask.trailing_zeros();
                let max = mask >> shift;
                (((v as u32) * max) / 255) << shift
            };
            conv(masks[0], r) | conv(masks[1], g) | conv(masks[2], b)
        }
    }
}

pub(crate) fn fill(fb: *mut u32, stride: usize, width: usize, height: usize, color: u32) {
    let color64 = (color as u64) | ((color as u64) << 32);
    let qwords = width / 2;
    for y in 0..height {
        let base = y * stride;
        let row = unsafe { fb.add(base) };
        let row64 = row as *mut u64;
        for i in 0..qwords {
            unsafe { row64.add(i).write_volatile(color64) };
        }
        if width & 1 != 0 {
            unsafe { row.add(width - 1).write_volatile(color) };
        }
    }
    unsafe { core::arch::asm!("sfence") };
}

pub(crate) fn fill_rect(fb: *mut u32, stride: usize, x0: usize, y0: usize, w: usize, h: usize, color: u32) {
    let color64 = (color as u64) | ((color as u64) << 32);
    let qwords = w / 2;
    for y in y0..y0 + h {
        let base = y * stride + x0;
        let row = unsafe { fb.add(base) };
        let row64 = row as *mut u64;
        for i in 0..qwords {
            unsafe { row64.add(i).write_volatile(color64) };
        }
        if w & 1 != 0 {
            unsafe { row.add(w - 1).write_volatile(color) };
        }
    }
    unsafe { core::arch::asm!("sfence") };
}

pub(crate) fn draw_char(
    fb: *mut u32,
    stride: usize,
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    ch: u8,
    fg: u32,
    bg: u32,
    scale: usize,
) {
    let idx = if (0x20..=0x7e).contains(&ch) {
        (ch - font::FONT_FIRST) as usize
    } else {
        0
    };
    let glyph = &font::GLYPHS[idx];

    for (row, &bits) in glyph.iter().enumerate() {
        for col in 0..font::FONT_WIDTH {
            let on = bits & (0x80 >> col) != 0;
            let color = if on { fg } else { bg };
            let px0 = x + col * scale;
            let py0 = y + row * scale;
            for dy in 0..scale {
                let py = py0 + dy;
                if py >= height {
                    continue;
                }
                let rowptr = unsafe { fb.add(py * stride) };
                for dx in 0..scale {
                    let px = px0 + dx;
                    if px >= width {
                        continue;
                    }
                    unsafe { rowptr.add(px).write_volatile(color) };
                }
            }
        }
    }
}

pub(crate) fn draw_text(
    fb: *mut u32,
    stride: usize,
    width: usize,
    height: usize,
    mut x: usize,
    mut y: usize,
    s: &[u8],
    fg: u32,
    bg: u32,
    scale: usize,
) -> usize {
    let cw = font::FONT_WIDTH * scale;
    let ch_h = font::FONT_HEIGHT * scale;

    for &ch in s {
        match ch {
            b'\r' => {}
            b'\n' => {
                y += ch_h + scale;
                x = 0;
            }
            _ => {
                if x + cw > width || y + ch_h > height {
                    return x;
                }
                draw_char(fb, stride, width, height, x, y, ch, fg, bg, scale);
                x += cw;
            }
        }
    }
    x
}

fn draw_dec(
    fb: *mut u32,
    stride: usize,
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    mut n: u64,
    fg: u32,
    bg: u32,
    scale: usize,
) -> usize {
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    if n == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        while n > 0 {
            i -= 1;
            buf[i] = b'0' + (n % 10) as u8;
            n /= 10;
        }
    }
    draw_text(fb, stride, width, height, x, y, &buf[i..], fg, bg, scale)
}

fn draw_hex(
    fb: *mut u32,
    stride: usize,
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    n: u64,
    fg: u32,
    bg: u32,
    scale: usize,
) -> usize {
    let mut buf = [0u8; 18];
    buf[0] = b'0';
    buf[1] = b'x';
    let mut i = 2;
    let mut started = false;
    for shift in (0..16).rev() {
        let d = ((n >> (shift * 4)) & 0xF) as u8;
        if d != 0 {
            started = true;
        }
        if started || shift == 0 {
            buf[i] = if d < 10 { b'0' + d } else { b'a' + d - 10 };
            i += 1;
        }
    }
    draw_text(fb, stride, width, height, x, y, &buf[..i], fg, bg, scale)
}

pub(crate) fn show_stage(msg: &[u8], fg: u32) {
    let fi = fb_info();
    unsafe {
        if (*fi).base.is_null() {
            return;
        }
        let y = (*fi).height.saturating_sub(40);
        fill_rect((*fi).base, (*fi).stride, 0, y, (*fi).width, 40, (*fi).bg);
        draw_text(
            (*fi).base,
            (*fi).stride,
            (*fi).width,
            (*fi).height,
            8,
            y + 4,
            msg,
            fg,
            (*fi).bg,
            2,
        );
    }
}

fn cpu_has_pat() -> bool {
    let info = core::arch::x86_64::__cpuid(1);
    (info.edx & (1 << 16)) != 0
}

/// 把 PAT4 设成 WC，并打开 CR4.PAT；配合 2MiB PDE 的 PAT 位使用
fn enable_pat_wc() {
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

fn debug_byte(b: u8) {
    unsafe { core::arch::asm!("out 0xE9, al", in("al") b) };
}

fn rdtsc() -> u64 {
    unsafe {
        let lo: u32;
        let hi: u32;
        core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack, preserves_flags));
        ((hi as u64) << 32) | lo as u64
    }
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

fn halt() -> ! {
    loop {
        unsafe { core::arch::asm!("cli; hlt") };
    }
}

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    debug_puts("PANIC\r\n");
    halt();
}
