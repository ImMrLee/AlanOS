//! edit：一个最小的全屏文本编辑器。
//!
//! 文件固定为 /edit.txt。Ctrl+S 保存并退出，Ctrl+C 不保存退出。

#![no_std]
#![no_main]

use user::{sys, ui};

const DEFAULT_PATH: &[u8] = b"/edit.txt";
const PATH_MAX: usize = 128;
const BUF_MAX: usize = 2048;
const SCALE: i32 = 2;
const CW: i32 = 8 * SCALE;
const CH: i32 = 16 * SCALE;

const HINTS: &[u8] = b"Ctrl+S  Save And Exit        Ctrl+C  Exit Without Saving";

const CTRL_C: u8 = 0x03;
const CTRL_S: u8 = 0x13;

struct Layout {
    w: i32,
    h: i32,
    px: i32,
    py: i32,
    pw: i32,
    ph: i32,
    tx: i32,
    ty: i32,
    cols: usize,
    rows: usize,
}

impl Layout {
    fn new(info: &sys::SysInfo) -> Layout {
        let w = info.fb_width as i32;
        let h = info.fb_height as i32;
        let px = 40;
        let py = 70;
        let pw = (w - 80).max(320);
        let ph = (h - 140).max(160);
        Layout {
            w,
            h,
            px,
            py,
            pw,
            ph,
            tx: px + 16,
            ty: py + 36,
            cols: (((pw - 32) / CW).max(8)) as usize,
            rows: (((ph - 56) / CH).max(2)) as usize,
        }
    }
}

struct Editor {
    buf: [u8; BUF_MAX],
    len: usize,
    pos: usize,
    top: usize,
    cols: usize,
    failed: bool,
    path: [u8; PATH_MAX],
    plen: usize,
    pal: sys::Theme,
}

impl Editor {
    fn new() -> Editor {
        let mut pal = sys::Theme::ZERO;
        sys::theme_get(&mut pal);
        Editor {
            buf: [0; BUF_MAX],
            len: 0,
            pos: 0,
            top: 0,
            cols: 1,
            failed: false,
            path: [0; PATH_MAX],
            plen: 0,
            pal,
        }
    }

    fn set_path(&mut self, p: &[u8]) {
        let n = p.len().min(PATH_MAX);
        self.path[..n].copy_from_slice(&p[..n]);
        self.plen = n;
    }

    fn path(&self) -> &[u8] {
        &self.path[..self.plen]
    }

    fn load(&mut self) {
        let fd = sys::open(self.path(), sys::O_RDONLY);
        if fd == u64::MAX {
            return;
        }
        let mut total = 0usize;
        loop {
            let n = sys::read(fd, &mut self.buf[total..]);
            if n == u64::MAX || n == 0 {
                break;
            }
            total += n as usize;
            if total >= BUF_MAX {
                break;
            }
        }
        sys::close(fd);
        self.len = total;
        self.pos = total;
    }

    fn save(&self) -> bool {
        let fd = sys::open(self.path(), sys::O_WRONLY | sys::O_CREAT | sys::O_TRUNC);
        if fd == u64::MAX {
            return false;
        }
        let n = sys::write(fd, &self.buf[..self.len]);
        sys::close(fd);
        n != u64::MAX
    }

    fn cursor_line_col(&self) -> (usize, usize) {
        let mut line = 0usize;
        let mut col = 0usize;
        for &c in &self.buf[..self.pos] {
            if c == b'\n' {
                line += 1;
                col = 0;
            } else {
                col += 1;
            }
        }
        (line, col)
    }

    /// 第 `target` 行的 (起始, 结束)
    fn line_bounds(&self, target: usize) -> Option<(usize, usize)> {
        let mut line = 0usize;
        let mut start = 0usize;
        for i in 0..=self.len {
            if i == self.len || self.buf[i] == b'\n' {
                if line == target {
                    return Some((start, i));
                }
                line += 1;
                start = i + 1;
            }
        }
        None
    }

    fn insert_byte(&mut self, c: u8) {
        if self.len >= BUF_MAX {
            return;
        }
        self.buf.copy_within(self.pos..self.len, self.pos + 1);
        self.buf[self.pos] = c;
        self.len += 1;
        self.pos += 1;
    }

    fn insert(&mut self, c: u8) {
        let (_, col) = self.cursor_line_col();
        if c >= 0x20 && col >= self.cols {
            self.insert_byte(b'\n');
        }
        self.insert_byte(c);
    }

    fn backspace(&mut self) {
        if self.pos == 0 {
            return;
        }
        self.buf.copy_within(self.pos..self.len, self.pos - 1);
        self.len -= 1;
        self.pos -= 1;
    }

    fn move_up(&mut self) {
        let (line, col) = self.cursor_line_col();
        if line == 0 {
            return;
        }
        if let Some((start, end)) = self.line_bounds(line - 1) {
            self.pos = start + col.min(end - start);
        }
    }

    fn move_down(&mut self) {
        let (line, col) = self.cursor_line_col();
        if let Some((start, end)) = self.line_bounds(line + 1) {
            self.pos = start + col.min(end - start);
        }
    }

    fn draw(&mut self, l: &Layout) {
        let (line, col) = self.cursor_line_col();
        if line < self.top {
            self.top = line;
        } else if line >= self.top + l.rows {
            self.top = line + 1 - l.rows;
        }

        sys::fill_rect(
            l.px + 4,
            l.py + 4,
            (l.pw - 8) as u32,
            (l.ph - 8) as u32,
            self.pal.panel,
        );

        // 文件路径和错误提示
        sys::text(
            l.px + 16,
            l.py + 10,
            1,
            self.pal.dim,
            self.pal.panel,
            b"file: ",
        );
        sys::text(
            l.px + 64,
            l.py + 10,
            1,
            self.pal.dim,
            self.pal.panel,
            self.path(),
        );
        if self.failed {
            sys::text(
                l.px + l.pw - 144,
                l.py + 10,
                1,
                self.pal.error,
                self.pal.panel,
                b"SAVE FAILED",
            );
        }

        // 可见行
        let mut idx = 0usize;
        let mut li = 0usize;
        loop {
            let start = idx;
            while idx < self.len && self.buf[idx] != b'\n' {
                idx += 1;
            }
            let end = idx;
            if li >= self.top && li < self.top + l.rows {
                let n = (end - start).min(l.cols);
                if n > 0 {
                    let y = l.ty + ((li - self.top) as i32) * CH;
                    sys::text(
                        l.tx,
                        y,
                        SCALE as u32,
                        self.pal.fg,
                        self.pal.panel,
                        &self.buf[start..start + n],
                    );
                }
            }
            if idx >= self.len {
                break;
            }
            idx += 1;
            li += 1;
        }

        // 光标
        if line >= self.top && line < self.top + l.rows {
            let row = (line - self.top) as i32;
            let ccol = col.min(l.cols.saturating_sub(1)) as i32;
            sys::fill_rect(
                l.tx + ccol * CW,
                l.ty + row * CH,
                3,
                CH as u32,
                self.pal.accent,
            );
        }

        // 底部快捷键
        sys::fill_rect(0, l.h - 70, l.w as u32, 70, self.pal.bg);
        ui::hint(l.w, l.h, self.pal, HINTS);
    }

    fn draw_all(&self, l: &Layout) {
        sys::fill_rect(0, 0, l.w as u32, l.h as u32, self.pal.bg);
        sys::header(2);
        ui::panel(l.px, l.py, l.pw, l.ph, self.pal);
    }
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let mut info = sys::SysInfo::ZERO;
    sys::sysinfo(&mut info);
    let l = Layout::new(&info);

    let mut ed = Editor::new();
    ed.cols = l.cols;

    // argv[0] = "edit"，argv[1] 是路径
    let mut argv = [0u8; 256];
    let n = sys::get_argv(&mut argv);
    let mut i = 0usize;
    while i < n as usize && argv[i] != 0 {
        i += 1;
    }
    if i < n as usize {
        i += 1;
    }
    let start = i;
    while i < n as usize && argv[i] != 0 {
        i += 1;
    }
    if start < i {
        ed.set_path(&argv[start..i]);
    } else {
        ed.set_path(DEFAULT_PATH);
    }
    ed.load();

    sys::cursor(false);
    ed.draw_all(&l);
    ed.draw(&l);

    let mut keys = [0u8; 16];
    loop {
        let n = sys::read(sys::STDIN, &mut keys);
        if n == u64::MAX {
            continue;
        }
        for &c in &keys[..(n as usize).min(keys.len())] {
            ed.failed = false;
            match c {
                CTRL_C => exit_to_shell(),
                CTRL_S => {
                    if ed.save() {
                        exit_to_shell();
                    } else {
                        ed.failed = true;
                    }
                }
                8 => ed.backspace(),
                b'\n' => ed.insert_byte(b'\n'),
                0x80 => {
                    if ed.pos > 0 {
                        ed.pos -= 1;
                    }
                }
                0x81 => {
                    if ed.pos < ed.len {
                        ed.pos += 1;
                    }
                }
                0x82 => ed.move_up(),
                0x83 => ed.move_down(),
                0x20..=0x7e => ed.insert(c),
                _ => {}
            }
            ed.draw(&l);
        }
    }
}

fn exit_to_shell() -> ! {
    sys::header(0);
    sys::clear();
    sys::exit(0);
}
