# 更新日志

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
