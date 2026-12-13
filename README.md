# AlanOS

[![CI](https://github.com/ImMrLee/AlanOS/actions/workflows/ci.yml/badge.svg)](https://github.com/ImMrLee/AlanOS/actions/workflows/ci.yml)

AlanOS 是一个用 Rust 从零编写的 x86_64 业余操作系统。

它不依赖 GRUB 或其他引导器，而是直接作为一个 UEFI 应用被固件加载。
启动后，AlanOS 建立自己的页表、退出 Boot Services、加载 ELF 用户程序、
进入 ring 3，并在用户态运行 shell；内核只保留系统调用、抢占式调度和
idle 线程。

版本历史见 [CHANGELOG.md](CHANGELOG.md)。

## 已实现

- UEFI 直接引导，4/5 级分页，内核恒等映射 + 独立用户地址空间
- 物理页帧分配器与内核堆
- ELF64 加载器与 ring 3 用户程序，支持 PIE 的 `R_X86_64_RELATIVE` 重定位
- `int 0x80` 与 `syscall`/`sysret` 系统调用
- 用户态 shell（ring 3），内核只负责系统调用、调度和 idle
- 多进程：每进程独立页表与内核栈，抢占式轮转调度
- `spawn` / `exec` / `wait` / `exit` / `ps`
- 内存文件系统 ramfs（固定 inode 表 + 数据池）
- LAPIC 定时器与轮转调度
- PS/2 键盘、framebuffer 文本控制台

## 系统调用

用户态用 `syscall` 进入内核：`rax` = 编号，`rdi`/`rsi`/`rdx` = 参数，
返回值在 `rax`，失败返回 `u64::MAX`。

| 编号 | 名称 | 参数 | 说明 |
|---|---|---|---|
| 0 | `exit` | — | 退出用户程序，CPU 进入 idle |
| 1 | `write` | `fd, ptr, len` | `fd=1` 控制台，`2` 红色，`3` 绿色；`fd>=4` 写文件 |
| 2 | `read` | `fd, ptr, len` | `fd=0` 键盘，阻塞到至少读到 1 字节；`fd>=4` 读文件/目录 |
| 3 | `clear` | — | 清屏并重画标题栏 |
| 4 | `reboot` | — | 复位 |
| 5 | `poweroff` | — | 关机 |
| 6 | `sysinfo` | `buf, len` | 填充 `SysInfo` 结构体（版本、内存、屏幕、定时器、ticks） |
| 7 | `open` | `path, len, flags` | 返回文件 fd（≥4），失败 `u64::MAX` |
| 8 | `close` | `fd` | 关闭文件 fd |
| 9 | `unlink` | `path, len` | 删除文件或空目录 |
| 10 | `mkdir` | `path, len` | 新建目录 |
| 11 | `spawn` | `name, len` | 启动内嵌程序，返回新进程 pid |
| 12 | `exec` | `name, len` | 用内嵌程序替换当前进程映像 |
| 13 | `wait` | `pid` | 等待子进程，返回退出码 |
| 14 | `getpid` | — | 返回当前进程 pid |
| 15 | `ps` | — | 内核打印进程表 |

`open` 的 flags 与常见系统一致：`O_RDONLY=0`、`O_WRONLY=1`、`O_RDWR=2`、
`O_CREAT=0x40`、`O_TRUNC=0x200`、`O_APPEND=0x400`。

用户指针会被校验在 `USER_BASE..USER_BASE+0x104000`（程序段 + 用户栈）内，
越界直接拒绝，不会让内核崩掉。

开机后内核直接进入 ring 3 的 shell，所有命令都在用户态执行。
shell 等键盘时用 `sti; hlt` 睡眠，定时器中断把 CPU 切到 idle 线程，
所以 `ticks` 会正常走、CPU 也不会空转。

## 进程

- 进程表固定 8 个槽位，pid 0 是内核 idle，pid 1 是 shell
- 每个进程有独立的 CR3（PML4/PML5 + 私有用户 PDPT/PD/PT）
- 每个进程有独立的内核栈，syscall 入口和 `TSS.RSP0` 都指向它
- 用户态 `RFLAGS.IF=1`，100Hz 定时器可以抢占任意进程
- 上下文切换会同时切换 CR3、内核栈和保存的 `user_rsp`
- 退出后进程变僵尸，父进程 `wait` 时回收页表、用户页和内核栈

内核内嵌三个用户程序，名字用于 `spawn` / `exec`：

| 名称 | 行为 |
|---|---|
| `shell` | 登录 shell |
| `hello` | 打印 pid，退出码 42 |
| `spin` | 每约 1.5 秒打印 pid 和 tick，5 轮后退出码 7 |

shell 里的进程命令：

```
run <name>   前台运行，等待并显示退出码
bg <name>    后台运行
wait <pid>   等待子进程
exec <name>  用新程序替换 shell
ps           显示进程表
pid          显示当前 shell 的 pid
```

## 文件系统

`ramfs` 是纯内存文件系统，不持久化：重启即清空。

- 最多 32 个 inode，文件名最长 32 字节，单文件最大 8 KiB
- 数据池 256 KiB，放在内核 `.bss`
- 路径相对根目录，`/a/b` 与 `a/b` 等价
- 目录用 `read(fd)` 每次返回一个子项名字，读完返回 0
- 根目录预置 `/readme.txt`

shell 里的文件命令：

```
ls [path]             列出目录
cat <path>            显示文件
echo <text> > <path>  覆盖写入文件（自动加换行）
echo <text>           直接打印
touch <path>          创建空文件
mkdir <path>          创建目录
rm <path>             删除文件或空目录
```

## 自动构建与发布

GitHub Actions 工作流：`.github/workflows/ci.yml`

- 每次 push 到 `main`、PR 或手动触发：编译用户程序和内核，上传
  `alanos.efi`、`alanos-esp.img` 和 `SHA256SUMS` 作为 artifact
- 推送 `v*` tag：额外创建 GitHub Release 并附上同样的文件
- 发布前会校验 tag 与 `Cargo.toml` 版本一致

打 tag 发布：

```bash
git tag v0.0.3-alpha
git push origin v0.0.3-alpha
```

`alanos-esp.img` 是 64 MiB 的 MBR + FAT32 ESP 镜像，可以直接写入 U 盘：

```bash
sudo dd if=alanos-esp.img of=/dev/sdX bs=4M status=progress conv=fsync
```

如果 Release 创建失败，检查仓库的
Settings → Actions → General → Workflow permissions，
选择 "Read and write permissions"。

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
./scripts/build.sh                # 只构建（先 user 后内核）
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
