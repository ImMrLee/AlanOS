//! LAPIC 定时器 + 两个内核线程的轮转调度演示。
//!
//! 定时器中断到来时，`timer_stub` 保存 15 个通用寄存器，调用 `schedule`
//! 切换到另一个线程的栈，然后恢复寄存器并 `iretq` 返回。

#![allow(unsafe_op_in_unsafe_fn)]

use core::cell::UnsafeCell;

use crate::frame;

const LAPIC_BASE: u64 = 0xFEE0_0000;
const TIMER_VECTOR: usize = 0x20;
const STACK_PAGES: usize = 4; // 16 KiB

struct SyncCell<T>(UnsafeCell<T>);
unsafe impl<T> Sync for SyncCell<T> {}

#[derive(Clone, Copy)]
struct Thread {
    rsp: u64,
}

struct Sched {
    threads: [Thread; 2],
    current: usize,
    ticks: u64,
    lapic_freq: u64,
    tick_hz: u64,
}

static SCHED: SyncCell<Sched> = SyncCell(UnsafeCell::new(Sched {
    threads: [Thread { rsp: 0 }, Thread { rsp: 0 }],
    current: 0,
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

    .global start_thread
start_thread:
    mov rsp, [rip + next_sp]
    mov rax, [rip + next_ip]
    push rax
    ret

    .section .bss
    .align 8
    .global next_sp
next_sp:
    .quad 0
    .global next_ip
next_ip:
    .quad 0
    "#
);

unsafe extern "C" {
    fn timer_stub();
    fn start_thread() -> !;
    static mut next_sp: u64;
    static mut next_ip: u64;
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
    if freq < 1_000_000 || freq > 10_000_000_000 {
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

fn build_thread(stack: u64, entry: u64) -> Thread {
    unsafe {
        core::ptr::write_bytes(stack as *mut u8, 0, STACK_PAGES * 4096);
        let top = stack + (STACK_PAGES * 4096) as u64;
        let mut sp = top;

        // iretq 帧：RIP / CS / RFLAGS / RSP / SS
        sp -= 8;
        *(sp as *mut u64) = 0x10; // SS
        sp -= 8;
        *(sp as *mut u64) = top; // RSP
        sp -= 8;
        *(sp as *mut u64) = 0x2; // RFLAGS: IF=0
        sp -= 8;
        *(sp as *mut u64) = 0x08; // CS
        sp -= 8;
        *(sp as *mut u64) = entry; // RIP

        // 15 个通用寄存器的占位
        for _ in 0..15 {
            sp -= 8;
            *(sp as *mut u64) = 0;
        }

        Thread { rsp: sp }
    }
}

pub fn start() -> ! {
    let s = sched();
    let (sa, sb) = match (
        frame::alloc_frames(STACK_PAGES),
        frame::alloc_frames(STACK_PAGES),
    ) {
        (Some(a), Some(b)) if a != 0 && b != 0 => (a, b),
        _ => {
            crate::debug_puts("sched: no stack frames\r\n");
            loop {
                unsafe { core::arch::asm!("cli; hlt") };
            }
        }
    };

    unsafe {
        (*s).threads[0] = build_thread(sa as u64, crate::shell::run as *const () as u64);
        (*s).threads[1] = build_thread(sb as u64, idle_main as *const () as u64);
        (*s).current = 0;
        (*s).ticks = 0;

        crate::debug_puts("sched: A=");
        crate::debug_hex(sa as u64);
        crate::debug_puts(" B=");
        crate::debug_hex(sb as u64);
        crate::debug_puts(" tick=lapic\r\n");
        core::ptr::write(
            core::ptr::addr_of_mut!(next_sp),
            (*s).threads[0].rsp + 20 * 8,
        );
        core::ptr::write(
            core::ptr::addr_of_mut!(next_ip),
            crate::shell::run as *const () as u64,
        );
        start_thread();
    }
}

#[unsafe(no_mangle)]
pub extern "efiapi" fn schedule(saved_rsp: u64) -> u64 {
    let s = sched();
    unsafe {
        lapic_write(0xB0, 0); // EOI

        let cur = (*s).current;
        (*s).threads[cur].rsp = saved_rsp;

        let next = (cur + 1) % 2;
        (*s).current = next;
        (*s).ticks = (*s).ticks.wrapping_add(1);

        (*s).threads[next].rsp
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
    unsafe { core::arch::asm!("sti") };
    loop {
        unsafe { core::arch::asm!("hlt") };
    }
}
