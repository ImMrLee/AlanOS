//! AlanOS 用户态 shell：运行在 ring 3，只通过系统调用和内核交互。

#![no_std]
#![no_main]

use user::sys;
use user::sys::{print, print_dec, print_hex, read, sysinfo, SysInfo, STDIN, STDOUT_GREEN};

const LINE_MAX: usize = 128;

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
  ls [path]          list a directory
  cat <path>         print a file
  echo <text>        print text
  echo <text> > <p>  write text to a file
  touch <path>       create an empty file
  mkdir <path>       create a directory
  rm <path>          remove a file or empty dir
processes:
  run <name>         start a program and wait
  bg <name>          start a program in the background
  wait <pid>         wait for a child and show its exit code
  exec <name>        replace this shell with a program
  ps                 list processes
  pid                show this shell's pid
programs:
  hello              print pid and exit
  spin               heartbeat every ~1.5s, 5 times
";

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    sys::clear();
    welcome();

    let mut line = [0u8; LINE_MAX];
    let mut len = 0usize;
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
                    print(b"\r\n");
                    let mut info = SysInfo::ZERO;
                    sysinfo(&mut info);
                    execute(&line[..len], &info);
                    len = 0;
                    prompt();
                }
                8 => {
                    if len > 0 {
                        len -= 1;
                        print(b"\x08");
                    }
                }
                0x20..=0x7e => {
                    if len + 1 < LINE_MAX {
                        line[len] = c;
                        len += 1;
                        print(&[c]);
                    }
                }
                _ => {}
            }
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
    sys::write(STDOUT_GREEN, b"alanos> ");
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
    let path: &[u8] = if path.is_empty() { b"/" } else { path };
    let fd = sys::open(path, sys::O_RDONLY);
    if fd == u64::MAX {
        err(b"ls: not found: ", path);
        return;
    }

    let mut name = [0u8; sys::NAME_MAX];
    loop {
        let n = sys::read(fd, &mut name);
        if n == u64::MAX {
            err(b"ls: read error: ", path);
            break;
        }
        if n == 0 {
            break;
        }
        print(&name[..n as usize]);
        print(b"\r\n");
    }
    sys::close(fd);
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

fn cmd_run(name: &[u8]) {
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

fn cmd_bg(name: &[u8]) {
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

fn cmd_exec(name: &[u8]) {
    if name.is_empty() {
        err(b"exec: need a program name\r\n", b"");
        return;
    }
    // 成功时不会返回
    if sys::exec(name) == u64::MAX {
        err(b"exec: no such program: ", name);
    }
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

fn trim(mut s: &[u8]) -> &[u8] {
    while let Some((&b' ', rest)) = s.split_first() {
        s = rest;
    }
    while let Some((&b' ', rest)) = s.split_last() {
        s = rest;
    }
    s
}
