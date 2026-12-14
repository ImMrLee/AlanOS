//! AlanOS 用户态 shell：运行在 ring 3，只通过系统调用和内核交互。

#![no_std]
#![no_main]

use user::sys;
use user::sys::{STDIN, STDOUT_GREEN, SysInfo, print, print_dec, print_hex, read, sysinfo};

const LINE_MAX: usize = 64;
const HIST_MAX: usize = 8;
const PROMPT: &[u8] = b"AlanOS> ";

const HELP: &[u8] = br"commands:
  help               show this list
  ver                show version
  sysinfo            system and kernel info
  ticks              timer interrupt count
  timer              lapic and tick frequency
  heap               free page frames
  clear              clear the screen
  reboot             reboot the machine
  poweroff           power off the machine
files:
  ls [path]          list a directory (dirs end with /)
  cd [path]          change directory
  pwd                print working directory
  cat <path>         print a file
  echo <text>        print text
  echo <text> > <p>  write text to a file
  touch <path>       create an empty file
  mkdir <path>       create a directory
  rm <path>          remove a file or empty dir
processes:
  run <name> [args]  start a program and wait
  bg <name> [args]   start a program in the background
  wait <pid>         wait for a child and show its exit code
  exec <name> [args] replace this shell with a program
  ps                 list processes
  pid                show this shell's pid
programs:
  hello              print pid and exit
  spin               heartbeat every ~1.5s, 5 times
  osconf             settings: system / display / power
  edit [path]        text editor (default /edit.txt)
  args               print argv (run args a b)
  crash [fault]      trigger a user fault (page/div/ud/gp)
  files              file manager (placeholder)
  games              games launcher
keys:
  left / right       move the cursor
  up / down          command history
  backspace          delete before the cursor
  tab                complete command / program / path names
  ctrl-c             cancel input / leave osconf
";

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    sys::clear();
    welcome();
    sys::cursor_col(PROMPT.len() as u64);
    sys::cursor(true);

    let mut ed = Editor::new();
    let mut info = SysInfo::ZERO;
    sysinfo(&mut info);
    ed.max_len = max_input(&info);

    let mut hist = History::new();
    let mut keys = [0u8; 16];

    loop {
        let n = read(STDIN, &mut keys);
        if n == u64::MAX {
            continue;
        }
        let n = (n as usize).min(keys.len());

        for &c in &keys[..n] {
            match c {
                b'\n' => {
                    sys::cursor(false);
                    print(b"\r\n");
                    hist.push(&ed.line[..ed.len]);
                    hist.nav = hist.count;

                    let mut info = SysInfo::ZERO;
                    sysinfo(&mut info);
                    execute(&ed.line[..ed.len], &info);

                    // 命令可能改了控制台字号（例如 Settings），重新取一次
                    let mut after = SysInfo::ZERO;
                    sysinfo(&mut after);
                    ed.max_len = max_input(&after);

                    ed.reset();
                    prompt();
                    sys::cursor_col(PROMPT.len() as u64);
                    sys::cursor(true);
                }
                b'\t' => complete(&mut ed),
                0x03 => {
                    // Ctrl+C：放弃当前输入，回到提示符
                    sys::cursor(false);
                    print(b"^C\r\n");
                    ed.reset();
                    hist.nav = hist.count;
                    prompt();
                    sys::cursor_col(PROMPT.len() as u64);
                    sys::cursor(true);
                }
                8 => {
                    if ed.backspace() {
                        ed.redraw();
                    }
                }
                sys::KEY_LEFT => {
                    if ed.pos > 0 {
                        ed.pos -= 1;
                        sys::cursor_col((PROMPT.len() + ed.pos) as u64);
                    }
                }
                sys::KEY_RIGHT => {
                    if ed.pos < ed.len {
                        ed.pos += 1;
                        sys::cursor_col((PROMPT.len() + ed.pos) as u64);
                    }
                }
                sys::KEY_UP => {
                    if let Some(entry) = hist.up() {
                        ed.set(entry);
                        ed.redraw();
                    }
                }
                sys::KEY_DOWN => {
                    if let Some(entry) = hist.down() {
                        ed.set(entry);
                        ed.redraw();
                    }
                }
                0x20..=0x7e if ed.insert(c) => {
                    ed.redraw();
                }
                _ => {}
            }
        }
    }
}

/// 一行输入：缓冲区、光标位置、以及屏幕上上一次画出的长度
struct Editor {
    line: [u8; LINE_MAX],
    len: usize,
    pos: usize,
    shown: usize,
    max_len: usize,
}

impl Editor {
    const fn new() -> Editor {
        Editor {
            line: [0; LINE_MAX],
            len: 0,
            pos: 0,
            shown: 0,
            max_len: LINE_MAX,
        }
    }

    fn reset(&mut self) {
        self.len = 0;
        self.pos = 0;
        self.shown = 0;
    }

    fn insert(&mut self, c: u8) -> bool {
        if self.len >= self.max_len {
            return false;
        }
        let p = self.pos;
        self.line.copy_within(p..self.len, p + 1);
        self.line[p] = c;
        self.len += 1;
        self.pos += 1;
        true
    }

    fn backspace(&mut self) -> bool {
        if self.pos == 0 {
            return false;
        }
        let p = self.pos - 1;
        self.line.copy_within(self.pos..self.len, p);
        self.len -= 1;
        self.pos = p;
        true
    }

    fn set(&mut self, s: &[u8]) {
        let n = s.len().min(LINE_MAX).min(self.max_len);
        self.line[..n].copy_from_slice(&s[..n]);
        self.len = n;
        self.pos = n;
    }

    /// 整行重画：回车、提示符、内容、清掉多余尾巴，最后把光标放回 pos
    fn redraw(&mut self) {
        sys::cursor(false);
        print(b"\r");
        prompt();
        print(&self.line[..self.len]);
        if self.shown > self.len {
            for _ in self.len..self.shown {
                print(b" ");
            }
        }
        self.shown = self.len;
        sys::cursor_col((PROMPT.len() + self.pos) as u64);
        sys::cursor(true);
    }
}

/// 命令历史，环形保存最近 HIST_MAX 条
struct History {
    buf: [[u8; LINE_MAX]; HIST_MAX],
    lens: [usize; HIST_MAX],
    count: usize,
    next: usize,
    nav: usize,
}

impl History {
    const fn new() -> History {
        History {
            buf: [[0; LINE_MAX]; HIST_MAX],
            lens: [0; HIST_MAX],
            count: 0,
            next: 0,
            nav: 0,
        }
    }

    fn push(&mut self, s: &[u8]) {
        if s.is_empty() {
            return;
        }
        if self.count > 0 {
            let last = (self.next + HIST_MAX - 1) % HIST_MAX;
            if self.lens[last] == s.len() && &self.buf[last][..s.len()] == s {
                return;
            }
        }
        let n = s.len().min(LINE_MAX);
        self.buf[self.next][..n].copy_from_slice(&s[..n]);
        self.lens[self.next] = n;
        self.next = (self.next + 1) % HIST_MAX;
        if self.count < HIST_MAX {
            self.count += 1;
        }
        self.nav = self.count;
    }

    fn get(&self, k: usize) -> &[u8] {
        let start = (self.next + HIST_MAX - self.count) % HIST_MAX;
        let i = (start + k) % HIST_MAX;
        &self.buf[i][..self.lens[i]]
    }

    fn up(&mut self) -> Option<&[u8]> {
        if self.count == 0 {
            return None;
        }
        if self.nav >= self.count {
            self.nav = self.count - 1;
        } else if self.nav > 0 {
            self.nav -= 1;
        }
        Some(self.get(self.nav))
    }

    fn down(&mut self) -> Option<&[u8]> {
        if self.count == 0 {
            return None;
        }
        if self.nav + 1 < self.count {
            self.nav += 1;
            Some(self.get(self.nav))
        } else {
            self.nav = self.count;
            Some(&[])
        }
    }
}

fn welcome() {
    let mut info = SysInfo::ZERO;
    sysinfo(&mut info);
    print(b"Welcome to AlanOS v");
    print(version(&info));
    print(b", Type 'help' for commands.\r\n");
    prompt();
}

fn prompt() {
    sys::write(STDOUT_GREEN, PROMPT);
}

/// 当前控制台宽度下允许输入的最大字符数，避免折行
fn max_input(info: &SysInfo) -> usize {
    let cols = info.console_cols as usize;
    if cols == 0 {
        return LINE_MAX;
    }
    cols.saturating_sub(PROMPT.len()).clamp(8, LINE_MAX)
}

fn version(info: &SysInfo) -> &[u8] {
    let mut n = 0;
    while n < info.version.len() && info.version[n] != 0 {
        n += 1;
    }
    &info.version[..n]
}

fn execute(line: &[u8], info: &SysInfo) {
    let (cmd, rest) = split_cmd(line);
    match cmd {
        b"" => {}
        b"help" => print(HELP),
        b"ver" => {
            print(b"AlanOS v");
            print(version(info));
            print(b"\r\n");
        }
        b"sysinfo" => cmd_sysinfo(info),
        b"ticks" => {
            print(b"ticks: ");
            print_dec(info.ticks);
            print(b"\r\n");
        }
        b"timer" => {
            print(b"lapic: ");
            print_dec(info.lapic_hz);
            print(b" Hz, tick ");
            print_dec(info.tick_hz);
            print(b" Hz\r\n");
        }
        b"heap" => {
            print(b"free frames: ");
            print_dec(info.free_frames);
            print(b"\r\n");
        }
        b"clear" => sys::clear(),
        b"reboot" => sys::reboot(),
        b"poweroff" => confirm_poweroff(),
        b"ls" => cmd_ls(rest),
        b"cat" => cmd_cat(rest),
        b"echo" => cmd_echo(rest),
        b"touch" => cmd_touch(rest),
        b"mkdir" => cmd_mkdir(rest),
        b"rm" => cmd_rm(rest),
        b"cd" => cmd_cd(rest),
        b"pwd" => cmd_pwd(),
        b"run" => cmd_run(rest),
        b"bg" => cmd_bg(rest),
        b"wait" => cmd_wait(rest),
        b"exec" => cmd_exec(rest),
        b"ps" => sys::ps(),
        b"pid" => {
            print(b"pid: ");
            print_dec(sys::getpid());
            print(b"\r\n");
        }
        b"osconf" => cmd_osconf(),
        b"edit" => cmd_edit(rest),
        b"games" => cmd_games(),
        b"crash" => cmd_crash(rest),
        b"files" => cmd_files(),
        other => {
            sys::write(sys::STDERR, b"unknown: ");
            sys::write(sys::STDERR, other);
            print(b"\r\n");
        }
    }
}

/// 拆成命令名和剩余参数（都已去掉首尾空格）
fn split_cmd(line: &[u8]) -> (&[u8], &[u8]) {
    let s = trim(line);
    match s.iter().position(|&c| c == b' ') {
        Some(i) => (&s[..i], trim(&s[i + 1..])),
        None => (s, &s[s.len()..]),
    }
}

fn cmd_ls(path: &[u8]) {
    let path: &[u8] = if path.is_empty() { b"." } else { path };
    let fd = sys::open(path, sys::O_RDONLY);
    if fd == u64::MAX {
        err(b"ls: not found: ", path);
        return;
    }

    let mut name = [0u8; sys::NAME_MAX];
    let mut full = [0u8; 160];
    loop {
        let n = sys::read(fd, &mut name);
        if n == u64::MAX {
            err(b"ls: read error: ", path);
            break;
        }
        if n == 0 {
            break;
        }
        let n = (n as usize).min(name.len());
        let entry = &name[..n];

        let mut is_dir = false;
        if let Some(len) = join_path(path, entry, &mut full) {
            let mut st = sys::Stat::ZERO;
            if sys::stat(&full[..len], &mut st) == 0 && st.kind == sys::STAT_DIR {
                is_dir = true;
            }
        }

        if is_dir {
            // 目录用强调色显示，并在名字后面加 '/'
            let mut tmp = [0u8; sys::NAME_MAX + 1];
            tmp[..n].copy_from_slice(entry);
            tmp[n] = b'/';
            sys::write(sys::STDOUT_GREEN, &tmp[..n + 1]);
            print(b"\r\n");
        } else {
            print(entry);
            print(b"\r\n");
        }
    }
    sys::close(fd);
}

/// 把目录和子项拼成完整路径，返回长度
fn join_path(dir: &[u8], name: &[u8], out: &mut [u8; 160]) -> Option<usize> {
    let mut n;
    if dir == b"/" {
        out[0] = b'/';
        n = 1usize;
    } else {
        if dir.len() > out.len() {
            return None;
        }
        out[..dir.len()].copy_from_slice(dir);
        n = dir.len();
        if n == 0 || out[n - 1] != b'/' {
            if n >= out.len() {
                return None;
            }
            out[n] = b'/';
            n += 1;
        }
    }
    if n + name.len() > out.len() {
        return None;
    }
    out[n..n + name.len()].copy_from_slice(name);
    Some(n + name.len())
}

fn cmd_cat(path: &[u8]) {
    if path.is_empty() {
        err(b"cat: need a path\r\n", b"");
        return;
    }
    let fd = sys::open(path, sys::O_RDONLY);
    if fd == u64::MAX {
        err(b"cat: not found: ", path);
        return;
    }

    let mut buf = [0u8; 256];
    loop {
        let n = sys::read(fd, &mut buf);
        if n == u64::MAX {
            err(b"cat: read error: ", path);
            break;
        }
        if n == 0 {
            break;
        }
        print(&buf[..n as usize]);
    }
    sys::close(fd);
}

fn cmd_echo(rest: &[u8]) {
    // echo text > file
    if let Some(i) = rest.iter().position(|&c| c == b'>') {
        let text = trim(&rest[..i]);
        let path = trim(&rest[i + 1..]);
        if path.is_empty() {
            err(b"echo: need a path after '>'\r\n", b"");
            return;
        }
        let fd = sys::open(path, sys::O_WRONLY | sys::O_CREAT | sys::O_TRUNC);
        if fd == u64::MAX {
            err(b"echo: cannot create: ", path);
            return;
        }
        sys::write(fd, text);
        sys::write(fd, b"\r\n");
        sys::close(fd);
        return;
    }

    print(rest);
    print(b"\r\n");
}

fn cmd_touch(path: &[u8]) {
    if path.is_empty() {
        err(b"touch: need a path\r\n", b"");
        return;
    }
    let fd = sys::open(path, sys::O_WRONLY | sys::O_CREAT);
    if fd == u64::MAX {
        err(b"touch: failed: ", path);
        return;
    }
    sys::close(fd);
}

fn cmd_mkdir(path: &[u8]) {
    if path.is_empty() {
        err(b"mkdir: need a path\r\n", b"");
        return;
    }
    if sys::mkdir(path) == u64::MAX {
        err(b"mkdir: failed: ", path);
    }
}

fn cmd_rm(path: &[u8]) {
    if path.is_empty() {
        err(b"rm: need a path\r\n", b"");
        return;
    }
    if sys::unlink(path) == u64::MAX {
        err(b"rm: failed: ", path);
    }
}

fn err(msg: &[u8], arg: &[u8]) {
    sys::write(sys::STDERR, msg);
    if !arg.is_empty() {
        sys::write(sys::STDERR, arg);
    }
    print(b"\r\n");
}

fn cmd_run(rest: &[u8]) {
    let (name, args) = split_cmd(rest);
    if name.is_empty() {
        err(b"run: need a program name\r\n", b"");
        return;
    }
    if !install_argv(name, args) {
        err(b"run: arguments too long\r\n", b"");
        return;
    }
    let pid = spawn(name);
    if pid == u64::MAX {
        return;
    }
    print(b"started pid ");
    print_dec(pid);
    print(b"\r\n");
    let code = sys::wait(pid);
    if code == u64::MAX {
        err(b"run: wait failed: ", name);
        return;
    }
    print(b"pid ");
    print_dec(pid);
    print(b" exited with ");
    print_dec(code);
    print(b"\r\n");
}

fn cmd_bg(rest: &[u8]) {
    let (name, args) = split_cmd(rest);
    if name.is_empty() {
        err(b"bg: need a program name\r\n", b"");
        return;
    }
    if !install_argv(name, args) {
        err(b"bg: arguments too long\r\n", b"");
        return;
    }
    let pid = spawn(name);
    if pid == u64::MAX {
        return;
    }
    print(b"started pid ");
    print_dec(pid);
    print(b"\r\n");
}

fn spawn(name: &[u8]) -> u64 {
    if name.is_empty() {
        err(b"need a program name, try: hello spin\r\n", b"");
        return u64::MAX;
    }
    let pid = sys::spawn(name);
    if pid == u64::MAX {
        err(b"no such program: ", name);
    }
    pid
}

fn cmd_wait(rest: &[u8]) {
    let Some(pid) = parse_dec(rest) else {
        err(b"wait: usage: wait <pid>\r\n", b"");
        return;
    };
    let code = sys::wait(pid);
    if code == u64::MAX {
        err(b"wait: not a child: ", rest);
        return;
    }
    print(b"pid ");
    print_dec(pid);
    print(b" exited with ");
    print_dec(code);
    print(b"\r\n");
}

fn cmd_osconf() {
    let pid = sys::spawn(b"osconf");
    if pid == u64::MAX {
        err(b"osconf: cannot start\r\n", b"");
        return;
    }
    sys::wait(pid);
    // osconf 退出时已经清屏；这里再恢复一次，防止它异常结束
    sys::header(0);
    sys::clear();
}

fn cmd_edit(rest: &[u8]) {
    let default = b"/edit.txt";
    let path: &[u8] = if rest.is_empty() { &default[..] } else { rest };
    if !install_argv_one(b"edit", path) {
        err(b"edit: bad path\r\n", b"");
        return;
    }
    let pid = sys::spawn(b"edit");
    if pid == u64::MAX {
        err(b"edit: cannot start\r\n", b"");
        return;
    }
    sys::wait(pid);
    sys::header(0);
    sys::clear();
}

fn cmd_games() {
    let pid = sys::spawn(b"games");
    if pid == u64::MAX {
        err(b"games: cannot start\r\n", b"");
        return;
    }
    sys::wait(pid);
    sys::header(0);
    sys::clear();
}

fn cmd_crash(rest: &[u8]) {
    if !install_argv(b"crash", rest) {
        err(b"crash: arguments too long\r\n", b"");
        return;
    }
    let pid = spawn(b"crash");
    if pid == u64::MAX {
        return;
    }
    let code = sys::wait(pid);
    print(b"crash: pid ");
    print_dec(pid);
    print(b" exited with ");
    print_dec(code);
    print(b", shell survived\r\n");
}

fn cmd_files() {
    let pid = sys::spawn(b"files");
    if pid == u64::MAX {
        err(b"files: cannot start\r\n", b"");
        return;
    }
    sys::wait(pid);
    sys::header(0);
    sys::clear();
}

fn cmd_exec(rest: &[u8]) {
    let (name, args) = split_cmd(rest);
    if name.is_empty() {
        err(b"exec: need a program name\r\n", b"");
        return;
    }
    if !install_argv(name, args) {
        err(b"exec: arguments too long\r\n", b"");
        return;
    }
    // 成功时不会返回
    if sys::exec(name) == u64::MAX {
        err(b"exec: no such program: ", name);
    }
}

fn cmd_cd(path: &[u8]) {
    let path: &[u8] = if path.is_empty() { b"." } else { path };
    if sys::chdir(path) == u64::MAX {
        err(b"cd: no such directory: ", path);
    }
}

fn cmd_pwd() {
    let mut buf = [0u8; 128];
    let n = sys::getcwd(&mut buf);
    if n == u64::MAX {
        err(b"pwd: failed\r\n", b"");
        return;
    }
    print(&buf[..n as usize]);
    print(b"\r\n");
}

const ARG_BUF: usize = 256;

fn push_arg(buf: &mut [u8; ARG_BUF], len: &mut usize, s: &[u8]) -> bool {
    if *len + s.len() + 1 > ARG_BUF {
        return false;
    }
    buf[*len..*len + s.len()].copy_from_slice(s);
    *len += s.len();
    buf[*len] = 0;
    *len += 1;
    true
}

/// argv[0] = program，后面按空格拆分
fn install_argv(prog: &[u8], rest: &[u8]) -> bool {
    let mut buf = [0u8; ARG_BUF];
    let mut len = 0usize;
    if !push_arg(&mut buf, &mut len, prog) {
        return false;
    }
    let mut i = 0usize;
    while i < rest.len() {
        while i < rest.len() && rest[i] == b' ' {
            i += 1;
        }
        let start = i;
        while i < rest.len() && rest[i] != b' ' {
            i += 1;
        }
        if start < i && !push_arg(&mut buf, &mut len, &rest[start..i]) {
            return false;
        }
    }
    sys::set_argv(&buf[..len]) == 0
}

/// 一个程序 + 一个参数，参数里的空格保留
fn install_argv_one(prog: &[u8], arg: &[u8]) -> bool {
    let mut buf = [0u8; ARG_BUF];
    let mut len = 0usize;
    push_arg(&mut buf, &mut len, prog)
        && push_arg(&mut buf, &mut len, arg)
        && sys::set_argv(&buf[..len]) == 0
}

fn parse_dec(s: &[u8]) -> Option<u64> {
    if s.is_empty() {
        return None;
    }
    let mut v: u64 = 0;
    for &c in s {
        if !c.is_ascii_digit() {
            return None;
        }
        v = v.checked_mul(10)?.checked_add((c - b'0') as u64)?;
    }
    Some(v)
}

fn cmd_sysinfo(info: &SysInfo) {
    print(b"AlanOS v");
    print(version(info));
    print(b"\r\nfree frames: ");
    print_dec(info.free_frames);
    print(b"\r\nheap base  : ");
    print_hex(info.heap_base);
    print(b"\r\nheap pages : ");
    print_dec(info.heap_pages);
    print(b"\r\nscreen     : ");
    print_dec(info.fb_width);
    print(b"x");
    print_dec(info.fb_height);
    print(b"\r\npixel fmt  : ");
    let fmt: &[u8] = match info.pixel_format {
        0 => b"RGBX",
        1 => b"BGRX",
        2 => b"BITMASK",
        _ => b"?",
    };
    print(fmt);
    print(b"\r\nPAT / LA57 : ");
    print_dec(info.pat);
    print(b" / ");
    print_dec(info.la57);
    print(b"\r\nlapic      : ");
    print_dec(info.lapic_hz);
    print(b" Hz\r\nticks      : ");
    print_dec(info.ticks);
    print(b"\r\n");
}

fn confirm_poweroff() {
    print(b"Power Off Now? (Y/n) ");
    let mut b = [0u8; 1];
    loop {
        if read(STDIN, &mut b) != 1 {
            continue;
        }
        match b[0] {
            b'y' | b'Y' | b'\n' => {
                if b[0] != b'\n' {
                    print(&b);
                }
                print(b"\r\nPowering off...\r\n");
                sys::poweroff();
            }
            b'n' | b'N' => {
                print(&b);
                print(b"\r\nCancelled.\r\n");
                return;
            }
            _ => {}
        }
    }
}

const COMMANDS: &[&str] = &[
    "help", "ver", "sysinfo", "ticks", "timer", "heap", "clear", "reboot", "poweroff", "ls", "cat",
    "echo", "touch", "mkdir", "rm", "cd", "pwd", "run", "bg", "wait", "exec", "ps", "pid",
    "osconf", "edit", "games", "crash", "files",
];

const PROGRAMS: &[&str] = &[
    "shell", "hello", "spin", "osconf", "edit", "games", "args", "crash", "files",
];

const MAX_MATCHES: usize = 24;

fn is_path_cmd(cmd: &[u8]) -> bool {
    cmd == b"ls"
        || cmd == b"cat"
        || cmd == b"rm"
        || cmd == b"touch"
        || cmd == b"mkdir"
        || cmd == b"edit"
        || cmd == b"cd"
}

fn push_match(
    out: &mut [[u8; LINE_MAX]; MAX_MATCHES],
    lens: &mut [usize; MAX_MATCHES],
    total: &mut usize,
    prefix: &[u8],
    s: &[u8],
) {
    if *total >= MAX_MATCHES || s.len() > LINE_MAX || !s.starts_with(prefix) {
        return;
    }
    out[*total][..s.len()].copy_from_slice(s);
    lens[*total] = s.len();
    *total += 1;
}

/// 把 `token_prefix` 当作文件路径，从 ramfs 里列出以它开头的项
fn path_matches(
    token_prefix: &[u8],
    out: &mut [[u8; LINE_MAX]; MAX_MATCHES],
    lens: &mut [usize; MAX_MATCHES],
    total: &mut usize,
) {
    let slash = token_prefix.iter().rposition(|&c| c == b'/');
    let (dir_prefix, base, dir_path): (&[u8], &[u8], &[u8]) = match slash {
        Some(i) => (&token_prefix[..=i], &token_prefix[i + 1..], {
            if i == 0 { b"/" } else { &token_prefix[..i] }
        }),
        None => (&token_prefix[..0], token_prefix, b"."),
    };

    let fd = sys::open(dir_path, sys::O_RDONLY);
    if fd == u64::MAX {
        return;
    }

    let mut name = [0u8; sys::NAME_MAX];
    loop {
        let n = sys::read(fd, &mut name);
        if n == u64::MAX || n == 0 {
            break;
        }
        let n = (n as usize).min(name.len());
        let entry = &name[..n];
        if !entry.starts_with(base) {
            continue;
        }
        let len = dir_prefix.len() + entry.len();
        if *total >= MAX_MATCHES || len > LINE_MAX {
            break;
        }
        out[*total][..dir_prefix.len()].copy_from_slice(dir_prefix);
        out[*total][dir_prefix.len()..len].copy_from_slice(entry);
        lens[*total] = len;
        *total += 1;
    }
    sys::close(fd);
}

fn complete(ed: &mut Editor) {
    // 当前 token 的范围
    let mut start = ed.pos;
    while start > 0 && ed.line[start - 1] != b' ' {
        start -= 1;
    }
    let mut end = ed.pos;
    while end < ed.len && ed.line[end] != b' ' {
        end += 1;
    }
    let prefix = &ed.line[start..ed.pos];

    // 第几个参数（0 = 命令，1 = 第一个参数）
    let mut index = 0usize;
    for &c in &ed.line[..start] {
        if c == b' ' {
            index += 1;
        }
    }

    let mut cand = [[0u8; LINE_MAX]; MAX_MATCHES];
    let mut lens = [0usize; MAX_MATCHES];
    let mut total = 0usize;

    if index == 0 {
        for cmd in COMMANDS {
            push_match(&mut cand, &mut lens, &mut total, prefix, cmd.as_bytes());
        }
    } else if index == 1 {
        let cmd = trim(&ed.line[..start.saturating_sub(1)]);
        if cmd == b"run" || cmd == b"bg" || cmd == b"exec" {
            for prog in PROGRAMS {
                push_match(&mut cand, &mut lens, &mut total, prefix, prog.as_bytes());
            }
        } else if is_path_cmd(cmd) {
            path_matches(prefix, &mut cand, &mut lens, &mut total);
        } else {
            return;
        }
    } else {
        return;
    }

    if total == 0 {
        return;
    }

    // 多个候选的公共前缀
    let mut common = 0usize;
    if total > 1 {
        'outer: loop {
            let first = &cand[0][..lens[0]];
            if common >= first.len() {
                break;
            }
            let ch = first[common];
            for i in 1..total {
                let b = &cand[i][..lens[i]];
                if common >= b.len() || b[common] != ch {
                    break 'outer;
                }
            }
            common += 1;
        }
    }

    if total == 1 || common > prefix.len() {
        let word: &[u8] = if total == 1 {
            &cand[0][..lens[0]]
        } else {
            &cand[0][..common]
        };
        let space = if index == 0 { 1 } else { 0 };
        let new_prefix = start + word.len() + space;
        if new_prefix + (ed.len - end) > LINE_MAX {
            return;
        }
        ed.line.copy_within(end..ed.len, new_prefix);
        ed.line[start..start + word.len()].copy_from_slice(word);
        if space == 1 {
            ed.line[start + word.len()] = b' ';
        }
        ed.len = new_prefix + (ed.len - end);
        ed.pos = new_prefix;
        if total == 1 {
            ed.redraw();
            return;
        }
    }

    // 多个候选：列出来，再重画提示符和当前行
    sys::cursor(false);
    print(b"\r\n");
    for i in 0..total {
        if i > 0 {
            print(b"  ");
        }
        print(&cand[i][..lens[i]]);
    }
    print(b"\r\n");
    ed.shown = 0;
    ed.redraw();
}

fn trim(mut s: &[u8]) -> &[u8] {
    while let Some((&b' ', rest)) = s.split_first() {
        s = rest;
    }
    while let Some((&b' ', rest)) = s.split_last() {
        s = rest;
    }
    s
}
