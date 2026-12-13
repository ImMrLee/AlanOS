//! osconf：Settings 应用。
//!
//! 主页是三个图标方框：System / Display / Power，Enter 进入对应页面。
//! Esc 返回主页，Ctrl+C 退出。

#![no_std]
#![no_main]

use user::sys;

const THEME_NAMES: [&str; 4] = ["Teal", "Amber", "Blue", "Mono"];
const BLINK_TICKS: [u64; 4] = [25, 50, 100, 200];
const BLINK_LABELS: [&str; 4] = ["0.5 s", "1.0 s", "2.0 s", "4.0 s"];
const FONT_SCALES: [u64; 3] = [2, 3, 4];
const FONT_LABELS: [&str; 3] = ["2x", "3x", "4x"];

/// 16x16 圆圈 + 字母 i
const ICON_INFO: [u8; 32] = [
    0x00, 0x00, 0x07, 0xe0, 0x1f, 0xf8, 0x38, 0x1c, 0x31, 0x8c, 0x60, 0x06, 0x60, 0x06, 0x61,
    0x86, 0x61, 0x86, 0x61, 0x86, 0x61, 0x86, 0x31, 0x8c, 0x38, 0x1c, 0x1f, 0xf8, 0x07, 0xe0,
    0x00, 0x00,
];

/// 16x16 电源符号
const ICON_POWER: [u8; 32] = [
    0x00, 0x00, 0x01, 0x80, 0x01, 0x80, 0x09, 0x90, 0x19, 0x98, 0x39, 0x9c, 0x31, 0x8c, 0x61,
    0x86, 0x60, 0x06, 0x60, 0x06, 0x60, 0x06, 0x30, 0x0c, 0x30, 0x0c, 0x18, 0x18, 0x0f, 0xf0,
    0x07, 0xe0,
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    System,
    Display,
    Power,
}

#[derive(Clone, Copy)]
enum Icon {
    Info,
    Screen,
    Power,
}

const TILES: [(&str, Icon); 3] = [
    ("System", Icon::Info),
    ("Display", Icon::Screen),
    ("Power", Icon::Power),
];

struct App {
    info: sys::SysInfo,
    th: sys::Theme,
    theme_idx: usize,
    blink_idx: usize,
    scale_idx: usize,
    tz: i32,
    tz_text: [u8; 8],
    tz_len: usize,
    page: Page,
    home_sel: usize,
    page_sel: usize,
    confirm: Option<u8>, // 0 = reboot, 1 = poweroff
    yes: bool,
}

impl App {
    fn new() -> App {
        let mut info = sys::SysInfo::ZERO;
        sys::sysinfo(&mut info);

        let mut th = sys::Theme::ZERO;
        let theme_idx = match sys::theme_get(&mut th) {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            _ => 0,
        };

        let blink_idx = match sys::blink_get() {
            25 => 0,
            50 => 1,
            100 => 2,
            200 => 3,
            _ => 1,
        };

        let scale_idx = match info.console_scale {
            2 => 0,
            3 => 1,
            4 => 2,
            _ => 0,
        };

        let tz = sys::tz_get();
        let mut app = App {
            info,
            th,
            theme_idx,
            blink_idx,
            scale_idx,
            tz,
            tz_text: [0; 8],
            tz_len: 0,
            page: Page::Home,
            home_sel: 0,
            page_sel: 0,
            confirm: None,
            yes: true,
        };
        app.update_tz_text();
        app
    }

    fn update_tz_text(&mut self) {
        let mut b = [0u8; 8];
        b[0] = b'U';
        b[1] = b'T';
        b[2] = b'C';
        let mut i = 3;
        b[i] = if self.tz >= 0 { b'+' } else { b'-' };
        i += 1;
        let v = self.tz.abs();
        if v >= 10 {
            b[i] = b'0' + (v / 10) as u8;
            i += 1;
        }
        b[i] = b'0' + (v % 10) as u8;
        i += 1;
        self.tz_text = b;
        self.tz_len = i;
    }

    fn tz_label(&self) -> &[u8] {
        &self.tz_text[..self.tz_len]
    }

    fn set_tz(&mut self, dir: i32) {
        let h = (self.tz + dir).clamp(-12, 14);
        if h == self.tz {
            return;
        }
        self.tz = h;
        sys::tz_set(h);
        self.update_tz_text();
        self.draw();
    }

    fn version(&self) -> &[u8] {
        let mut n = 0;
        while n < self.info.version.len() && self.info.version[n] != 0 {
            n += 1;
        }
        &self.info.version[..n]
    }

    fn pixel_format(&self) -> &'static [u8] {
        match self.info.pixel_format {
            0 => b"RGBX",
            1 => b"BGRX",
            2 => b"BITMASK",
            _ => b"?",
        }
    }

    fn item_count(&self) -> usize {
        match self.page {
            Page::Display => 3,
            Page::Power => 2,
            Page::System => 3,
            Page::Home => 3,
        }
    }

    fn page_title(&self) -> &'static [u8] {
        match self.page {
            Page::Home => b"",
            Page::System => b"System",
            Page::Display => b"Display",
            Page::Power => b"Power",
        }
    }

    fn item_label(&self, i: usize) -> &'static [u8] {
        match self.page {
            Page::System => [
                b"Version".as_slice(),
                b"Pixel format".as_slice(),
                b"UTC offset".as_slice(),
            ][i],
            Page::Display => [b"Theme".as_slice(), b"Cursor blink".as_slice(), b"Console font".as_slice()][i],
            Page::Power => [b"Reboot".as_slice(), b"Power off".as_slice()][i],
            Page::Home => b"",
        }
    }

    fn item_is_adjustable(&self, i: usize) -> bool {
        match self.page {
            Page::System => i == 2,
            Page::Display => true,
            _ => false,
        }
    }

    fn item_value(&self, i: usize) -> &[u8] {
        match self.page {
            Page::System => [self.version(), self.pixel_format(), self.tz_label()][i],
            Page::Display => [
                THEME_NAMES[self.theme_idx].as_bytes(),
                BLINK_LABELS[self.blink_idx].as_bytes(),
                FONT_LABELS[self.scale_idx].as_bytes(),
            ][i],
            _ => b"",
        }
    }

    fn apply_theme(&mut self, dir: i32) {
        self.theme_idx = step(self.theme_idx, THEME_NAMES.len(), dir);
        sys::theme_set(self.theme_idx as u64);
        let mut th = sys::Theme::ZERO;
        sys::theme_get(&mut th);
        self.th = th;
        self.draw();
    }

    fn apply_blink(&mut self, dir: i32) {
        self.blink_idx = step(self.blink_idx, BLINK_TICKS.len(), dir);
        sys::blink_set(BLINK_TICKS[self.blink_idx]);
        self.draw();
    }

    fn apply_font(&mut self, dir: i32) {
        self.scale_idx = step(self.scale_idx, FONT_SCALES.len(), dir);
        // 会清屏并重画标题栏，随后重画 Settings 页面
        sys::console_scale_set(FONT_SCALES[self.scale_idx]);
        let mut info = sys::SysInfo::ZERO;
        sys::sysinfo(&mut info);
        self.info = info;
        self.draw();
    }

    fn change(&mut self, dir: i32) {
        match self.page {
            Page::System => {
                if self.page_sel == 2 {
                    self.set_tz(dir);
                }
            }
            Page::Display => match self.page_sel {
                0 => self.apply_theme(dir),
                1 => self.apply_blink(dir),
                2 => self.apply_font(dir),
                _ => {}
            },
            _ => {}
        }
    }

    fn activate(&mut self) {
        match self.page {
            Page::Home => {
                self.page = match self.home_sel {
                    0 => Page::System,
                    1 => Page::Display,
                    _ => Page::Power,
                };
                self.page_sel = 0;
                self.draw();
            }
            Page::Display => self.change(1),
            Page::Power => {
                self.confirm = Some(self.page_sel as u8);
                self.yes = true;
                self.draw();
            }
            Page::System => {}
        }
    }

    fn draw(&self) {
        let w = self.info.fb_width as i32;
        let h = self.info.fb_height as i32;

        sys::fill_rect(0, 0, w as u32, h as u32, self.th.bg);
        sys::header(1);

        if self.page == Page::Home {
            self.draw_home(w, h);
        } else {
            self.draw_page(w, h);
        }

        if self.confirm.is_some() {
            self.draw_confirm(w, h);
        }
    }

    fn draw_home(&self, w: i32, h: i32) {
        let tile_w = 230;
        let tile_h = 190;
        let gap = 50;
        let total = tile_w * 3 + gap * 2;
        let x0 = (w - total) / 2;
        let y0 = (h - tile_h - 70) / 2 + 10;

        for (i, (name, icon)) in TILES.iter().enumerate() {
            let bx = x0 + i as i32 * (tile_w + gap);
            let selected = i == self.home_sel;
            let border = if selected { 5 } else { 2 };
            let border_color = if selected { self.th.accent } else { self.th.dim };

            sys::fill_rect(bx, y0, tile_w as u32, tile_h as u32, border_color);
            sys::fill_rect(
                bx + border,
                y0 + border,
                (tile_w - border * 2) as u32,
                (tile_h - border * 2) as u32,
                self.th.panel,
            );

            let fg = if selected { self.th.accent } else { self.th.fg };
            let ix = bx + (tile_w - 96) / 2;
            let iy = y0 + (tile_h - 96) / 2;
            self.draw_icon(*icon, ix, iy, fg, self.th.panel);

            let label = name.as_bytes();
            let lw = label.len() as i32 * 24;
            sys::text(
                bx + (tile_w - lw) / 2,
                y0 + tile_h + 22,
                3,
                fg,
                self.th.bg,
                label,
            );
        }

        self.draw_hint(
            w,
            h,
            b"Left/Right Select    Enter Open    Esc/Ctrl+C Exit",
        );
    }

    fn draw_icon(&self, icon: Icon, x: i32, y: i32, fg: u32, bg: u32) {
        match icon {
            Icon::Info => sys::bitmap(x, y, 16, 16, 6, fg, bg, &ICON_INFO),
            Icon::Power => sys::bitmap(x, y, 16, 16, 6, fg, bg, &ICON_POWER),
            Icon::Screen => {
                let y = y + 9;
                sys::fill_rect(x, y, 96, 64, fg);
                sys::fill_rect(x + 5, y + 5, 86, 54, bg);
                sys::fill_rect(x + 38, y + 64, 20, 8, fg);
                sys::fill_rect(x + 26, y + 72, 44, 6, fg);
            }
        }
    }

    fn draw_page(&self, w: i32, h: i32) {
        let px = 120;
        let py = 100;
        let pw = w - 240;
        let ph = h - 220;

        sys::fill_rect(px, py, pw as u32, ph as u32, self.th.accent);
        sys::fill_rect(
            px + 3,
            py + 3,
            (pw - 6) as u32,
            (ph - 6) as u32,
            self.th.panel,
        );

        let title = self.page_title();
        sys::text(px + 32, py + 24, 3, self.th.accent, self.th.panel, title);

        let start = py + 100;
        for i in 0..self.item_count() {
            let y = start + i as i32 * 46;
            let selected = i == self.page_sel;
            let (fg, bg) = if selected {
                (self.th.bg, self.th.accent)
            } else {
                (self.th.fg, self.th.panel)
            };
            if selected {
                sys::fill_rect(px + 20, y - 5, (pw - 40) as u32, 42, self.th.accent);
            }
            sys::text(px + 56, y, 2, fg, bg, self.item_label(i));

            let val = self.item_value(i);
            if !val.is_empty() {
                let vx = px + pw / 2;
                sys::text(vx, y, 2, fg, bg, val);
                if self.item_is_adjustable(i) {
                    let arrow = if selected { self.th.bg } else { self.th.dim };
                    self.draw_arrow(vx - 44, y + 4, true, arrow);
                    self.draw_arrow(vx + val.len() as i32 * 16 + 16, y + 4, false, arrow);
                }
            }
        }

        let hint: &[u8] = match self.page {
            Page::System => b"Up/Down Select    Left/Right Change    Esc Back",
            Page::Display => b"Up/Down Select    Left/Right Change    Enter Apply    Esc Back",
            Page::Power => b"Up/Down Select    Enter Confirm    Esc Back",
            Page::Home => b"",
        };
        self.draw_hint(w, h, hint);
    }

    fn draw_arrow(&self, x: i32, y: i32, left: bool, color: u32) {
        if left {
            sys::fill_rect(x, y + 9, 4, 6, color);
            sys::fill_rect(x + 4, y + 6, 4, 12, color);
            sys::fill_rect(x + 8, y + 3, 4, 18, color);
            sys::fill_rect(x + 12, y, 4, 24, color);
            sys::fill_rect(x + 16, y + 9, 12, 6, color);
        } else {
            sys::fill_rect(x, y + 9, 12, 6, color);
            sys::fill_rect(x + 12, y, 4, 24, color);
            sys::fill_rect(x + 16, y + 3, 4, 18, color);
            sys::fill_rect(x + 20, y + 6, 4, 12, color);
            sys::fill_rect(x + 24, y + 9, 4, 6, color);
        }
    }

    fn draw_hint(&self, w: i32, h: i32, hint: &[u8]) {
        let hw = hint.len() as i32 * 16;
        sys::text(
            (w - hw) / 2,
            h - 46,
            2,
            self.th.dim,
            self.th.bg,
            hint,
        );
    }

    fn draw_confirm(&self, w: i32, h: i32) {
        let mw = 520;
        let mh = 230;
        let mx = (w - mw) / 2;
        let my = (h - mh) / 2;

        sys::fill_rect(mx, my, mw as u32, mh as u32, self.th.accent);
        sys::fill_rect(
            mx + 3,
            my + 3,
            (mw - 6) as u32,
            (mh - 6) as u32,
            self.th.panel,
        );

        let title: &[u8] = if self.confirm == Some(0) {
            b"Reboot now?"
        } else {
            b"Power off now?"
        };
        sys::text(mx + 32, my + 30, 2, self.th.fg, self.th.panel, title);

        self.draw_button(mx + 80, my + 120, 140, 48, b"Yes", self.yes);
        self.draw_button(mx + 300, my + 120, 140, 48, b"No", !self.yes);

        sys::text(
            mx + 32,
            my + 190,
            1,
            self.th.dim,
            self.th.panel,
            b"Left/Right choose   Enter confirm   Esc cancel",
        );
    }

    fn draw_button(&self, x: i32, y: i32, w: i32, h: i32, label: &[u8], selected: bool) {
        let (fg, bg) = if selected {
            (self.th.bg, self.th.accent)
        } else {
            (self.th.fg, self.th.panel)
        };
        sys::fill_rect(
            x,
            y,
            w as u32,
            h as u32,
            if selected { self.th.accent } else { self.th.dim },
        );
        sys::fill_rect(x + 2, y + 2, (w - 4) as u32, (h - 4) as u32, bg);
        let tw = label.len() as i32 * 16;
        sys::text(x + (w - tw) / 2, y + 8, 2, fg, bg, label);
    }
}

fn step(index: usize, len: usize, dir: i32) -> usize {
    let len = len as i32;
    (((index as i32 + dir) % len + len) % len) as usize
}

#[unsafe(no_mangle)]
#[unsafe(link_section = ".text.entry")]
pub extern "C" fn _start() -> ! {
    let mut app = App::new();
    sys::cursor(false);
    app.draw();

    let mut keys = [0u8; 8];
    loop {
        let n = sys::read(sys::STDIN, &mut keys);
        if n == u64::MAX {
            continue;
        }
        for &c in &keys[..(n as usize).min(keys.len())] {
            if let Some(kind) = app.confirm {
                match c {
                    0x03 | 0x1b => {
                        app.confirm = None;
                        app.draw();
                    }
                    0x80 | 0x81 => {
                        app.yes = !app.yes;
                        app.draw();
                    }
                    b'y' | b'Y' => {
                        if kind == 0 {
                            sys::reboot();
                        } else {
                            sys::poweroff();
                        }
                    }
                    b'n' | b'N' => {
                        app.confirm = None;
                        app.draw();
                    }
                    b'\n' => {
                        if app.yes {
                            if kind == 0 {
                                sys::reboot();
                            } else {
                                sys::poweroff();
                            }
                        } else {
                            app.confirm = None;
                            app.draw();
                        }
                    }
                    _ => {}
                }
                continue;
            }

            match app.page {
                Page::Home => match c {
                    0x03 => exit_to_shell(),
                    0x1b => exit_to_shell(),
                    0x80 | 0x82 => {
                        app.home_sel = step(app.home_sel, 3, -1);
                        app.draw();
                    }
                    0x81 | 0x83 => {
                        app.home_sel = step(app.home_sel, 3, 1);
                        app.draw();
                    }
                    b'\n' => app.activate(),
                    _ => {}
                },
                Page::System | Page::Display | Page::Power => match c {
                    0x03 => exit_to_shell(),
                    0x1b => {
                        app.page = Page::Home;
                        app.draw();
                    }
                    0x82 => {
                        app.page_sel = step(app.page_sel, app.item_count(), -1);
                        app.draw();
                    }
                    0x83 => {
                        app.page_sel = step(app.page_sel, app.item_count(), 1);
                        app.draw();
                    }
                    0x80 => app.change(-1),
                    0x81 => app.change(1),
                    b'\n' => app.activate(),
                    _ => {}
                },
            }
        }
    }
}

fn exit_to_shell() -> ! {
    sys::header(0);
    sys::clear();
    sys::exit(0);
}
