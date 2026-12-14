//! 内存管理：内核页表、用户地址空间、ELF 加载。

#![allow(unsafe_op_in_unsafe_fn)]

mod elf;
mod paging;
mod user_space;

pub(crate) use elf::load_elf;
pub(crate) use paging::{
    PML5_PAGE, TOTAL_PAGES_ALL, USER_BASE, build_page_tables, map_mmio, mark_uc,
};
pub(crate) use user_space::{
    EMPTY_SPACE, USER_LIMIT, UserSpace, free_user_space, init_user_spaces, map_user_stack,
    new_user_space,
};
