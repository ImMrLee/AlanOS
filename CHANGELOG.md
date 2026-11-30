# 更新日志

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
