//! ELF64 加载：PT_LOAD 段复制和 R_X86_64_RELATIVE 重定位。

use super::paging::USER_BASE;
use super::user_space::{UserSpace, get_or_alloc_page};
use crate::{debug_puts, debug_u64};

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

/// 把 ELF64 的 PT_LOAD 段加载到用户地址空间。
/// 多个段可能共享同一个虚拟页，所以页已经存在时直接复用，不能重新清零。
pub(crate) fn load_elf(space: &UserSpace, bytes: &[u8]) -> Option<u64> {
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

fn apply_user_relocations(space: &UserSpace, bytes: &[u8], hdr: &Elf64Ehdr) -> Option<()> {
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
                0 => break,              // DT_NULL
                7 => rela_va = d.d_val,  // DT_RELA
                8 => rela_sz = d.d_val,  // DT_RELASZ
                9 => rela_ent = d.d_val, // DT_RELAENT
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
