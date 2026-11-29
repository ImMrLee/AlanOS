# AlanOS

AlanOS 是一个用 Rust 从零编写的 x86_64 业余操作系统。

它不依赖 GRUB 或其他引导器，而是直接作为一个 UEFI 应用被固件加载。
启动后，AlanOS 建立自己的页表、退出 Boot Services、加载 ELF 用户程序、
进入 ring 3，并提供少量系统调用、一个抢占式调度器，以及一个基于
framebuffer 的简易 shell。

## 已实现

- UEFI 直接引导，4/5 级分页，内核恒等映射 + 独立用户地址空间
- 物理页帧分配器与内核堆
- ELF64 加载器与 ring 3 用户程序
- `int 0x80` 与 `syscall`/`sysret` 系统调用
- LAPIC 定时器与轮转调度
- PS/2 键盘、framebuffer 文本控制台、shell 命令
