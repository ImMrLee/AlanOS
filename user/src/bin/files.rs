//! files：Files Manager。
//!
//! 浏览 VFS 目录（包括挂载在 `/disk` 的 FAT32），查看文本文件。
//! 只读：不提供删除、重命名和写入。

#![no_std]
#![no_main]

use core::ptr::addr_of_mut;

use user::{sys, ui};

const MAX_ENTRIES: usize = 64;
const VIEW_MAX: usize = 16 * 1024;
const ROW_H: i32 = 26;
const VIEW_ROW_H: i32 = 24;

#[derive(Clone, Copy)]
struct Entry {
    name: [u8; sys::NAME_MAX],
    len: u8,
    is_dir: bool,
    size: u32,
}

impl Entry {
    const EMPTY: Entry = Entry {
        name: [0; sys::NAME_MAX],
        len: 0,
        is_dir: false,
        size: 0,
    };
}

struct App {
    info: sys::SysInfo,
    th: sys::Theme,
    path: [u8; sys::PATH_MAX],
    path_len: usize,
    entries: [Entry; MAX_ENTRIES],
    count: usize,
    selected: usize,
    top: usize,
    viewing: bool,
    view_name: [u8; sys::NAME_MAX],
    view_len: usize,
    view_size: u64,
    content: [u8; VIEW_MAX],
    content_len: usize,
    scroll: usize,
}

impl App {
    const EMPTY: App = App {
        info: sys::SysInfo::ZERO,
        th: sys::Theme::ZERO,
        path: [0; sys::PATH_MAX],
        path_len: 0,
        entries: [Entry::EMPTY; MAX_ENTRIES],
        count: 0,
        selected: 0,
        top: 0,
        viewing: false,
        view_name: [0; sys::NAME_MAX],
        view_len: 0,
        view_size: 0,
        content: [0; VIEW_MAX],
        content_len: 0,
        scroll: 0,
    };

    fn init(&mut self) {
        sys::sysinfo(&mut self.info);
        sys::theme_get(&mut self.th);
        let mut st = sys::Stat::ZERO;
        let start: &[u8] = if sys::stat(b"/disk", &mut st) == 0 {
            b"/disk"
        } else {
            b"/"
        };
        self.set_path(start);
        self.load_dir();
    }

    fn set_path(&mut self, p: &[u8]) {
        self.path_len = p.len().min(sys::PATH_MAX);
        self.path[..self.path_len].copy_from_slice(&p[..self.path_len]);
    }

    fn full_path(&self, name: &[u8], out: &mut [u8; sys::PATH_MAX]) -> usize {
        let n = if self.path_len == 1 && self.path[0] == b'/' {
            out[0] = b'/';
            1
        } else {
            out[..self.path_len].copy_from_slice(&self.path[..self.path_len]);
            out[self.path_len] = b'/';
            self.path_len + 1
        };
        let take = name.len().min(sys::PATH_MAX - n);
        out[n..n + take].copy_from_slice(&name[..take]);
        n + take
    }

    fn load_dir(&mut self) {
        self.count = 0;
        self.selected = 0;
        self.top = 0;

        let fd = sys::open(&self.path[..self.path_len], sys::O_RDONLY);
        if fd == u64::MAX {
            return;
        }
        loop {
            let mut name = [0u8; sys::NAME_MAX];
            let n = sys::read(fd, &mut name);
            if n == u64::MAX || n == 0 {
                break;
            }
            let n = (n as usize).min(sys::NAME_MAX);
            if self.count >= MAX_ENTRIES {
                break;
            }

            let mut full = [0u8; sys::PATH_MAX];
            let flen = self.full_path(&name[..n], &mut full);
            let mut st = sys::Stat::ZERO;
            let is_dir = sys::stat(&full[..flen], &mut st) == 0 && st.kind == sys::STAT_DIR;

            let entry = &mut self.entries[self.count];
            entry.name[..n].copy_from_slice(&name[..n]);
            entry.len = n as u8;
            entry.is_dir = is_dir;
            entry.size = st.size.min(u32::MAX as u64) as u32;
            self.count += 1;
        }
        sys::close(fd);
        self.sort();
    }

    fn sort(&mut self) {
        for i in 1..self.count {
            let mut j = i;
            while j > 0 && entry_less(&self.entries[j], &self.entries[j - 1]) {
                self.entries.swap(j, j - 1);
                j -= 1;
            }
        }
    }

    fn rows(&self) -> usize {
        let ph = self.info.fb_height as i32 - 160;
        (((ph - 70) / ROW_H).max(1)) as usize
    }

    fn view_rows(&self) -> usize {
        let ph = self.info.fb_height as i32 - 160;
        (((ph - 110) / VIEW_ROW_H).max(1)) as usize
    }

    fn ensure_visible(&mut self) {
        let rows = self.rows();
        if self.selected < self.top {
            self.top = self.selected;
        } else if self.selected >= self.top + rows {
            self.top = self.selected + 1 - rows;
        }
    }

    fn go_up(&mut self) {
        if self.path_len <= 1 {
            return;
        }
        let mut i = self.path_len - 1;
        while i > 0 && self.path[i] != b'/' {
            i -= 1;
        }
        if i == 0 {
            self.path[0] = b'/';
            self.path_len = 1;
        } else {
            self.path_len = i;
        }
        self.load_dir();
    }

    fn open_selected(&mut self) {
        if self.count == 0 {
            return;
        }
        let entry = self.entries[self.selected];
        let name = &entry.name[..entry.len as usize];

        let mut full = [0u8; sys::PATH_MAX];
        let flen = self.full_path(name, &mut full);

        if entry.is_dir {
            self.set_path(&full[..flen]);
            self.load_dir();
            return;
        }

        let fd = sys::open(&full[..flen], sys::O_RDONLY);
        if fd == u64::MAX {
            return;
        }
        let mut total = 0usize;
        while total < VIEW_MAX {
            let n = sys::read(fd, &mut self.content[total..]);
            if n == u64::MAX || n == 0 {
                break;
            }
            total += n as usize;
        }
        sys::close(fd);

        self.view_name[..entry.len as usize].copy_from_slice(name);
        self.view_len = entry.len as usize;
        self.view_size = entry.size as u64;
        self.content_len = total;
        self.scroll = 0;
        self.viewing = true;
    }

    fn handle(&mut self, key: u8) -> bool {
        if self.viewing {
            match key {
                sys::KEY_ESC | 0x08 | 0x7F => self.viewing = false,
                sys::KEY_UP => self.scroll = self.scroll.saturating_sub(1),
                sys::KEY_DOWN => self.scroll = (self.scroll + 1).min(self.max_scroll()),
                sys::KEY_LEFT => self.scroll = self.scroll.saturating_sub(10),
                sys::KEY_RIGHT => self.scroll = (self.scroll + 10).min(self.max_scroll()),
                sys::KEY_CTRL_C => return true,
                _ => {}
            }
            return false;
        }

        match key {
            sys::KEY_UP => {
                if self.selected > 0 {
                    self.selected -= 1;
                    self.ensure_visible();
                }
            }
            sys::KEY_DOWN => {
                if self.selected + 1 < self.count {
                    self.selected += 1;
                    self.ensure_visible();
                }
            }
            b'\n' => self.open_selected(),
            0x08 | 0x7F => self.go_up(),
            sys::KEY_ESC | sys::KEY_CTRL_C => return true,
            _ => {}
        }
        false
    }

    fn max_scroll(&self) -> usize {
        let mut lines = 1usize;
        for &b in &self.content[..self.content_len] {
            if b == b'\n' {
                lines += 1;
            }
        }
        lines.saturating_sub(self.view_rows())
    }

    fn draw(&self) {
        if self.viewing {
            self.draw_view();
        } else {
            self.draw_list();
        }
    }

    fn draw_list(&self) {
        let w = self.info.fb_width as i32;
        let h = self.info.fb_height as i32;
        let th = self.th;

        sys::fill_rect(0, 0, w as u32, h as u32, th.bg);
        sys::header(4);

        let px = 40;
        let py = 80;
        let pw = w - 80;
        let ph = h - 160;
        ui::panel(px, py, pw, ph, th);

        let max_chars = ((pw - 32) / 16) as usize;
        let path = &self.path[..self.path_len.min(max_chars)];
        sys::text(px + 16, py + 14, 2, th.accent, th.panel, path);

        let mut buf = [0u8; 12];
        let count = ui::fmt_u32(self.count as u32, &mut buf);
        let cx = px + pw - 16 - count.len() as i32 * 16;
        sys::text(cx, py + 14, 2, th.dim, th.panel, count);

        sys::fill_rect(px + 12, py + 46, (pw - 24) as u32, 2, th.dim);

        let rows = self.rows();
        let list_y = py + 58;
        if self.count == 0 {
            sys::text(px + 24, list_y + 8, 2, th.dim, th.panel, b"Empty directory");
        }

        for row in 0..rows {
            let index = self.top + row;
            if index >= self.count {
                break;
            }
            let entry = &self.entries[index];
            let y = list_y + row as i32 * ROW_H;
            let selected = index == self.selected;
            let bg = if selected { th.accent } else { th.panel };

            if selected {
                sys::fill_rect(
                    px + 10,
                    y - 2,
                    (pw - 20) as u32,
                    ROW_H as u32 - 2,
                    th.accent,
                );
            }

            let fg = if selected {
                th.bg
            } else if entry.is_dir {
                th.accent
            } else {
                th.fg
            };

            let mut name = [0u8; sys::NAME_MAX + 1];
            let n = entry.len as usize;
            name[..n].copy_from_slice(&entry.name[..n]);
            let mut n = n;
            if entry.is_dir {
                name[n] = b'/';
                n += 1;
            }
            let shown = &name[..n.min(max_chars)];
            sys::text(px + 20, y, 2, fg, bg, shown);

            if !entry.is_dir {
                let mut size_buf = [0u8; 12];
                let size = ui::fmt_u32(entry.size, &mut size_buf);
                let sx = px + pw - 20 - size.len() as i32 * 16;
                let size_fg = if selected { th.bg } else { th.dim };
                sys::text(sx, y, 2, size_fg, bg, size);
            }
        }

        ui::hint(
            w,
            h,
            th,
            b"Up/Down Select   Enter Open   Backspace Up   Esc Exit",
        );
    }

    fn draw_view(&self) {
        let w = self.info.fb_width as i32;
        let h = self.info.fb_height as i32;
        let th = self.th;

        sys::fill_rect(0, 0, w as u32, h as u32, th.bg);
        sys::header(4);

        let px = 40;
        let py = 80;
        let pw = w - 80;
        let ph = h - 160;
        ui::panel(px, py, pw, ph, th);

        let max_chars = ((pw - 40) / 16) as usize;
        let name = &self.view_name[..self.view_len.min(max_chars / 2)];
        sys::text(px + 16, py + 14, 2, th.accent, th.panel, name);

        let mut buf = [0u8; 12];
        let size = ui::fmt_u32(self.view_size.min(u32::MAX as u64) as u32, &mut buf);
        let sx = px + pw - 16 - size.len() as i32 * 16;
        sys::text(sx, py + 14, 2, th.dim, th.panel, size);

        sys::fill_rect(px + 12, py + 46, (pw - 24) as u32, 2, th.dim);

        if self.content_len == 0 {
            sys::text(px + 24, py + 70, 2, th.dim, th.panel, b"(empty file)");
        } else {
            let rows = self.view_rows();
            let mut line = 0usize;
            let mut start = 0usize;
            let mut drawn = 0usize;
            for i in 0..=self.content_len {
                if i < self.content_len && self.content[i] != b'\n' {
                    continue;
                }
                if line >= self.scroll && drawn < rows {
                    let mut end = i;
                    if end > start && self.content[end - 1] == b'\r' {
                        end -= 1;
                    }
                    let take = (end - start).min(max_chars);
                    let y = py + 64 + drawn as i32 * VIEW_ROW_H;
                    sys::text(
                        px + 20,
                        y,
                        2,
                        th.fg,
                        th.panel,
                        &self.content[start..start + take],
                    );
                    drawn += 1;
                }
                line += 1;
                start = i + 1;
                if drawn >= rows {
                    break;
                }
            }
        }

        ui::hint(w, h, th, b"Up/Down Scroll   Left/Right Page   Esc Back");
    }
}

fn entry_less(a: &Entry, b: &Entry) -> bool {
    if a.is_dir != b.is_dir {
        return a.is_dir;
    }
    let an = &a.name[..a.len as usize];
    let bn = &b.name[..b.len as usize];
    let n = an.len().min(bn.len());
    for i in 0..n {
        let ac = an[i].to_ascii_lowercase();
        let bc = bn[i].to_ascii_lowercase();
        if ac != bc {
            return ac < bc;
        }
    }
    an.len() < bn.len()
}

static mut APP: App = App::EMPTY;

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let app = unsafe { &mut *addr_of_mut!(APP) };
    app.init();
    sys::cursor(false);
    app.draw();

    let mut keys = [0u8; 8];
    loop {
        let n = sys::read(sys::STDIN, &mut keys);
        if n == u64::MAX {
            continue;
        }
        for &key in &keys[..(n as usize).min(keys.len())] {
            if app.handle(key) {
                exit_to_shell();
            }
        }
        app.draw();
    }
}

fn exit_to_shell() -> ! {
    sys::header(0);
    sys::clear();
    sys::exit(0);
}
