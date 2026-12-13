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
mod ramfs;
mod rtc;
mod theme;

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
];

fn program_elf(name: &[u8]) -> Option<&'static [u8]> {
    PROGRAMS
        .iter()
        .find(|p| p.name == name)
        .map(|p| p.elf)
}

const SHELL_NAME: &[u8] = b"shell";

/// 用户地址空间基址：PML4[1]，512GiB，紧接在内核恒等映射之后
const USER_BASE: u64 = 0x0000_0080_0000_0000;

/// 恒等映射覆盖 0..512GiB（512 个 1GiB 的 PD）
const PD_COUNT: usize = 512;
const TOTAL_PAGES: usize = 2 + PD_COUNT;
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
    pub(crate) format: u32,
    pub(crate) masks: [u32; 4],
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
    format: 0,
    masks: [0; 4],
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
    .macro EXC_NOERR num
        sub rsp, 0x28
        mov rcx, \num
        xor edx, edx
        xor r8d, r8d
        xor r9d, r9d
        call exception_handler
        hlt
    .endm
    .macro EXC_ERR num
        mov rcx, \num
        mov rdx, [rsp]
        mov r8, [rsp + 8]
        mov r9, [rsp + 32]
        sub rsp, 0x28
        call exception_handler
        hlt
    .endm

    .global exc_de
    exc_de:
        EXC_NOERR 0
    .global exc_ud
    exc_ud:
        EXC_NOERR 6
    .global exc_df
    exc_df:
        EXC_ERR 8
    .global exc_gp
    exc_gp:
        EXC_ERR 13
    .global exc_pf
    exc_pf:
        EXC_ERR 14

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
        mov r9, rdx        # a2 first, rdx gets overwritten below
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
        mov r9, rdx        # a2 first, rdx gets overwritten below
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
    static mut user_rsp: u64;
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
        (*fi).format = fmt;
        (*fi).masks = masks;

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
        init_user_spaces(cr3, la57);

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

        // 实时时钟：先读一次，控制台初始化时就能画出右上角时间
        rtc::init();

        // 控制台必须在进用户态之前初始化，用户程序的 write 才能直接输出
        console::init();

        // 内存文件系统：根目录 + /readme.txt
        ramfs::init();
        show_stage(b"S13 ramfs ok", (*fi).green);

        // 进程 0 = idle，然后创建第一个用户进程（shell）
        sched::init_processes(cr3);
        let shell_elf = match program_elf(SHELL_NAME) {
            Some(e) => e,
            None => {
                show_stage(b"FAIL no shell", (*fi).red);
                halt();
            }
        };
        let shell_pid = match sched::spawn(shell_elf) {
            Some(pid) => pid,
            None => {
                show_stage(b"FAIL spawn", (*fi).red);
                halt();
            }
        };
        debug_puts("sched: shell pid=");
        debug_u64(shell_pid);
        debug_puts("\r\n");
        show_stage(b"S12 elf ok", (*fi).green);

        // ---- 9. M5：进入用户态 ----
        let t1 = rdtsc();
        debug_puts("stage2: setup cycles=");
        debug_u64(t1 - t0);
        debug_puts("\r\n");
        show_stage(b"S14 ring3", (*fi).green);
        debug_puts("stage2: entering ring 3\r\n");
        sched::start(shell_pid);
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

/// 新建一个进程地址空间：复制内核 PML4，再建立私有的用户 PDPT/PD/PT
pub(crate) fn new_user_space() -> Option<UserSpace> {
    unsafe {
        let pml4 = alloc_zeroed_page()?;
        let pdpt = alloc_zeroed_page()?;
        let pd = alloc_zeroed_page()?;
        let pt = alloc_zeroed_page()?;

        // 内核恒等映射、堆、framebuffer 都在 PML4[0]，直接复制整张主表
        core::ptr::copy_nonoverlapping(
            KERNEL_PML4 as *const u8,
            pml4 as *mut u8,
            4096,
        );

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

fn get_or_alloc_page(space: &UserSpace, va: u64) -> Option<(u64, bool)> {
    let pte = user_pte(space, va);
    if pte & 1 != 0 {
        Some((pte & !0xFFF, false))
    } else {
        let frame = frame::alloc_frame()?;
        map_user_page(space, va, frame as u64);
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
fn load_elf(space: &UserSpace, bytes: &[u8]) -> Option<u64> {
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
                let (pa, is_new) = get_or_alloc_page(space, va)?;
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

        // ---- 应用动态重定位 ----
        // 用户程序是 PIE（ET_DYN），但链接地址固定在 USER_BASE，
        // 内核又按链接地址加载，所以 R_X86_64_RELATIVE 只需要写入 addend。
        apply_user_relocations(space, bytes, hdr)?;

        Some(hdr.e_entry)
    }
}

#[repr(C)]
struct Elf64Dyn {
    d_tag: i64,
    d_val: u64,
}

#[repr(C)]
struct Elf64Rela {
    r_offset: u64,
    r_info: u64,
    r_addend: i64,
}

/// 把用户虚拟地址换算成 ELF 文件里的偏移
fn user_va_to_file(hdr: &Elf64Ehdr, bytes: &[u8], va: u64) -> Option<usize> {
    unsafe {
        for i in 0..hdr.e_phnum as usize {
            let off = hdr.e_phoff as usize + i * hdr.e_phentsize as usize;
            if off + core::mem::size_of::<Elf64Phdr>() > bytes.len() {
                return None;
            }
            let ph = &*(bytes.as_ptr().add(off) as *const Elf64Phdr);
            if ph.p_type != 1 {
                continue;
            }
            if va >= ph.p_vaddr && va < ph.p_vaddr + ph.p_filesz {
                return Some((ph.p_offset + (va - ph.p_vaddr)) as usize);
            }
        }
        None
    }
}

fn apply_user_relocations(
    space: &UserSpace,
    bytes: &[u8],
    hdr: &Elf64Ehdr,
) -> Option<()> {
    unsafe {
        // 找 PT_DYNAMIC
        let mut dyn_off = 0usize;
        let mut dyn_size = 0usize;
        for i in 0..hdr.e_phnum as usize {
            let off = hdr.e_phoff as usize + i * hdr.e_phentsize as usize;
            if off + core::mem::size_of::<Elf64Phdr>() > bytes.len() {
                return None;
            }
            let ph = &*(bytes.as_ptr().add(off) as *const Elf64Phdr);
            if ph.p_type == 2 {
                dyn_off = ph.p_offset as usize;
                dyn_size = ph.p_filesz as usize;
                break;
            }
        }
        if dyn_size == 0 {
            return Some(());
        }
        if dyn_off + dyn_size > bytes.len() {
            return None;
        }

        let mut rela_va = 0u64;
        let mut rela_sz = 0u64;
        let mut rela_ent = core::mem::size_of::<Elf64Rela>() as u64;

        let mut p = dyn_off;
        while p + core::mem::size_of::<Elf64Dyn>() <= dyn_off + dyn_size {
            let d = &*(bytes.as_ptr().add(p) as *const Elf64Dyn);
            match d.d_tag {
                0 => break,   // DT_NULL
                7 => rela_va = d.d_val,   // DT_RELA
                8 => rela_sz = d.d_val,   // DT_RELASZ
                9 => rela_ent = d.d_val,  // DT_RELAENT
                _ => {}
            }
            p += core::mem::size_of::<Elf64Dyn>();
        }

        if rela_va == 0 || rela_sz == 0 {
            return Some(());
        }
        if rela_ent as usize != core::mem::size_of::<Elf64Rela>() {
            debug_puts("elf: unsupported relaent\r\n");
            return None;
        }

        let mut count = rela_sz / rela_ent;
        let mut off = user_va_to_file(hdr, bytes, rela_va)?;
        while count > 0 {
            if off + core::mem::size_of::<Elf64Rela>() > bytes.len() {
                return None;
            }
            let r = &*(bytes.as_ptr().add(off) as *const Elf64Rela);
            match (r.r_info & 0xFFFF_FFFF) as u32 {
                8 => {
                    // R_X86_64_RELATIVE：加载地址 == 链接地址，所以值就是 addend
                    let (pa, _) = get_or_alloc_page(space, r.r_offset & !0xFFF)?;
                    let dst = (pa + (r.r_offset & 0xFFF)) as *mut u64;
                    dst.write_unaligned(r.r_addend as u64);
                }
                t => {
                    debug_puts("elf: unsupported reloc\r\n");
                    debug_u64(t as u64);
                    debug_puts("\r\n");
                    return None;
                }
            }
            off += rela_ent as usize;
            count -= 1;
        }

        Some(())
    }
}

fn map_user_stack(space: &UserSpace) -> Option<u64> {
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

/// 切换地址空间（不做 TLB 优化，切 CR3 即刷新）
pub(crate) fn switch_cr3(root: u64) {
    unsafe { core::arch::asm!("mov cr3, {}", in(reg) root) };
}

/// 更新 syscall 入口和 TSS.RSP0 使用的内核栈顶
pub(crate) fn set_kernel_stack(top: u64) {
    unsafe {
        core::ptr::write(addr_of_mut!(kernel_rsp), top);
        let tss = addr_of_mut!(TSS) as *mut u8;
        (tss.add(4) as *mut u64).write_unaligned(top);
    }
}

pub(crate) fn user_rsp_get() -> u64 {
    unsafe { core::ptr::read(addr_of!(user_rsp)) }
}

pub(crate) fn user_rsp_set(v: u64) {
    unsafe { core::ptr::write(addr_of_mut!(user_rsp), v) }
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
pub extern "efiapi" fn exception_handler(vector: u64, err: u64, rip: u64, rsp: u64) -> ! {
    let cr2: u64;
    unsafe { core::arch::asm!("mov {}, cr2", out(reg) cr2) };
    debug_puts("EXC vector=");
    debug_u64(vector);
    debug_puts(" err=");
    debug_hex(err);
    debug_puts(" rip=");
    debug_hex(rip);
    debug_puts(" cr2=");
    debug_hex(cr2);
    debug_puts(" rsp=");
    debug_hex(rsp);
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

/// 用户地址空间里已映射的范围：1MiB 程序段 + 16KiB 用户栈
const USER_LIMIT: u64 = 0x0010_4000;

/// 传给用户态的启动/运行信息，布局必须和 `user/src/sys.rs` 完全一致
#[repr(C)]
pub(crate) struct SysInfo {
    version: [u8; 16],
    free_frames: u64,
    heap_base: u64,
    heap_pages: u64,
    fb_width: u64,
    fb_height: u64,
    pixel_format: u64,
    pat: u64,
    la57: u64,
    lapic_hz: u64,
    tick_hz: u64,
    ticks: u64,
    console_cols: u64,
    console_scale: u64,
}

fn sysinfo_fill() -> SysInfo {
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

/// 用户态发来的绘图命令，必须和 `user/src/sys.rs` 的 `GfxCmd` 完全一致
#[repr(C)]
struct GfxCmd {
    op: u32, // 0 = 填充矩形，1 = 文字，2 = 单色位图
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    scale: u32,
    fg: u32, // 0xRRGGBB
    bg: u32, // 0xRRGGBB
    ptr: u64,
    len: u64,
}

/// 文件信息，必须和 `user/src/sys.rs` 的 `Stat` 完全一致
#[repr(C)]
struct Stat {
    kind: u32, // 0 = 文件，1 = 目录
    _pad: u32,
    size: u64,
}

fn pack_rgb(rgb: u32) -> u32 {
    let fi = unsafe { &*fb_info() };
    pack_pixel(
        fi.format,
        &fi.masks,
        ((rgb >> 16) & 0xFF) as u8,
        ((rgb >> 8) & 0xFF) as u8,
        (rgb & 0xFF) as u8,
    )
}

fn gfx_fill_rect(x: i32, y: i32, w: u32, h: u32, color: u32) {
    let fi = unsafe { &*fb_info() };
    let x0 = (x as i64).clamp(0, fi.width as i64) as usize;
    let y0 = (y as i64).clamp(0, fi.height as i64) as usize;
    let x1 = ((x as i64) + w as i64).clamp(0, fi.width as i64) as usize;
    let y1 = ((y as i64) + h as i64).clamp(0, fi.height as i64) as usize;
    if x1 > x0 && y1 > y0 {
        fill_rect(fi.base, fi.stride, x0, y0, x1 - x0, y1 - y0, color);
    }
}

/// 单色位图：每行 `(w + 7) / 8` 字节，最高位是最左像素
fn gfx_bitmap(cmd: &GfxCmd, data: &[u8]) {
    let w = (cmd.w as usize).min(128);
    let h = (cmd.h as usize).min(128);
    let rb = (w + 7) / 8;
    if w == 0 || h == 0 || data.len() < rb * h {
        return;
    }
    let scale = cmd.scale.clamp(1, 8) as i32;
    let fg = pack_rgb(cmd.fg);
    let bg = pack_rgb(cmd.bg);
    for row in 0..h {
        for col in 0..w {
            let on = data[row * rb + col / 8] & (0x80 >> (col % 8)) != 0;
            gfx_fill_rect(
                cmd.x + col as i32 * scale,
                cmd.y + row as i32 * scale,
                scale as u32,
                scale as u32,
                if on { fg } else { bg },
            );
        }
    }
}

/// 把用户传来的 (ptr, len) 校验后变成切片，越界一律返回 None
fn user_slice(ptr: u64, len: u64) -> Option<&'static mut [u8]> {
    if len == 0 || ptr < USER_BASE {
        return None;
    }
    let off = ptr - USER_BASE;
    if off.checked_add(len)? > USER_LIMIT {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts_mut(ptr as *mut u8, len as usize) })
}

/// 只读版本，给路径用
fn user_path(ptr: u64, len: u64) -> Option<&'static [u8]> {
    if len == 0 || ptr < USER_BASE {
        return None;
    }
    let off = ptr - USER_BASE;
    if off.checked_add(len)? > USER_LIMIT {
        return None;
    }
    Some(unsafe { core::slice::from_raw_parts(ptr as *const u8, len as usize) })
}

#[unsafe(no_mangle)]
pub extern "efiapi" fn syscall_dispatch(sysno: u64, arg0: u64, arg1: u64, arg2: u64) -> u64 {
    match sysno {
        // exit(code)
        0 => {
            debug_puts("USER: exit\r\n");
            crate::sched::exit(arg0);
        }

        // write(fd, buf, len) -> 写入字节数
        1 => {
            let buf = match user_slice(arg1, arg2) {
                Some(b) => b,
                None => {
                    debug_puts("USER: write bad buffer\r\n");
                    return u64::MAX;
                }
            };
            match arg0 {
                1 => console::write(buf),
                2 => {
                    console::set_fg(theme::current().error);
                    console::write(buf);
                    console::reset_fg();
                }
                3 => {
                    console::set_fg(theme::current().accent);
                    console::write(buf);
                    console::reset_fg();
                }
                fd if fd >= ramfs::FD_FIRST => {
                    return match ramfs::write_fd(fd, buf) {
                        Some(n) => n as u64,
                        None => u64::MAX,
                    };
                }
                _ => {
                    debug_puts("USER: write bad fd\r\n");
                    return u64::MAX;
                }
            }
            arg2
        }

        // read(fd, buf, len) -> 读到的字节数
        2 => {
            let buf = match user_slice(arg1, arg2) {
                Some(b) => b,
                None => {
                    debug_puts("USER: read bad buffer\r\n");
                    return u64::MAX;
                }
            };

            // 文件/目录：直接交给 ramfs
            if arg0 >= ramfs::FD_FIRST {
                return match ramfs::read_fd(arg0, buf) {
                    Some(n) => n as u64,
                    None => u64::MAX,
                };
            }

            if arg0 != 0 {
                debug_puts("USER: read bad fd\r\n");
                return u64::MAX;
            }
            // syscall 入口用 FMASK 清了 IF，这里只能自己开中断再睡：
            // 定时器会把 CPU 切到 idle，下一个 tick 再切回来，顺便让 ticks 走起来
            let first = loop {
                if let Some(c) = keyboard::poll() {
                    break c;
                }
                unsafe { core::arch::asm!("sti; hlt; cli") }
            };
            buf[0] = first;
            let mut n = 1;
            while n < buf.len() {
                match keyboard::poll() {
                    Some(c) => {
                        buf[n] = c;
                        n += 1;
                    }
                    None => break,
                }
            }
            n as u64
        }

        // clear()
        3 => {
            console::init();
            0
        }

        // reboot()，不返回
        4 => sched::reboot(),

        // poweroff()，不返回
        5 => sched::poweroff(),

        // sysinfo(buf, len) -> 0 成功，u64::MAX 失败
        6 => {
            let buf = match user_slice(arg0, arg1) {
                Some(b) => b,
                None => {
                    debug_puts("USER: sysinfo bad buffer\r\n");
                    return u64::MAX;
                }
            };
            let size = core::mem::size_of::<SysInfo>();
            if buf.len() < size {
                return u64::MAX;
            }
            let info = sysinfo_fill();
            let bytes = unsafe {
                core::slice::from_raw_parts(&info as *const SysInfo as *const u8, size)
            };
            buf[..size].copy_from_slice(bytes);
            0
        }

        // open(path, len, flags) -> fd，失败 u64::MAX
        7 => {
            let path = match user_path(arg0, arg1) {
                Some(p) => p,
                None => return u64::MAX,
            };
            match ramfs::open(path, arg2 as u32) {
                Some(fd) => fd,
                None => u64::MAX,
            }
        }

        // close(fd) -> 0，失败 u64::MAX
        8 => {
            if ramfs::close(arg0) {
                0
            } else {
                u64::MAX
            }
        }

        // unlink(path, len) -> 0，失败 u64::MAX
        9 => {
            let path = match user_path(arg0, arg1) {
                Some(p) => p,
                None => return u64::MAX,
            };
            if ramfs::unlink(path) {
                0
            } else {
                u64::MAX
            }
        }

        // mkdir(path, len) -> 0，失败 u64::MAX
        10 => {
            let path = match user_path(arg0, arg1) {
                Some(p) => p,
                None => return u64::MAX,
            };
            if ramfs::mkdir(path) {
                0
            } else {
                u64::MAX
            }
        }

        // spawn(name, len) -> pid，失败 u64::MAX
        11 => {
            let name = match user_path(arg0, arg1) {
                Some(p) => p,
                None => return u64::MAX,
            };
            let elf = match program_elf(name) {
                Some(e) => e,
                None => return u64::MAX,
            };
            match sched::spawn(elf) {
                Some(pid) => pid,
                None => u64::MAX,
            }
        }

        // exec(name, len)：成功不返回，失败 u64::MAX
        12 => {
            let name = match user_path(arg0, arg1) {
                Some(p) => p,
                None => return u64::MAX,
            };
            let elf = match program_elf(name) {
                Some(e) => e,
                None => return u64::MAX,
            };
            sched::exec(elf)
        }

        // wait(pid) -> 退出码，失败 u64::MAX
        13 => sched::wait(arg0),

        // getpid() -> pid
        14 => sched::current_pid(),

        // ps()：内核直接把进程表打印到控制台
        15 => {
            sched::ps();
            0
        }

        // cursor(enable)：开关闪烁光标
        16 => {
            console::cursor_enable(arg0 != 0);
            0
        }

        // cursor_col(col)：把光标移到当前行指定列
        17 => {
            console::set_cursor_col(arg0 as usize);
            0
        }

        // gfx(cmd, len)：用户态绘图（填充 / 文字 / 单色位图）
        18 => {
            let size = core::mem::size_of::<GfxCmd>() as u64;
            if arg1 < size {
                return u64::MAX;
            }
            if user_slice(arg0, size).is_none() {
                return u64::MAX;
            }
            let cmd = unsafe { core::ptr::read_unaligned(arg0 as *const GfxCmd) };
            match cmd.op {
                0 => gfx_fill_rect(cmd.x, cmd.y, cmd.w, cmd.h, pack_rgb(cmd.fg)),
                1 => {
                    let s = match user_path(cmd.ptr, cmd.len) {
                        Some(s) => s,
                        None => return u64::MAX,
                    };
                    let fi = unsafe { &*fb_info() };
                    draw_text(
                        fi.base,
                        fi.stride,
                        fi.width,
                        fi.height,
                        cmd.x.max(0) as usize,
                        cmd.y.max(0) as usize,
                        s,
                        pack_rgb(cmd.fg),
                        pack_rgb(cmd.bg),
                        cmd.scale.clamp(1, 4) as usize,
                    );
                }
                2 => {
                    let data = match user_path(cmd.ptr, cmd.len) {
                        Some(d) => d,
                        None => return u64::MAX,
                    };
                    gfx_bitmap(&cmd, data);
                }
                _ => return u64::MAX,
            }
            0
        }

        // header(mode)：0 = shell，1 = Settings，2 = Text Editor，3 = Games
        19 => {
            console::set_header(arg0 as u32);
            0
        }

        // setarg(path, len)：设置下一个 spawn 进程的参数
        20 => {
            let path = match user_path(arg0, arg1) {
                Some(p) => p,
                None => return u64::MAX,
            };
            if sched::set_arg(path) {
                0
            } else {
                u64::MAX
            }
        }

        // getarg(buf, len) -> 参数长度
        21 => {
            let buf = match user_slice(arg0, arg1) {
                Some(b) => b,
                None => return u64::MAX,
            };
            sched::get_arg(buf) as u64
        }

        // theme_get(buf, len) -> 当前主题编号，同时拷贝 Theme 结构
        22 => {
            let buf = match user_slice(arg0, arg1) {
                Some(b) => b,
                None => return u64::MAX,
            };
            let th = theme::current();
            let bytes = unsafe {
                core::slice::from_raw_parts(&th as *const theme::Theme as *const u8, core::mem::size_of::<theme::Theme>())
            };
            if buf.len() < bytes.len() {
                return u64::MAX;
            }
            buf[..bytes.len()].copy_from_slice(bytes);
            theme::index() as u64
        }

        // theme_set(index) -> 0 / u64::MAX
        23 => {
            if theme::set(arg0 as usize) {
                0
            } else {
                u64::MAX
            }
        }

        // blink_set(ticks)
        24 => {
            console::set_blink_period(arg0 as u32);
            0
        }

        // blink_get() -> ticks
        25 => console::blink_period() as u64,

        // console_scale_set(scale)
        26 => {
            console::set_font_scale(arg0 as usize);
            0
        }

        // console_scale_get() -> scale
        27 => console::font_scale() as u64,

        // tz_get() -> 整小时 UTC 时差（有符号）
        29 => rtc::offset() as i64 as u64,

        // tz_set(hours) -> 0 / u64::MAX
        30 => {
            let hours = arg0 as i64 as i32;
            if rtc::set_offset(hours) {
                0
            } else {
                u64::MAX
            }
        }

        // read_nb(fd, buf, len) -> 读到的字节数，0 表示当前没输入
        31 => {
            if arg0 != 0 {
                return u64::MAX;
            }
            let buf = match user_slice(arg1, arg2) {
                Some(b) => b,
                None => return u64::MAX,
            };
            let mut n = 0usize;
            while n < buf.len() {
                match keyboard::poll() {
                    Some(c) => {
                        buf[n] = c;
                        n += 1;
                    }
                    None => break,
                }
            }
            n as u64
        }

        // sleep_ticks(n)：睡到当前 tick + n
        32 => {
            let start = sched::ticks();
            let target = start.saturating_add(arg0);
            while sched::ticks() < target {
                unsafe { core::arch::asm!("sti; hlt; cli") };
            }
            0
        }

        // ticks() -> 当前定时器 tick
        33 => sched::ticks(),

        // stat(path, len, buf) -> 0 / u64::MAX
        28 => {
            let path = match user_path(arg0, arg1) {
                Some(p) => p,
                None => return u64::MAX,
            };
            let size = core::mem::size_of::<Stat>() as u64;
            let buf = match user_slice(arg2, size) {
                Some(b) => b,
                None => return u64::MAX,
            };
            match ramfs::stat(path) {
                Some((is_dir, file_size)) => {
                    let st = Stat {
                        kind: is_dir as u32,
                        _pad: 0,
                        size: file_size as u64,
                    };
                    let bytes = unsafe {
                        core::slice::from_raw_parts(&st as *const Stat as *const u8, size as usize)
                    };
                    buf[..size as usize].copy_from_slice(bytes);
                    0
                }
                None => u64::MAX,
            }
        }

        _ => {
            debug_puts("USER: unknown syscall\r\n");
            u64::MAX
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
            in("rdx") 0x202_u64,  // RFLAGS: IF=1，用户态可以被定时器抢占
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
