//! LAPIC 定时器 + 进程调度。
//!
//! 每个进程有：
//! - 独立的用户地址空间（CR3）
//! - 独立的内核栈（syscall 入口和 TSS.RSP0 都指向它）
//! - 一个保存在自己内核栈上的寄存器帧
//!
//! 定时器中断到来时，`timer_stub` 把 15 个通用寄存器压栈，调用
//! `schedule`；`schedule` 换栈、换 CR3，返回下一个进程的栈指针，
//! 桩代码恢复寄存器后 `iretq` 回到那个进程。

#![allow(unsafe_op_in_unsafe_fn)]

use core::cell::UnsafeCell;

use crate::fd::FdTable;
use crate::frame;
use crate::vfs;
use crate::{
    EMPTY_SPACE, UserSpace, console, enter_user, free_user_space, load_elf, map_user_stack,
    new_user_space, set_kernel_stack, switch_cr3, user_rsp_get, user_rsp_set,
};

const LAPIC_BASE: u64 = 0xFEE0_0000;
const TIMER_VECTOR: usize = 0x20;
pub const MAX_PROCS: usize = 8;
const KSTACK_PAGES: usize = 4; // 16 KiB
pub use shared::ARG_MAX;

pub const ST_FREE: u8 = 0;
pub const ST_READY: u8 = 1;
pub const ST_RUNNING: u8 = 2;
pub const ST_BLOCKED: u8 = 3;
pub const ST_ZOMBIE: u8 = 4;

struct SyncCell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for SyncCell<T> {}

#[derive(Clone, Copy)]
pub struct Process {
    pub state: u8,
    pub pid: u64,
    pub parent: u64,
    pub exit_code: u64,
    pub space: UserSpace,
    pub kstack: u64,
    pub kstack_top: u64,
    pub saved_rsp: u64,
    pub user_rsp: u64,
    pub entry: u64,
    pub user_stack: u64,
    pub argv: [u8; ARG_MAX],
    pub argv_len: usize,
    pub fds: FdTable,
    pub cwd: [u8; vfs::PATH_MAX],
    pub cwd_len: usize,
}

const PROC_EMPTY: Process = Process {
    state: ST_FREE,
    pid: 0,
    parent: 0,
    exit_code: 0,
    space: EMPTY_SPACE,
    kstack: 0,
    kstack_top: 0,
    saved_rsp: 0,
    user_rsp: 0,
    entry: 0,
    user_stack: 0,
    argv: [0; ARG_MAX],
    argv_len: 0,
    fds: FdTable::new(),
    cwd: [0; vfs::PATH_MAX],
    cwd_len: 0,
};

struct Sched {
    procs: [Process; MAX_PROCS],
    current: usize,
    next_pid: u64,
    kernel_root: u64,
    ticks: u64,
    lapic_freq: u64,
    tick_hz: u64,
}

static SCHED: SyncCell<Sched> = SyncCell(UnsafeCell::new(Sched {
    procs: [PROC_EMPTY; MAX_PROCS],
    current: 0,
    next_pid: 1,
    kernel_root: 0,
    ticks: 0,
    lapic_freq: 0,
    tick_hz: 0,
}));

fn sched() -> *mut Sched {
    SCHED.0.get()
}

core::arch::global_asm!(
    r#"
    .section .text
    .global timer_stub
timer_stub:
    push rax
    push rbx
    push rcx
    push rdx
    push rsi
    push rdi
    push rbp
    push r8
    push r9
    push r10
    push r11
    push r12
    push r13
    push r14
    push r15
    mov rcx, rsp
    sub rsp, 0x28
    call schedule
    add rsp, 0x28
    mov rsp, rax
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rbp
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    iretq

    # 直接从内核跳到某个进程保存的寄存器帧（用于 exit / start）
    .global resume_frame
resume_frame:
    mov rsp, rcx
    pop r15
    pop r14
    pop r13
    pop r12
    pop r11
    pop r10
    pop r9
    pop r8
    pop rbp
    pop rdi
    pop rsi
    pop rdx
    pop rcx
    pop rbx
    pop rax
    iretq
    "#
);

unsafe extern "C" {
    fn timer_stub();
}

unsafe extern "efiapi" {
    fn resume_frame(rsp: u64) -> !;
}

unsafe fn lapic_write(off: u32, value: u32) {
    unsafe {
        core::ptr::write_volatile((LAPIC_BASE + off as u64) as *mut u32, value);
    }
}

unsafe fn lapic_read(off: u32) -> u32 {
    unsafe { core::ptr::read_volatile((LAPIC_BASE + off as u64) as *const u32) }
}

unsafe fn inb(port: u16) -> u8 {
    let v: u8;
    core::arch::asm!("in al, dx", in("dx") port, out("al") v);
    v
}

unsafe fn outb(port: u16, v: u8) {
    core::arch::asm!("out dx, al", in("dx") port, in("al") v);
}

unsafe fn outw(port: u16, v: u16) {
    core::arch::asm!("out dx, ax", in("dx") port, in("ax") v);
}

/// 用 8254 PIT 通道 2 做一段已知延迟（门控 + 输出位 5 轮询）
unsafe fn pit_wait_ms(ms: u64) {
    let divisor = ((1_193_182u64 * ms) / 1000) as u16;
    let p61 = inb(0x61);
    outb(0x61, (p61 & !0x02) & !0x01); // gate low, speaker off
    outb(0x61, (p61 & !0x02) | 0x01); // gate high
    outb(0x43, 0xB0); // channel 2, mode 0, lobyte/hibyte, binary
    outb(0x42, (divisor & 0xFF) as u8);
    outb(0x42, (divisor >> 8) as u8);
    while inb(0x61) & 0x20 == 0 {}
}

/// 用 PIT 的 50ms 窗口测 LAPIC 定时器的实际频率
unsafe fn calibrate_lapic() -> u64 {
    lapic_write(0x320, TIMER_VECTOR as u32); // one-shot
    lapic_write(0x380, 0xFFFF_FFFF);
    pit_wait_ms(50);
    let remaining = lapic_read(0x390) as u64;
    let elapsed = 0xFFFF_FFFFu64.saturating_sub(remaining);
    let freq = elapsed * 20;
    if !(1_000_000..=10_000_000_000).contains(&freq) {
        100_000_000 // 校准失败时退回一个保守值
    } else {
        freq
    }
}

pub fn init(pt_phys: u64, idt: *mut crate::IdtEntry) {
    unsafe {
        // LAPIC 是 MMIO，必须走 UC
        crate::mark_uc(pt_phys, LAPIC_BASE);
        core::arch::asm!("invlpg [{}]", in(reg) LAPIC_BASE);

        // IDT 0x20 -> timer_stub
        crate::set_idt_entry(idt, TIMER_VECTOR, timer_stub as *const () as u64, 0, 0);

        // 打开 LAPIC
        lapic_write(0xF0, 0x1FF); // SVR: enable + spurious 0xFF
        lapic_write(0x80, 0); // TPR = 0
        lapic_write(0x3E0, 0x3); // divide by 16

        let freq = calibrate_lapic();
        let hz = 100u64;
        let count = ((freq / hz) as u32).max(10_000);

        // 周期定时器，向量 0x20
        lapic_write(0x320, (TIMER_VECTOR as u32) | (1 << 17));
        lapic_write(0x380, count);

        let s = sched();
        (*s).lapic_freq = freq;
        (*s).tick_hz = hz;
        crate::debug_puts("timer: lapic=");
        crate::debug_u64(freq);
        crate::debug_puts(" Hz, tick=");
        crate::debug_u64(count as u64);
        crate::debug_puts(" (100 Hz)\r\n");
    }
}

fn push(sp: &mut u64, value: u64) {
    *sp -= 8;
    unsafe { core::ptr::write(*sp as *mut u64, value) };
}

/// 构造“第一次被调度”的寄存器帧。
/// iretq 需要的字段在栈上，15 个通用寄存器占位在更上面。
fn build_user_thread(kstack: u64, entry: u64, user_stack: u64) -> u64 {
    unsafe { core::ptr::write_bytes(kstack as *mut u8, 0, KSTACK_PAGES * 4096) };
    let top = kstack + (KSTACK_PAGES * 4096) as u64;
    let mut sp = top;

    push(&mut sp, 0x1b); // SS
    push(&mut sp, user_stack); // RSP
    push(&mut sp, 0x202); // RFLAGS: IF=1
    push(&mut sp, 0x23); // CS
    push(&mut sp, entry); // RIP
    for _ in 0..15 {
        push(&mut sp, 0);
    }
    sp
}

/// 内核线程（idle）的初始帧：同 CPL，只弹 RIP/CS/RFLAGS
fn build_kernel_thread(kstack: u64, entry: u64) -> u64 {
    unsafe { core::ptr::write_bytes(kstack as *mut u8, 0, KSTACK_PAGES * 4096) };
    let top = kstack + (KSTACK_PAGES * 4096) as u64;
    let mut sp = top;

    push(&mut sp, 0x10); // SS（同 CPL 时 iretq 不会弹，但保留旧布局）
    push(&mut sp, top); // RSP
    push(&mut sp, 0x2); // RFLAGS: IF=0，idle_main 自己 sti
    push(&mut sp, 0x08); // CS
    push(&mut sp, entry); // RIP
    for _ in 0..15 {
        push(&mut sp, 0);
    }
    sp
}

fn alloc_kstack() -> Option<u64> {
    let base = frame::alloc_frames(KSTACK_PAGES)? as u64;
    unsafe { core::ptr::write_bytes(base as *mut u8, 0, KSTACK_PAGES * 4096) };
    Some(base)
}

/// 创建进程 0（idle）。必须在页帧分配器初始化之后调用。
pub fn init_processes(kernel_root: u64) {
    let s = sched();
    unsafe {
        (*s).procs = [PROC_EMPTY; MAX_PROCS];
        (*s).current = 0;
        (*s).next_pid = 1;
        (*s).kernel_root = kernel_root;
        (*s).ticks = 0;

        let kstack = match alloc_kstack() {
            Some(k) => k,
            None => {
                crate::debug_puts("sched: no idle stack\r\n");
                crate::halt();
            }
        };
        let kstack_top = kstack + (KSTACK_PAGES * 4096) as u64;
        (*s).procs[0] = Process {
            state: ST_RUNNING,
            pid: 0,
            parent: 0,
            exit_code: 0,
            space: EMPTY_SPACE,
            kstack,
            kstack_top,
            saved_rsp: build_kernel_thread(kstack, idle_main as *const () as u64),
            user_rsp: 0,
            entry: idle_main as *const () as u64,
            user_stack: kstack_top,
            argv: [0; ARG_MAX],
            argv_len: 0,
            fds: FdTable::new(),
            cwd: root_cwd(),
            cwd_len: 1,
        };

        crate::debug_puts("sched: idle stack=");
        crate::debug_hex(kstack);
        crate::debug_puts("\r\n");
    }
}

fn find_pid(s: *mut Sched, pid: u64) -> Option<usize> {
    unsafe {
        for i in 0..MAX_PROCS {
            if (*s).procs[i].state != ST_FREE && (*s).procs[i].pid == pid {
                return Some(i);
            }
        }
    }
    None
}

/// 把 CPU 切到进程 `idx`：CR3、TSS.RSP0、syscall 内核栈
fn activate(s: *mut Sched, idx: usize) {
    unsafe {
        let p = &(*s).procs[idx];
        let root = if p.space.root != 0 {
            p.space.root
        } else {
            (*s).kernel_root
        };
        switch_cr3(root);
        set_kernel_stack(p.kstack_top);
        user_rsp_set(p.user_rsp);
    }
}

/// 启动第一个进程（从内核直接跳到它的用户态帧）
pub fn start(pid: u64) -> ! {
    let s = sched();
    let idx = match find_pid(s, pid) {
        Some(i) => i,
        None => {
            crate::debug_puts("sched: start bad pid\r\n");
            crate::halt();
        }
    };
    unsafe {
        // 把原来的 current（启动时是 idle）放回 READY
        let prev = (*s).current;
        if prev != idx && (*s).procs[prev].state == ST_RUNNING {
            (*s).procs[prev].state = ST_READY;
        }
        (*s).current = idx;
        (*s).procs[idx].state = ST_RUNNING;
        activate(s, idx);
        resume_frame((*s).procs[idx].saved_rsp);
    }
}

/// 创建一个新进程，从内嵌 ELF 开始执行
pub fn spawn(elf: &'static [u8]) -> Option<u64> {
    let s = sched();
    unsafe {
        let idx = (1..MAX_PROCS).find(|&i| (*s).procs[i].state == ST_FREE)?;

        let space = new_user_space()?;
        let entry = match load_elf(&space, elf) {
            Some(e) => e,
            None => {
                free_user_space(&space);
                return None;
            }
        };
        let user_stack = match map_user_stack(&space) {
            Some(st) => st,
            None => {
                free_user_space(&space);
                return None;
            }
        };
        let kstack = match alloc_kstack() {
            Some(k) => k,
            None => {
                free_user_space(&space);
                return None;
            }
        };

        let pid = (*s).next_pid;
        (*s).next_pid += 1;
        let parent_pid = (*s).procs[(*s).current].pid;
        let kstack_top = kstack + (KSTACK_PAGES * 4096) as u64;
        let parent_argv = (*s).procs[(*s).current].argv;
        let parent_argv_len = (*s).procs[(*s).current].argv_len;
        let parent_cwd = (*s).procs[(*s).current].cwd;
        let parent_cwd_len = (*s).procs[(*s).current].cwd_len;

        (*s).procs[idx] = Process {
            state: ST_READY,
            pid,
            parent: parent_pid,
            exit_code: 0,
            space,
            kstack,
            kstack_top,
            saved_rsp: build_user_thread(kstack, entry, user_stack),
            user_rsp: user_stack,
            entry,
            user_stack,
            argv: parent_argv,
            argv_len: parent_argv_len,
            fds: FdTable::new(),
            cwd: parent_cwd,
            cwd_len: parent_cwd_len,
        };

        crate::debug_puts("sched: spawn pid=");
        crate::debug_u64(pid);
        crate::debug_puts(" entry=");
        crate::debug_hex(entry);
        crate::debug_puts("\r\n");
        Some(pid)
    }
}

fn reap(s: *mut Sched, idx: usize) {
    unsafe {
        if idx == 0 || (*s).procs[idx].state == ST_FREE {
            return;
        }
        let p = &mut (*s).procs[idx];
        free_user_space(&p.space);
        if p.kstack != 0 {
            for i in 0..KSTACK_PAGES {
                frame::free_frame((p.kstack as usize) + i * 4096);
            }
        }
        *p = PROC_EMPTY;
    }
}

/// 回收没有存活父进程的僵尸（例如父进程先退出了）
fn reap_orphans(s: *mut Sched, cur: usize) {
    unsafe {
        for i in 1..MAX_PROCS {
            if i == cur || (*s).procs[i].state != ST_ZOMBIE {
                continue;
            }
            let parent = (*s).procs[i].parent;
            let alive = find_pid(s, parent).is_some();
            if !alive {
                reap(s, i);
            }
        }
    }
}

fn pick_next(s: *mut Sched, cur: usize) -> usize {
    unsafe {
        for k in 1..=MAX_PROCS {
            let i = (cur + k) % MAX_PROCS;
            if (*s).procs[i].state == ST_READY {
                return i;
            }
        }
        cur
    }
}

#[unsafe(no_mangle)]
pub extern "efiapi" fn schedule(saved_rsp: u64) -> u64 {
    let s = sched();
    unsafe {
        lapic_write(0xB0, 0); // EOI
        crate::console::cursor_tick();
        crate::rtc::tick();

        let cur = (*s).current;
        (*s).procs[cur].saved_rsp = saved_rsp;
        (*s).procs[cur].user_rsp = user_rsp_get();
        if (*s).procs[cur].state == ST_RUNNING {
            (*s).procs[cur].state = ST_READY;
        }

        reap_orphans(s, cur);

        let next = pick_next(s, cur);
        (*s).current = next;
        (*s).procs[next].state = ST_RUNNING;
        (*s).ticks = (*s).ticks.wrapping_add(1);

        activate(s, next);
        (*s).procs[next].saved_rsp
    }
}

/// 当前进程退出：标成僵尸、唤醒父进程，然后切到下一个进程
pub fn exit(code: u64) -> ! {
    let s = sched();
    unsafe {
        let cur = (*s).current;
        (*s).procs[cur].state = ST_ZOMBIE;
        (*s).procs[cur].exit_code = code;

        let parent = (*s).procs[cur].parent;
        if let Some(pi) = find_pid(s, parent)
            && (*s).procs[pi].state == ST_BLOCKED
        {
            (*s).procs[pi].state = ST_READY;
        }

        let next = pick_next(s, cur);
        (*s).current = next;
        (*s).procs[next].state = ST_RUNNING;
        activate(s, next);
        resume_frame((*s).procs[next].saved_rsp);
    }
}

/// 等待子进程退出。子进程还没退出时阻塞当前进程。
pub fn wait(pid: u64) -> u64 {
    let s = sched();
    unsafe {
        let cur = (*s).current;
        let mypid = (*s).procs[cur].pid;

        loop {
            let Some(i) = find_pid(s, pid) else {
                return u64::MAX;
            };
            if (*s).procs[i].parent != mypid {
                return u64::MAX;
            }
            if (*s).procs[i].state == ST_ZOMBIE {
                let code = (*s).procs[i].exit_code;
                reap(s, i);
                return code;
            }

            // 让出 CPU，等子进程退出时被 exit 唤醒
            (*s).procs[cur].state = ST_BLOCKED;
            core::arch::asm!("sti; hlt; cli");
            (*s).procs[cur].state = ST_RUNNING;
        }
    }
}

/// 用新 ELF 替换当前进程映像。成功不返回，失败返回 u64::MAX。
pub fn exec(elf: &'static [u8]) -> u64 {
    let s = sched();
    unsafe {
        let cur = (*s).current;

        let space = match new_user_space() {
            Some(sp) => sp,
            None => return u64::MAX,
        };
        let entry = match load_elf(&space, elf) {
            Some(e) => e,
            None => {
                free_user_space(&space);
                return u64::MAX;
            }
        };
        let user_stack = match map_user_stack(&space) {
            Some(st) => st,
            None => {
                free_user_space(&space);
                return u64::MAX;
            }
        };

        // 先切到新地址空间，再释放旧空间
        switch_cr3(space.root);
        free_user_space(&(*s).procs[cur].space);

        let p = &mut (*s).procs[cur];
        p.space = space;
        p.entry = entry;
        p.user_stack = user_stack;
        p.user_rsp = user_stack;
        p.state = ST_RUNNING;

        set_kernel_stack(p.kstack_top);
        user_rsp_set(user_stack);

        crate::debug_puts("sched: exec entry=");
        crate::debug_hex(entry);
        crate::debug_puts("\r\n");
        enter_user(entry, user_stack);
    }
}

fn root_cwd() -> [u8; vfs::PATH_MAX] {
    let mut c = [0u8; vfs::PATH_MAX];
    c[0] = b'/';
    c
}

/// 当前进程的文件描述符表（内核单 CPU，调用方在 syscall 上下文）
pub fn current_fds() -> *mut FdTable {
    let s = sched();
    unsafe { &mut (*s).procs[(*s).current].fds }
}

pub fn current_cwd() -> &'static [u8] {
    let s = sched();
    unsafe {
        let p = &(*s).procs[(*s).current];
        core::slice::from_raw_parts(p.cwd.as_ptr(), p.cwd_len)
    }
}

/// 设置当前进程 cwd，传入的必须是归一化后的绝对路径
pub fn set_cwd(path: &[u8]) -> bool {
    if path.is_empty() || path.len() > vfs::PATH_MAX || path[0] != b'/' {
        return false;
    }
    let s = sched();
    unsafe {
        let p = &mut (*s).procs[(*s).current];
        p.cwd[..path.len()].copy_from_slice(path);
        p.cwd_len = path.len();
    }
    true
}

/// 替换当前进程的 argv：NUL 分隔的原始字节
pub fn set_argv(args: &[u8]) -> bool {
    if args.len() > ARG_MAX {
        return false;
    }
    let st = sched();
    unsafe {
        let cur = (*st).current;
        let p = &mut (*st).procs[cur];
        p.argv[..args.len()].copy_from_slice(args);
        p.argv_len = args.len();
    }
    true
}

pub fn get_argv(buf: &mut [u8]) -> usize {
    let st = sched();
    unsafe {
        let p = &(*st).procs[(*st).current];
        let n = core::cmp::min(p.argv_len, buf.len());
        buf[..n].copy_from_slice(&p.argv[..n]);
        n
    }
}

/// 兼容旧接口：只设置第一个参数
pub fn set_arg(s: &[u8]) -> bool {
    if s.len() + 1 > ARG_MAX {
        return false;
    }
    let st = sched();
    unsafe {
        let cur = (*st).current;
        let p = &mut (*st).procs[cur];
        p.argv[..s.len()].copy_from_slice(s);
        p.argv[s.len()] = 0;
        p.argv_len = s.len() + 1;
    }
    true
}

/// 兼容旧接口：返回第一个参数
pub fn get_arg(buf: &mut [u8]) -> usize {
    let st = sched();
    unsafe {
        let p = &(*st).procs[(*st).current];
        let mut n = 0;
        while n < p.argv_len && n < buf.len() && p.argv[n] != 0 {
            n += 1;
        }
        buf[..n].copy_from_slice(&p.argv[..n]);
        n
    }
}

pub fn current_pid() -> u64 {
    let s = sched();
    unsafe { (*s).procs[(*s).current].pid }
}

fn put_dec(mut n: u64) {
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
    console::write(&buf[i..]);
}

fn state_name(st: u8) -> &'static [u8] {
    match st {
        ST_READY => b"ready ",
        ST_RUNNING => b"run   ",
        ST_BLOCKED => b"block ",
        ST_ZOMBIE => b"zombie",
        _ => b"free  ",
    }
}

pub fn ps() {
    let s = sched();
    console::write(b"pid ppid state  exit\r\n");
    unsafe {
        for i in 0..MAX_PROCS {
            let p = &(*s).procs[i];
            if p.state == ST_FREE {
                continue;
            }
            put_dec(p.pid);
            console::write(b"   ");
            put_dec(p.parent);
            console::write(b"    ");
            console::write(state_name(p.state));
            console::write(b" ");
            put_dec(p.exit_code);
            console::write(b"\r\n");
        }
    }
}

pub fn ticks() -> u64 {
    unsafe { (*sched()).ticks }
}

pub fn lapic_freq() -> u64 {
    unsafe { (*sched()).lapic_freq }
}

pub fn tick_hz() -> u64 {
    unsafe { (*sched()).tick_hz }
}

pub fn reboot() -> ! {
    unsafe { outb(0xCF9, 0x6) };
    loop {
        unsafe { core::arch::asm!("cli; hlt") };
    }
}

/// QEMU 下可用的 ACPI 关机端口；真机上不一定有效，之后可用 FADT 正规实现
pub fn poweroff() -> ! {
    unsafe {
        outw(0x604, 0x2000); // q35 / ICH9
        outw(0xB004, 0x2000); // 老 QEMU / PIIX4
    }
    loop {
        unsafe { core::arch::asm!("cli; hlt") };
    }
}

extern "C" fn idle_main() -> ! {
    loop {
        unsafe { core::arch::asm!("sti; hlt") };
    }
}
