# 更新日志

## 未发布

### 新增：命令行编辑

- framebuffer 闪烁光标，1 Hz 周期（0.5 秒亮 / 0.5 秒灭）
- `←` / `→` 移动光标，支持在行中间插入和退格
- `↑` / `↓` 浏览最近 8 条命令，重复命令自动去重
- `Tab` 补全命令名；`run` / `bg` / `exec` 后补全程序名
- `ls` / `cat` / `rm` / `touch` / `mkdir` / `edit` 后按 ramfs 目录内容补全路径
- 多候选时列出建议，唯一候选直接补全
- 每行最多 64 字符，避免在 80 列控制台上折行
- 新系统调用：`cursor(16)`、`cursor_col(17)`
- PS/2 驱动支持 `0xE0` 扩展键（方向键），方向键编码为 `0x80..=0x83`

### 新增：图形与 osconf

- 新系统调用：`gfx(18)`（填充 / 文字 / 单色位图）、`header(19)`（shell / Settings / Text Editor）
- 颜色统一用 `0xRRGGBB`，内核按 GOP pixel format 转换
- 新用户程序 `osconf`：全屏 Settings 页面
  - 居中方框、8x12 像素问号、方框下方 `testing`
  - 顶部标题栏从 `shell` 切换为 `Settings (Developing)`
  - `Ctrl+C` 退出并恢复 shell 界面
- 键盘驱动识别 `Ctrl+C`（ASCII `0x03`），shell 用它取消当前输入

### 0.0.5 技术基础

- 新增 `shared` crate：syscall 编号、`SysInfo`、`Theme`、`Stat`、`GfxCmd` 等 ABI 只维护一份
- `main.rs` 拆出 `syscall/`（系统调用分发）、`gfx.rs`（绘图/字体）、`arch/`（GDT/IDT/TSS/异常/用户态切换）、`mm.rs`（页表/用户地址空间/ELF）
- `arch/` 再拆成 `tables`、`entry`、`syscall`、`cpu` 四个子模块
- `syscall/` 再按 `fs`、`proc`、`console`、`gfx`、`misc` 分类
- `main.rs` 从 2293 行降到约 200 行，只保留模块装配、程序表、sysinfo 和日志
- 启动流程拆到 `src/boot.rs`
- 驱动拆到 `src/drivers/`，目前包含 keyboard、rtc、pci、virtio_blk
- FAT32 文件系统挂载到 `/disk`，`ls`/`cat` 可直接访问磁盘文件
- FAT32 支持写入：创建文件/目录、写入、截断、删除，更新 FAT 表和 FSInfo
- virtio-blk 增加写扇区请求（VIRTIO_BLK_T_OUT）
- PCI MMIO BAR 映射到内核高半区别名，支持固件把 64 位 BAR 放在 512GiB 以上
- 编辑器的 Ctrl+S、`echo >`、`touch`、`mkdir`、`rm` 可以直接操作 `/disk`
- Files Manager 接上 VFS：目录浏览、文件大小、文本查看和滚动
- `mm.rs` 再拆成 `mm/paging.rs`、`mm/user_space.rs`、`mm/elf.rs`
- 新增 `src/arch/io.rs`：端口 I/O，keyboard/rtc/pci 共用
- 新增 virtio-blk（modern virtio-pci）驱动：PCI 扫描、virtqueue、读扇区
- 新增 FAT32 驱动：MBR/BPB、簇链、8.3 + VFAT 长文件名，挂载到 `/disk`
- 新增 `scripts/smoke.sh`：构建 + QEMU 启动到 ring 3 并检查日志
- 新增 `scripts/make-fat-image.sh`：生成带示例文件的 FAT32 测试磁盘
- CI 增加 `lint`（fmt + clippy）和 `smoke`（普通启动 + FAT32 挂载）两个 job
- 新增 `user/src/ui.rs`：统一面板、箭头、居中文字、底部提示和数字格式化
- `osconf` / `games` / `files` / `edit` 去掉重复的 UI 绘制代码
- 内核和用户态都改为引用 `shared`，删除重复结构体定义

- VFS 抽象：`FileSystem` 后端接口 + 挂载表，ramfs 作为根文件系统
- 每进程 fd 表（16 项）和 cwd
- 新增系统调用：`chdir(34)`、`getcwd(35)`、`setargv(36)`、`getargv(37)`
- shell 新增 `cd`、`pwd`；`ls` 和 Tab 路径补全按 cwd 解析
- argv 改为 NUL 分隔多参数，`run/bg/exec/edit` 都会传递 argv
- 新增 `args` 测试程序
- 用户态异常隔离：只结束出错进程，父进程 wait 获得 `128 + vector`，shell 继续运行
- 新增 `crash` 诊断程序：page / div / ud / gp 四种故障和交互菜单，退出码分别为 142 / 128 / 134 / 141
- 文件描述符不再全局共享

### 新增：Files Manager 空壳

- 新用户程序 `files`，顶部标题 `Files Manager (Beta)`
- 目前只有文件夹图标、Coming Soon 和退出提示
- shell 命令 `files`，支持 Tab 补全
- 文件浏览/操作逻辑待设计

### 新增：Snake 和 Mines

- Snake：16/20/24/30 正方形场景、Slow/Normal/Fast 速度、吃食物加分、撞墙/撞自己结束、P 暂停、R 重开
- Mines：Beginner 9x9/10、Intermediate 16x16/40、Expert 30x16/99；首次翻开避开 3x3；空白自动展开；Space 翻开、F 插旗
- 新系统调用：`read_nb(31)`、`sleep_ticks(32)`、`ticks(33)`
- 2048/Snake 使用动态棋盘，Snake 用非阻塞输入和 tick 睡眠维持实时循环

### 新增：Games 启动器

- 新用户程序 `games`，顶部标题 `Games (Beta)`
- 主页与 Settings 同风格：三个图标方框 + 下方名称
- 入口：Snake（方块蛇）、2048（数字方块）、Mines（像素地雷）
- `C` 进入当前游戏的配置页
- Snake 配置：速度、场景尺寸 16/20/24/30 正方形
- 2048 配置：4x4 到 10x10，已实现可玩
- Mines 配置：Beginner 9x9/10、Intermediate 16x16/40、Expert 30x16/99
- 2048 支持方向键/WASD、R 重开、分数、Game Over
- Snake 和 Mines 也已实现

### 新增：Settings 时区设置

- System 页新增 UTC offset，范围 -12..=14
- 所有可修改项的值左右增加箭头提示（Theme / Cursor blink / Console font / UTC offset）
- 左右方向键按整小时调整，修改后时钟立即重算
- 支持跨日/跨月/跨年，使用公历日期换算
- 新系统调用：`tz_get(29)`、`tz_set(30)`

### 新增：常驻 RTC 时钟

- 新增 `src/rtc.rs`，通过 CMOS 端口 0x70/0x71 读取实时时钟
- 标题栏右上角常驻显示 `yyyy-mm-dd hh-mm-ss`
- 定时器每 0.5 秒检查一次，秒变化时只重画右上角
- 支持 BCD/二进制、12/24 小时制，century 无效时回退 20xx
- shell、Settings、editor 页面均可见

### 改进：ls 区分文件和目录

- 新系统调用 `stat(28)`，返回是否目录和文件大小
- `ls` 对每个条目调用 `stat`，目录名后加 `/` 并用主题强调色显示
- 文件保持普通前景色

### 新增：Settings 控制面板

- `osconf` 主页改成三个图标方框（System/Display/Power），Enter 进入对应页面，Esc 返回主页
- 图标全部用像素位图/矩形绘制：System 圆圈+i，Display 小屏幕，Power 电源符号
- `osconf` 分为三组设置：System / Display / Power
- System：版本号、像素格式
- Display：
  - 四套全局主题 Teal / Amber / Blue / Mono
  - 光标闪烁周期 0.5 / 1 / 2 / 4 秒
  - 控制台字号 2x / 3x / 4x
- Power：Reboot / Power off，均带 Yes/No 确认框
- 新系统调用：`theme_get(22)`、`theme_set(23)`、`blink_set(24)`、`blink_get(25)`、`console_scale_set(26)`、`console_scale_get(27)`
- `edit` 从全局主题取色，主题切换后重新打开即生效
- shell 行宽随控制台字号自动调整

### 新增：文本编辑器 edit

- 新用户程序 `edit`，默认编辑 `/edit.txt`，支持 `edit <path>` 指定文件
- 新系统调用：`setarg(20)`、`getarg(21)`，每个进程带 128 字节参数缓冲区
- 顶部标题栏 `Text Editor (Developing)`，显示文件路径
- 底部提示 `Ctrl+S Save And Exit`、`Ctrl+C Exit Without Saving`
- 支持字符输入、回车、退格、左右移动、上下行移动、行尾硬换行
- `Ctrl+S` 保存到 ramfs 并退出，失败时显示 `SAVE FAILED`
- `Ctrl+C` 不保存退出
- 缓冲区 2 KiB，超出部分截断

### 验证

- 光标以 1 秒周期亮灭
- `ver` + 两次 `←` + `x` → `vxer`，`→` + `y` → `vxeyr`
- `abc` + `←` + `Backspace` → `ac`
- `↑`/`↓` 在历史命令之间切换，回车可重新执行
- `osconf` 切换主题后 shell 和 edit 的配色同步变化
- `osconf` 调到 3x 字号后，shell 字符明显变大
- `osconf` 的光标周期设为 4 秒后，实测约 2 秒亮、2 秒灭
- Reboot / Power off 确认框选择 Yes 后 QEMU 正常退出
- `ls` 中目录显示为 `d/` 并高亮，文件为普通颜色
- 标题栏时钟每秒更新；Settings 和 edit 中仍然常驻
- Settings 设为 `UTC+8` 后，时钟从 `2026-12-13 16:49` 变为 `2026-12-14 00:49`
- `games` 三个入口均可玩；2048 可切换 6x6/10x10 并合并、加分、重开
- Snake 可转向、暂停、重开；30x30 场景正常显示
- Mines 首次翻开安全，空白展开、插旗、剩余雷数正常；Expert 30x16 正常渲染
- `edit` 输入两行文本，`Ctrl+S` 后 `cat /edit.txt` 能看到内容
- `edit notes.txt` / `edit /a.txt` 分别保存到对应文件
- `he` + Tab 列出 `help heap`，`hel` + Tab 补成 `help`
- `run ` + Tab 列出所有程序，`run he` + Tab 补成 `run hello`
- `cat /` + Tab 列出根目录，`cat /a` + Tab 补成 `/a.txt`
- `cat /d/` + Tab 补成 `/d/f`，`cat rea` + Tab 补成 `readme.txt`
- 再次 `edit` 能载入刚才保存的内容，`Ctrl+C` 不保存退出

---

## 0.0.3-alpha — 2026-11-30

这一版把单进程 shell 扩展成了**多进程系统**：每进程独立地址空间和内核栈，
可以 `spawn` / `exec` / `wait`，定时器能抢占用户态。

### 新增：进程模型

- 固定 8 个进程槽位，pid 0 是内核 idle，pid 1 是 shell
- 每个进程有自己的 CR3：复制内核 PML4，再建立私有用户 PDPT/PD/PT
- 每个进程有自己的 16 KiB 内核栈，syscall 入口和 `TSS.RSP0` 都指向它
- 上下文切换同时切换 CR3、内核栈、保存的 `user_rsp`
- 用户态进入时 `RFLAGS.IF=1`，100Hz 定时器可以抢占正在计算的进程
- 进程退出后变僵尸；父进程 `wait` 时释放用户页、页表和内核栈
- 没有存活父进程的僵尸会被内核自动回收

### 新增：进程系统调用

| 编号 | 名称 | 说明 |
|---|---|---|
| 11 | `spawn` | 从内嵌程序启动新进程 |
| 12 | `exec` | 用内嵌程序替换当前进程映像 |
| 13 | `wait` | 等待子进程并取退出码，未退出时阻塞 |
| 14 | `getpid` | 返回当前 pid |
| 15 | `ps` | 内核打印进程表 |

`exit` 现在接收退出码。`wait` 阻塞时进程状态为 `blocked`，子进程退出会把父进程
唤醒，不会忙等。

### 新增：用户程序与 shell 命令

用户态重构为共享库 `user/src/lib.rs` + 多个 bin：

- `shell`：登录 shell
- `hello`：打印 pid，退出码 42
- `spin`：每约 1.5 秒打印 pid 和 tick，5 轮后退出码 7

新增 shell 命令：

```text
run <name>   前台运行并等待
bg <name>    后台运行
wait <pid>   等待子进程
exec <name>  替换当前 shell
ps           进程表
pid          当前 pid
```

### 修复与说明

- 内核 idle 线程的初始 iret 帧保留 5 个槽位（RIP/CS/RFLAGS/RSP/SS），
  只放 3 个槽位时在 QEMU/KVM 下恢复 idle 会触发 `#GP`（error 0x7004）
- `tick` / 进程切换的临时调试输出已移除
- 新增 `scripts/build.sh`，保证先构建用户态再构建内核

### 验证

QEMU 实测：

- `pid` → 1，`ps` → pid 0 idle + pid 1 shell
- `run hello` → `hello from pid 2`，`exited with 42`
- `bg spin` 两次 → pid 3、4 的心跳交错输出，`ps` 可见
- `wait 2` 阻塞到 spin 结束，打印 `exited with 7`
- `exec hello` → shell 被替换，`hello from pid 1`

### 已知限制

- 还没有 `fork`；新进程只能从内嵌程序启动
- 文件描述符表仍然是全局的，不是每进程一份
- 程序从内核内嵌 ELF 启动，还不能从 ramfs 读取可执行文件
- 控制台输出没有行级锁，多个进程同时打印会交错

---

## 0.0.2-alpha — 2026-11-30

这一版的核心是**内存文件系统**和**文件命令**，同时修复了用户态 ELF 重定位导致的崩溃。

### 新增：内存文件系统 ramfs

- 纯内存实现，不持久化，重启即清空
- 固定 32 个 inode，文件名最长 32 字节，单文件最大 8 KiB
- 256 KiB 数据池，位于内核 `.bss`
- 路径相对根目录，`/a/b` 与 `a/b` 等价，支持 `.` 和 `..`
- 根目录预置 `/readme.txt`
- 目录读取：`read(fd)` 每次返回一个子项名字，读完返回 `0`

### 新增：文件系统调用

| 编号 | 名称 | 参数 | 说明 |
|---|---|---|---|
| 7 | `open` | `path, len, flags` | 返回文件 fd（≥ 4），失败 `u64::MAX` |
| 8 | `close` | `fd` | 关闭文件 fd |
| 9 | `unlink` | `path, len` | 删除文件或空目录 |
| 10 | `mkdir` | `path, len` | 新建目录 |

`open` 的 flags：

```text
O_RDONLY = 0
O_WRONLY = 1
O_RDWR   = 2
O_CREAT  = 0x40
O_TRUNC  = 0x200
O_APPEND = 0x400
```

读写按 fd 路由：

- `fd 0`：键盘
- `fd 1`：白色控制台
- `fd 2`：红色控制台
- `fd 3`：绿色控制台
- `fd ≥ 4`：ramfs 文件

读写权限会按 access mode 真正检查。

### 新增：shell 文件命令

```text
ls [path]            列出目录
cat <path>           显示文件
echo <text>          直接打印
echo <text> > <path> 覆盖写入文件
touch <path>         创建空文件
mkdir <path>         创建目录
rm <path>            删除文件或空目录
```

`help` 改为每个命令一行并附带说明。

### 修复：用户态 PIE 重定位

- 内核 ELF 加载器现在解析 `PT_DYNAMIC`，应用 `R_X86_64_RELATIVE` 重定位
- 之前 PIE 用户程序通过 GOT 间接调用 `memset`，GOT 槽为 0，执行 `cat` 时会跳到地址 0 触发页错误

### 改进：异常诊断

异常处理现在输出完整的定位信息：

```text
EXC vector=14 err=0x15 rip=0x0 cr2=0x0 rsp=0x8000103dc0
```

分别对应异常向量、错误码、出错 RIP、CR2 和用户 RSP。

### 验证

QEMU 实测通过：

- `ls /` 显示 `readme.txt`
- `echo hello > /a.txt` 后 `cat /a.txt` 输出 `hello`
- `mkdir /d` → `touch /d/f` → `ls /d` 显示 `f`
- 删除非空目录失败，清空后可删除
- `ticks` 正常增长，定时器与调度不受影响

### 已知限制

- ramfs 不持久化，也没有权限/多用户概念
- 文件名和文件大小有固定上限
- shell 的 `echo` 只支持 `>` 覆盖写，暂不支持 `>>` 追加
- 用户程序仍是单个固定地址空间，尚无 `exec`

### 升级说明

版本号只在 `Cargo.toml` 中维护，启动标题和 `ver` 命令会自动显示 `AlanOS v0.0.2-alpha`。

---

## 0.0.1-alpha

初始可运行版本：

- UEFI 直接引导，自建页表，退出 Boot Services
- 物理页帧分配器、内核堆、ELF64 加载器
- ring 3 用户态与 `syscall`/`sysret`
- 系统调用：`exit`、`write`、`read`、`clear`、`reboot`、`poweroff`、`sysinfo`
- LAPIC 定时器、抢占式轮转调度、idle 线程
- 用户态 shell（`help`、`ver`、`sysinfo`、`ticks`、`timer`、`heap` 等）
- PS/2 键盘轮询、framebuffer 文本控制台
