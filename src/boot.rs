//! EFI 启动流程：GOP、页表、描述符表、ExitBootServices、堆、ELF 和首个进程。

#![allow(unsafe_op_in_unsafe_fn)]

use alloc::boxed::Box;
use alloc::vec::Vec;
use core::ffi::c_void;
use core::ptr::null_mut;

use crate::efi::{
    EFI_LOADER_DATA, EFI_SUCCESS, EfiBootServices, EfiGraphicsOutputModeInformation,
    EfiGraphicsOutputProtocol, EfiHandle, EfiMemoryDescriptor, EfiStatus, EfiSystemTable, GOP_GUID,
};
use crate::{
    PML5_PAGE, SHELL_NAME, TOTAL_PAGES_ALL, USER_BASE, build_gdt, build_idt, build_page_tables,
    console, cpu_has_pat, debug_hex, debug_puts, debug_u64, enable_pat_wc, enable_syscall, fat32,
    fb_info, fill, fill_rect, frame, halt, heap, idt_ptr, init_user_spaces, kinfo, kstack_top,
    load_tables, pack_pixel, program_elf, ramfs, rtc, sched, show_stage, virtio_blk,
};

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
        let count = used.checked_div(desc_size).unwrap_or(0);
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
        sched::init(pt_phys, idt_ptr());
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

        // ---- 8.55 virtio-blk + FAT32 ----
        virtio_blk::debug_status();
        if fat32::init() {
            debug_puts("fat32: mounted at /disk\r\n");
        } else {
            debug_puts("fat32: no disk\r\n");
        }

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

fn rdtsc() -> u64 {
    unsafe {
        let lo: u32;
        let hi: u32;
        core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack, preserves_flags));
        ((hi as u64) << 32) | lo as u64
    }
}
