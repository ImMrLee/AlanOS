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
- 用户态 `read`/`write`/`exit`，启动时先跑一个键盘回显程序
- LAPIC 定时器与轮转调度
- PS/2 键盘、framebuffer 文本控制台、shell 命令

## 系统调用

用户态用 `syscall` 进入内核：`rax` = 编号，`rdi`/`rsi`/`rdx` = 参数，
返回值在 `rax`，失败返回 `u64::MAX`。

| 编号 | 名称 | 参数 | 说明 |
|---|---|---|---|
| 0 | `exit` | — | 退出当前用户程序，回到内核 shell |
| 1 | `write` | `fd, ptr, len` | `fd=1` 控制台，`fd=2` 红色控制台 |
| 2 | `read` | `fd, ptr, len` | `fd=0` 键盘，阻塞到至少读到 1 字节 |

用户指针会被校验在 `USER_BASE..USER_BASE+0x104000`（程序段 + 用户栈）内，
越界直接拒绝，不会让内核崩掉。

开机后先运行内嵌的用户态回显程序（`echo: X`，按 `q` 退出），
退出后才进入内核 shell。

## 构建/使用
日常测试可以在qemu进行
### 安装依赖
Arch 一键安装
```bash
sudo pacman -S --needed \
  qemu-system-x86 qemu-ui-gtk edk2-ovmf \
  mtools dosfstools parted efibootmgr \
  gdb binutils llvm tesseract imagemagick \
  git
```
Debian / Ubuntu
```bash
sudo apt update
sudo apt install -y \
  qemu-system-x86 qemu-system-gui \
  ovmf \
  mtools dosfstools parted efibootmgr \
  gdb binutils llvm \
  tesseract-ocr imagemagick \
  git curl
  ```
  
KVM 权限（Debian 默认只有 kvm 组能访问 /dev/kvm）：
```bash
sudo usermod -aG kvm "$USER"
# 重新登录后生效
```

openSUSE
```bash
sudo zypper install -y \
  qemu-x86 qemu-ui-gtk qemu-accel-kvm \
  ovmf \
  mtools dosfstools parted efibootmgr \
  gdb binutils llvm \
  tesseract-ocr ImageMagick \
  git curl
```
同样需要把用户加入 kvm 组：
```bash
sudo usermod -aG kvm "$USER"
```
如果某个子包名对不上（openSUSE 的 QEMU 拆分随版本会变），用
zypper search qemu 找到对应的 qemu-ui-* / qemu-accel-* 包即可

Windows
Windows 没有 KVM，QEMU 用 WHPX（Windows Hypervisor Platform）或 TCG。推荐用 WSL2 或 Git Bash 来跑项目里的 bash 脚本
```powershell
winget install --id Rustlang.Rustup -e
winget install --id SoftwareFreedomConservancy.QEMU -e
winget install --id Git.Git -e
```
装完 Rust 后：
```powershell
rustup default stable
rustup target add x86_64-unknown-uefi x86_64-unknown-none
```
启用 WHPX：
1. 打开「启用或关闭 Windows 功能」
2. 勾选 Windows 虚拟机监控程序平台（Windows Hypervisor Platform）
3. 重启
4. QEMU 参数把 -accel kvm 换成 -accel whpx
Windows 版 QEMU 的 OVMF 在：
C:\Program Files\qemu\share\edk2-x86_64-code.fd
C:\Program Files\qemu\share\edk2-i386-vars.fd
run-qemu.sh 里需要把 -bios 和 -accel 改成 Windows 对应值，建议用 Git Bash 运行，或直接在 WSL2 里按 Debian 的步骤做

Rust 工具链（所有平台）
```bash
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- \
  -y --profile minimal --default-toolchain stable
```

### 手动开始编译
```bash
cd <project_dir>
export PATH="$HOME/.cargo/bin:$PATH"
```
#### 先编用户态 ELF
```bash
cd user && cargo build --release
```
#### 再编内核
```bash
cargo build --release
```
#### 产物：
```bash
target/x86_64-unknown-uefi/release/alanos.efi
```

### 或者用脚本编译/启动
```bash
cd <project_dir>
./scripts/run-qemu.sh            # Arch
./scripts/run-qemu_debian.sh     # Debian/Ubuntu
./scripts/run-qemu_opensuse.sh   # openSUSE
```

### 其他编译变体
#### 跳过开机动画
```bash
cargo build --release --features fast-boot
```
#### debug 构建（产物在 target/x86_64-unknown-uefi/debug/alanos.efi）
```bash
(cd user && cargo build) && cargo build
```
#### 彻底重编
```bash
cargo clean
(cd user && cargo clean)
```

### 只编内核（用户态没改时）
cargo build --release
