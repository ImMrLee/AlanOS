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
- 行编辑：闪烁光标、左右移动、上下翻命令历史、中间插入/退格
- 用户态绘图：矩形、文字、单色位图，全屏 Settings 页面 `osconf`
- CMOS RTC 实时时钟，常驻标题栏右上角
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
| 16 | `cursor` | `enable` | 开关 1Hz 闪烁光标 |
| 17 | `cursor_col` | `col` | 把光标移到当前行第 `col` 列 |
| 18 | `gfx` | `cmd, len` | 用户态绘图：填充、文字、单色位图 |
| 19 | `header` | `mode` | 顶部标题栏：0 = shell，1 = Settings，2 = Text Editor，3 = Games |
| 20 | `setarg` | `path, len` | 给随后 `spawn` 的进程设置参数（最长 128 字节） |
| 21 | `getarg` | `buf, len` | 读取当前进程参数，返回长度 |
| 22 | `theme_get` | `buf, len` | 拷贝当前主题，返回主题编号 |
| 23 | `theme_set` | `index` | 切换全局主题（shell 与所有 CUI 程序） |
| 24 | `blink_set` | `ticks` | 设置光标闪烁周期（100Hz tick，10–400） |
| 25 | `blink_get` | — | 读取光标闪烁周期 |
| 26 | `console_scale_set` | `scale` | 设置控制台字号（1–4） |
| 27 | `console_scale_get` | — | 读取控制台字号 |
| 28 | `stat` | `path, len, buf` | 取文件信息（是否目录、大小） |
| 29 | `tz_get` | — | 读取整小时 UTC 时差 |
| 30 | `tz_set` | `hours` | 设置 UTC 时差（-12..=14） |
| 31 | `read_nb` | `fd, buf, len` | 非阻塞读键盘，当前无输入返回 0 |
| 32 | `sleep_ticks` | `ticks` | 睡到当前 tick + n（10ms/tick） |
| 33 | `ticks` | — | 当前定时器 tick |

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
| `osconf` | Settings 控制面板，主页三栏图标入口 |
| `edit` | 文本编辑器，默认编辑 `/edit.txt` |
| `games` | 游戏启动器（占位） |

shell 里的进程命令：

```
run <name>   前台运行，等待并显示退出码
bg <name>    后台运行
wait <pid>   等待子进程
exec <name>  用新程序替换 shell
ps           显示进程表
pid          显示当前 shell 的 pid
```

## 命令行编辑

shell 维护自己的行缓冲区和光标位置，不依赖内核的终端行规程：

- 光标是 framebuffer 上的一条下划线，默认每 50 tick 翻转一次，可在 Settings 调整
- `←` / `→` 在已输入内容中移动光标
- 在光标处输入字符会插入，`Backspace` 删除光标前一个字符
- `↑` / `↓` 浏览最近 8 条非空命令，重复命令只保存一份
- `Tab` 补全命令名；`run` / `bg` / `exec` 后面补全程序名
- `ls` / `cat` / `rm` / `touch` / `mkdir` / `edit` 后面按 ramfs 目录内容补全路径
- 唯一匹配直接补全，多个匹配时列出候选并补到公共前缀
- 每次编辑只重画当前行，并清掉旧内容多出来的尾部
- 输入行上限会按当前控制台列数自动收紧，默认最多 64 字符，避免折行

方向键在键盘驱动里用 `0x80..=0x83` 编码，通过 `read(fd=0)` 和普通 ASCII
一起返回。`Ctrl+C` 会编码成 ASCII `0x03`，shell 用它取消当前输入。

## 图形

用户程序通过 `gfx` 系统调用在 framebuffer 上画图，命令结构在
`user/src/sys.rs`：

- `GFX_FILL`：填充矩形
- `GFX_TEXT`：用内核字体画文字，支持缩放 1–4
- `GFX_BITMAP`：单色位图，每行 `(w + 7) / 8` 字节，最高位是最左像素

颜色统一用 `0xRRGGBB`，内核根据 GOP 的 pixel format 转换成实际像素值。

## Settings

`osconf` 是用绘图接口实现的全屏设置应用。

主页是三个图标方框，图标在方框中央，名字在方框下方：

| 栏目 | 图标 | 内容 |
|---|---|---|
| System | 圆圈 + i | 版本号、像素格式、UTC 时差 |
| Display | 小屏幕 | 主题、光标闪烁速度、控制台字号 |
| Power | 电源符号 | Reboot、Power off |

操作方式：

```text
主页：← / → 或 ↑ / ↓ 选择方框，Enter 进入
页面：↑ / ↓ 选择条目，← / → 修改选项
Enter：应用 / 打开开关机确认框
Esc：返回主页
Ctrl+C：直接退出 Settings

所有可修改的值左右都会显示箭头提示：选中行使用前景色，未选中行使用暗色。
```

**System**

- 版本号、像素格式
- UTC offset：-12..=14 的整小时时差，例如 `UTC+8`

**Display**

- 主题色：Teal / Amber / Blue / Mono，立即应用到 shell、控制台和所有 CUI 程序
- 光标闪烁速度：0.5 s / 1.0 s / 2.0 s / 4.0 s
- 控制台字号：2x / 3x / 4x（影响 shell 的字符大小，布局会自动重新计算）

**Power**

- Reboot
- Power off
- 都会弹出 Yes / No 确认框

主题和字号只保存在内存里，重启后恢复默认。主题通过 `theme_get` / `theme_set`
系统调用共享给用户程序。

## 时钟

CMOS RTC 时间常驻在顶部标题栏右上角，格式固定为：

```text
yyyy-mm-dd hh-mm-ss
```

- 启动时读一次 RTC
- 定时器每 0.5 秒检查一次，秒变化时只重画右上角区域
- shell、Settings、edit 等所有页面都会显示
- 12/24 小时制和 BCD/二进制模式都会自动识别
- century 寄存器无效时回退到 20xx
- 可在 Settings → System 里设置整小时 UTC 时差（-12..=14），时钟会立即按新时区显示，包含跨日/跨月/跨年
- 时差只支持整小时，暂不支持 +5:30 这类半小时时区；配置只保存在内存里

QEMU 默认让 RTC 走 UTC；如果想和宿主本地时间一致，可以给 QEMU 加：

```bash
-rtc base=localtime
```

## Games

`games` 是和 Settings 同风格的游戏启动器，顶部标题为 `Games (Beta)`。

主页三个图标方框：

| 入口 | 图标 | 状态 |
|---|---|---|
| Snake | 方块蛇 + 红色食物 | 可玩 |
| 2048 | 数字方块 | 可玩 |
| Mines | 像素地雷 | 可玩 |

通用操作：

```text
← / → 或 ↑ / ↓   选择
Enter            打开游戏 / 配置页里开始
C                进入当前游戏的配置页
Esc              返回
Ctrl+C           退出
```

### 2048

- 棋盘大小：4x4、5x5 … 10x10
- 方向键或 WASD 移动
- `R` 重新开始
- `Esc` 返回配置页
- 合并得分，棋盘填满且无法移动时显示 Game Over
- 按配置的尺寸实时绘制，最大 10x10

### Snake

配置：

- 速度：Slow / Normal / Fast
- 场景尺寸：16x16 / 20x20 / 24x24 / 30x30（保持正方形比例）

操作：

```text
方向键 / WASD   转向
P               暂停 / 继续
R               重新开始
Esc             返回配置页
```

- 吃食物加 10 分，蛇身变长
- 撞墙或撞到自己结束
- 使用非阻塞输入和 `sleep_ticks` 维持帧循环

### Mines

配置：

- Beginner：9x9，10 颗雷
- Intermediate：16x16，40 颗雷
- Expert：30x16，99 颗雷

操作：

```text
方向键 / WASD   移动光标
Space / Enter   翻开
F               插旗 / 取消
R               重新开始
Esc             返回配置页
```

- 第一次翻开会避开光标周围的 3x3 区域
- 空白区域自动展开
- 翻开所有非雷格获胜，踩雷结束
- 顶部显示剩余雷数

## 文本编辑器

在 shell 里输入 `edit [path]` 进入：

```text
edit             编辑默认文件 /edit.txt
edit notes.txt   编辑 notes.txt
edit /a.txt      编辑绝对路径 /a.txt
```

文件不存在时从空缓冲区开始，保存时自动创建。路径通过 `setarg` / `getarg`
传给编辑器进程，最长 128 字节。

- 顶部标题栏显示 Text Editor 标题
- 顶部显示文件路径
- 底部显示快捷键：
  - `Ctrl+S` Save And Exit
  - `Ctrl+C` Exit Without Saving
- 支持普通字符、回车、`Backspace`、`←` / `→` / `↑` / `↓`
- 输入到行尾会自动硬换行
- `Ctrl+S` 保存失败时停留在编辑器并显示 `SAVE FAILED`
- 编辑器退出后回到 shell，`cat /edit.txt` 可以看到保存的内容

限制：编辑缓冲区 2 KiB，超过部分会截断；路径最长 128 字节；ramfs 本身不持久化，重启后文件消失。

## 文件系统

`ramfs` 是纯内存文件系统，不持久化：重启即清空。

- 最多 32 个 inode，文件名最长 32 字节，单文件最大 8 KiB
- 数据池 256 KiB，放在内核 `.bss`
- 路径相对根目录，`/a/b` 与 `a/b` 等价
- 目录用 `read(fd)` 每次返回一个子项名字，读完返回 0
- 根目录预置 `/readme.txt`

shell 里的文件命令：

```
ls [path]             列出目录，目录带 / 并高亮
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
