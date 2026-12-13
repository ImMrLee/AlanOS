//! games：游戏启动器，包含 2048、Snake 和 Minesweeper。

#![no_std]
#![no_main]

use user::sys;

const ICON_MINE: [u8; 32] = [
    0x00, 0x00, 0x01, 0x80, 0x01, 0x80, 0x11, 0x88, 0x1b, 0xd8, 0x0f, 0xf0, 0x0f, 0xf0, 0x0f,
    0xf0, 0x7f, 0xfe, 0x0f, 0xf0, 0x0f, 0xf0, 0x0f, 0xf0, 0x1b, 0xd8, 0x11, 0x88, 0x01, 0x80,
    0x01, 0x80,
];

const SNAKE_SPEEDS: [&str; 3] = ["Slow", "Normal", "Fast"];
const SNAKE_TICKS: [u64; 3] = [25, 12, 8];
const SNAKE_SIZES: [&str; 4] = ["16 x 16", "20 x 20", "24 x 24", "30 x 30"];
const SNAKE_GRID: [usize; 4] = [16, 20, 24, 30];

const SIZE_2048: [&str; 7] = ["4 x 4", "5 x 5", "6 x 6", "7 x 7", "8 x 8", "9 x 9", "10 x 10"];

const MINES_DIFFS: [&str; 3] = ["Beginner", "Intermediate", "Expert"];
const MINES_DETAIL: [&str; 3] = ["9 x 9 / 10 mines", "16 x 16 / 40 mines", "30 x 16 / 99 mines"];
const MINES_W: [usize; 3] = [9, 16, 30];
const MINES_H: [usize; 3] = [9, 16, 16];
const MINES_N: [usize; 3] = [10, 40, 99];

#[derive(Clone, Copy)]
enum Icon {
    Snake,
    Num,
    Mine,
}

const GAMES: [(&str, Icon); 3] = [
    ("Snake", Icon::Snake),
    ("2048", Icon::Num),
    ("Mines", Icon::Mine),
];

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Home,
    Config(usize),
    PlaySnake,
    Play2048,
    PlayMines,
}

#[derive(Clone, Copy)]
struct Config {
    snake_speed: usize,
    snake_size: usize,
    size_2048: usize,
    mines_diff: usize,
}

impl Config {
    const fn new() -> Config {
        Config {
            snake_speed: 1,
            snake_size: 1,
            size_2048: 0,
            mines_diff: 0,
        }
    }
}

struct App {
    info: sys::SysInfo,
    th: sys::Theme,
    page: Page,
    sel: usize,
    cfg_sel: usize,
    cfg: Config,
    rng: u32,

    // 2048
    board: [u32; 100],
    n: usize,
    score: u32,
    over: bool,

    // Snake
    snake: [u16; 900],
    snake_len: usize,
    snake_n: usize,
    snake_dir: u8,
    snake_next: u8,
    snake_food: u16,
    snake_score: u32,
    snake_over: bool,
    snake_paused: bool,
    snake_last: u64,

    // Mines
    mine_w: usize,
    mine_h: usize,
    mine_count: usize,
    mines: [bool; 480],
    revealed: [bool; 480],
    flagged: [bool; 480],
    mine_cursor: usize,
    mine_started: bool,
    mine_over: bool,
    mine_win: bool,
}

impl App {
    fn new() -> App {
        let mut info = sys::SysInfo::ZERO;
        sys::sysinfo(&mut info);
        let mut th = sys::Theme::ZERO;
        sys::theme_get(&mut th);
        App {
            info,
            th,
            page: Page::Home,
            sel: 0,
            cfg_sel: 0,
            cfg: Config::new(),
            rng: info.ticks as u32 ^ 0x9E37_79B9,
            board: [0; 100],
            n: 4,
            score: 0,
            over: false,
            snake: [0; 900],
            snake_len: 0,
            snake_n: 16,
            snake_dir: 1,
            snake_next: 1,
            snake_food: 0,
            snake_score: 0,
            snake_over: false,
            snake_paused: false,
            snake_last: 0,
            mine_w: 9,
            mine_h: 9,
            mine_count: 10,
            mines: [false; 480],
            revealed: [false; 480],
            flagged: [false; 480],
            mine_cursor: 0,
            mine_started: false,
            mine_over: false,
            mine_win: false,
        }
    }

    fn draw(&self) {
        let w = self.info.fb_width as i32;
        let h = self.info.fb_height as i32;
        sys::fill_rect(0, 0, w as u32, h as u32, self.th.bg);
        sys::header(3);
        match self.page {
            Page::Home => self.draw_home(w, h),
            Page::Config(g) => self.draw_config(w, h, g),
            Page::PlaySnake => self.draw_snake_full(w, h),
            Page::Play2048 => self.draw_2048(w, h),
            Page::PlayMines => self.draw_mines(w, h),
        }
    }

    // ---------------- 主页 ----------------

    fn draw_home(&self, w: i32, h: i32) {
        let tile_w = 230;
        let tile_h = 190;
        let gap = 50;
        let total = tile_w * 3 + gap * 2;
        let x0 = (w - total) / 2;
        let y0 = (h - tile_h - 90) / 2 + 10;

        for (i, (name, icon)) in GAMES.iter().enumerate() {
            let bx = x0 + i as i32 * (tile_w + gap);
            let selected = i == self.sel;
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
            self.draw_icon(*icon, ix, iy, fg);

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

        self.hint(
            w,
            h,
            b"Left/Right Select    Enter Open    C Configure    Esc Exit",
        );
    }

    fn draw_icon(&self, icon: Icon, x: i32, y: i32, fg: u32) {
        match icon {
            Icon::Snake => self.draw_snake_icon(x, y, fg),
            Icon::Num => self.draw_2048_icon(x, y, fg),
            Icon::Mine => sys::bitmap(x, y, 16, 16, 6, fg, self.th.panel, &ICON_MINE),
        }
    }

    fn draw_snake_icon(&self, x: i32, y: i32, fg: u32) {
        let ox = x + 25;
        let oy = y + 9;
        let cells = [
            (0, 0),
            (1, 0),
            (2, 0),
            (2, 1),
            (2, 2),
            (1, 2),
            (0, 2),
            (0, 3),
            (0, 4),
        ];
        for (cx, cy) in cells {
            sys::fill_rect(ox + cx * 16, oy + cy * 16, 14, 14, fg);
        }
        sys::fill_rect(ox + 2 * 16 + 9, oy + 4, 4, 4, self.th.panel);
        sys::fill_rect(ox + 3 * 16 + 2, oy + 16 + 4, 10, 10, self.th.error);
    }

    fn draw_2048_icon(&self, x: i32, y: i32, fg: u32) {
        sys::fill_rect(x, y + 12, 96, 72, fg);
        sys::fill_rect(x + 4, y + 16, 88, 64, self.th.panel);
        let text = b"2048";
        let tw = text.len() as i32 * 16;
        sys::text(x + (96 - tw) / 2, y + 32, 2, fg, self.th.panel, text);
    }

    fn hint(&self, w: i32, h: i32, text: &[u8]) {
        let tw = text.len() as i32 * 16;
        sys::text((w - tw) / 2, h - 46, 2, self.th.dim, self.th.bg, text);
    }

    // ---------------- 配置页 ----------------

    fn config_rows(&self, game: usize) -> usize {
        match game {
            0 => 2,
            _ => 1,
        }
    }

    fn config_label(&self, game: usize, i: usize) -> &'static [u8] {
        match game {
            0 => [b"Speed".as_slice(), b"Scene size".as_slice()][i],
            1 => b"Board size",
            _ => b"Difficulty",
        }
    }

    fn config_value(&self, game: usize, i: usize) -> &[u8] {
        match game {
            0 => [
                SNAKE_SPEEDS[self.cfg.snake_speed].as_bytes(),
                SNAKE_SIZES[self.cfg.snake_size].as_bytes(),
            ][i],
            1 => SIZE_2048[self.cfg.size_2048].as_bytes(),
            _ => MINES_DIFFS[self.cfg.mines_diff].as_bytes(),
        }
    }

    fn config_extra(&self, game: usize) -> &'static [u8] {
        if game == 2 {
            MINES_DETAIL[self.cfg.mines_diff].as_bytes()
        } else {
            b""
        }
    }

    fn config_change(&mut self, game: usize, dir: i32) {
        match game {
            0 => match self.cfg_sel {
                0 => {
                    self.cfg.snake_speed =
                        step(self.cfg.snake_speed, SNAKE_SPEEDS.len(), dir)
                }
                1 => self.cfg.snake_size = step(self.cfg.snake_size, SNAKE_SIZES.len(), dir),
                _ => {}
            },
            1 => self.cfg.size_2048 = step(self.cfg.size_2048, SIZE_2048.len(), dir),
            _ => self.cfg.mines_diff = step(self.cfg.mines_diff, MINES_DIFFS.len(), dir),
        }
        self.draw();
    }

    fn draw_config(&self, w: i32, h: i32, game: usize) {
        let px = 160;
        let py = 110;
        let pw = w - 320;
        let ph = h - 240;

        sys::fill_rect(px, py, pw as u32, ph as u32, self.th.accent);
        sys::fill_rect(
            px + 3,
            py + 3,
            (pw - 6) as u32,
            (ph - 6) as u32,
            self.th.panel,
        );

        let title: &[u8] = match game {
            0 => b"Snake Settings",
            1 => b"2048 Settings",
            _ => b"Mines Settings",
        };
        sys::text(px + 32, py + 24, 3, self.th.accent, self.th.panel, title);

        let start = py + 110;
        for i in 0..self.config_rows(game) {
            let y = start + i as i32 * 52;
            let selected = i == self.cfg_sel;
            let (fg, bg) = if selected {
                (self.th.bg, self.th.accent)
            } else {
                (self.th.fg, self.th.panel)
            };
            if selected {
                sys::fill_rect(px + 20, y - 5, (pw - 40) as u32, 46, self.th.accent);
            }
            sys::text(px + 56, y, 2, fg, bg, self.config_label(game, i));

            let val = self.config_value(game, i);
            let vx = px + pw / 2;
            sys::text(vx, y, 2, fg, bg, val);
            let arrow = if selected { self.th.bg } else { self.th.dim };
            self.draw_arrow(vx - 44, y + 4, true, arrow);
            self.draw_arrow(vx + val.len() as i32 * 16 + 16, y + 4, false, arrow);
        }

        let extra = self.config_extra(game);
        if !extra.is_empty() {
            sys::text(px + 56, start + 70, 1, self.th.dim, self.th.panel, extra);
        }

        self.hint(
            w,
            h,
            b"Up/Down Select   Left/Right Change   Enter Start   Esc Back",
        );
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

    // ---------------- 2048 ----------------

    fn start_2048(&mut self) {
        let mut info = sys::SysInfo::ZERO;
        sys::sysinfo(&mut info);
        self.info = info;
        self.n = self.cfg.size_2048 + 4;
        self.board = [0; 100];
        self.score = 0;
        self.over = false;
        self.rng = self.rng.rotate_left(7) ^ info.ticks as u32 ^ 0x9E37_79B9;
        self.spawn();
        self.spawn();
    }

    fn spawn(&mut self) {
        let mut empty = [0usize; 100];
        let mut count = 0;
        for i in 0..self.n * self.n {
            if self.board[i] == 0 {
                empty[count] = i;
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let idx = empty[(self.rng as usize) % count];
        self.board[idx] = if (self.rng >> 16) % 10 == 0 { 4 } else { 2 };
    }

    fn can_move(&self) -> bool {
        let n = self.n;
        for i in 0..n * n {
            if self.board[i] == 0 {
                return true;
            }
        }
        for r in 0..n {
            for c in 0..n {
                let v = self.board[r * n + c];
                if c + 1 < n && self.board[r * n + c + 1] == v {
                    return true;
                }
                if r + 1 < n && self.board[(r + 1) * n + c] == v {
                    return true;
                }
            }
        }
        false
    }

    fn do_move(&mut self, dir: u8) {
        if self.over {
            return;
        }
        let n = self.n;
        let mut moved = false;
        let mut gained = 0;

        for r in 0..n {
            let mut line = [0u32; 10];
            for i in 0..n {
                let idx = match dir {
                    0 => r * n + i,
                    1 => r * n + (n - 1 - i),
                    2 => i * n + r,
                    _ => (n - 1 - i) * n + r,
                };
                line[i] = self.board[idx];
            }
            let (changed, score) = slide_line(&mut line, n);
            if changed {
                moved = true;
                gained += score;
                for i in 0..n {
                    let idx = match dir {
                        0 => r * n + i,
                        1 => r * n + (n - 1 - i),
                        2 => i * n + r,
                        _ => (n - 1 - i) * n + r,
                    };
                    self.board[idx] = line[i];
                }
            }
        }

        if moved {
            self.score += gained;
            self.spawn();
            if !self.can_move() {
                self.over = true;
            }
            self.draw();
        }
    }

    fn draw_2048(&self, w: i32, h: i32) {
        let n = self.n;
        sys::text(60, 58, 3, self.th.accent, self.th.bg, b"2048");
        sys::text(
            60,
            96,
            1,
            self.th.dim,
            self.th.bg,
            SIZE_2048[self.cfg.size_2048].as_bytes(),
        );

        self.draw_score(w, self.score);

        let avail_w = w - 160;
        let avail_h = h - 300;
        let cell = (avail_w.min(avail_h) / n as i32).max(28);
        let side = cell * n as i32;
        let bx = (w - side) / 2;
        let by = 120;

        sys::fill_rect(bx - 6, by - 6, (side + 12) as u32, (side + 12) as u32, self.th.accent);
        sys::fill_rect(bx, by, side as u32, side as u32, self.th.panel);

        for r in 0..n {
            for c in 0..n {
                let v = self.board[r * n + c];
                let x = bx + c as i32 * cell;
                let y = by + r as i32 * cell;
                let inner = cell - 6;
                let color = if v == 0 { self.th.bg } else { tile_color(v) };
                sys::fill_rect(x + 3, y + 3, inner as u32, inner as u32, color);

                if v != 0 {
                    let mut buf = [0u8; 12];
                    let digits = format_u32(v, &mut buf);
                    let mut sc = 4;
                    while sc > 1
                        && (digits.len() as i32 * 8 * sc > inner - 8 || 16 * sc > inner - 8)
                    {
                        sc -= 1;
                    }
                    let tw = digits.len() as i32 * 8 * sc;
                    let tht = 16 * sc;
                    sys::text(
                        x + (cell - tw) / 2,
                        y + (cell - tht) / 2,
                        sc as u32,
                        tile_text(v),
                        color,
                        digits,
                    );
                }
            }
        }

        self.hint(w, h, b"Arrows/WASD Move    R Restart    Esc Back");

        if self.over {
            self.draw_overlay(w, h, b"Game Over", Some(self.score), b"Enter Restart    Esc Back");
        }
    }

    fn draw_score(&self, w: i32, score: u32) {
        let mut buf = [0u8; 32];
        let mut ln = 0;
        for &b in b"Score " {
            buf[ln] = b;
            ln += 1;
        }
        let mut sb = [0u8; 12];
        for &b in format_u32(score, &mut sb) {
            buf[ln] = b;
            ln += 1;
        }
        let sw = ln as i32 * 16;
        sys::text(w - 60 - sw, 64, 2, self.th.fg, self.th.bg, &buf[..ln]);
    }

    fn draw_overlay(&self, w: i32, h: i32, title: &[u8], score: Option<u32>, hint: &[u8]) {
        let mw = 500;
        let mh = 220;
        let mx = (w - mw) / 2;
        let my = (h - mh) / 2;
        sys::fill_rect(mx, my, mw as u32, mh as u32, self.th.accent);
        sys::fill_rect(mx + 3, my + 3, (mw - 6) as u32, (mh - 6) as u32, self.th.panel);

        let tw = title.len() as i32 * 24;
        sys::text(mx + (mw - tw) / 2, my + 36, 3, self.th.fg, self.th.panel, title);

        if let Some(score) = score {
            let mut buf = [0u8; 24];
            let mut ln = 0;
            for &b in b"Score " {
                buf[ln] = b;
                ln += 1;
            }
            let mut sb = [0u8; 12];
            for &b in format_u32(score, &mut sb) {
                buf[ln] = b;
                ln += 1;
            }
            let sw = ln as i32 * 16;
            sys::text(mx + (mw - sw) / 2, my + 100, 2, self.th.fg, self.th.panel, &buf[..ln]);
        }

        let hw = hint.len() as i32 * 16;
        let hy = if score.is_some() { my + 160 } else { my + 120 };
        sys::text(mx + (mw - hw) / 2, hy, 2, self.th.dim, self.th.panel, hint);
    }

    // ---------------- Snake ----------------

    fn start_snake(&mut self) {
        self.snake_n = SNAKE_GRID[self.cfg.snake_size];
        let n = self.snake_n;
        self.snake_len = 4;
        self.snake_dir = 1;
        self.snake_next = 1;
        self.snake_score = 0;
        self.snake_over = false;
        self.snake_paused = false;
        self.snake_last = sys::ticks();
        self.rng = self.rng.rotate_left(7) ^ self.snake_last as u32;

        let cy = n / 2;
        let cx = n / 2 - 1;
        let head = cy * n + cx;
        for i in 0..4 {
            self.snake[i] = (head - i) as u16;
        }
        self.snake_food = self.spawn_food();
    }

    fn snake_contains(&self, idx: usize) -> bool {
        for i in 0..self.snake_len {
            if self.snake[i] as usize == idx {
                return true;
            }
        }
        false
    }

    fn spawn_food(&mut self) -> u16 {
        let total = self.snake_n * self.snake_n;
        for _ in 0..4000 {
            self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let idx = (self.rng as usize) % total;
            if !self.snake_contains(idx) {
                return idx as u16;
            }
        }
        for i in 0..total {
            if !self.snake_contains(i) {
                return i as u16;
            }
        }
        0
    }

    fn snake_geom(&self) -> (i32, i32, i32) {
        let w = self.info.fb_width as i32;
        let h = self.info.fb_height as i32;
        let n = self.snake_n as i32;
        let avail_w = w - 160;
        let avail_h = h - 300;
        let cell = (avail_w.min(avail_h) / n).max(14);
        let side = cell * n;
        ((w - side) / 2, 120, cell)
    }

    fn paint_snake_cell(&self, idx: usize, color: u32) {
        let (bx, by, cell) = self.snake_geom();
        let n = self.snake_n;
        let x = bx + (idx % n) as i32 * cell;
        let y = by + (idx / n) as i32 * cell;
        sys::fill_rect(x + 2, y + 2, (cell - 4) as u32, (cell - 4) as u32, color);
    }

    fn draw_snake_full(&self, w: i32, h: i32) {
        let (bx, by, cell) = self.snake_geom();
        let n = self.snake_n;
        let side = cell * n as i32;

        sys::text(60, 58, 3, self.th.accent, self.th.bg, b"Snake");
        sys::text(
            60,
            96,
            1,
            self.th.dim,
            self.th.bg,
            SNAKE_SIZES[self.cfg.snake_size].as_bytes(),
        );
        self.draw_score(w, self.snake_score);

        sys::fill_rect(bx - 6, by - 6, (side + 12) as u32, (side + 12) as u32, self.th.accent);
        sys::fill_rect(bx, by, side as u32, side as u32, self.th.bg);

        for i in 0..self.snake_len {
            self.paint_snake_cell(
                self.snake[i] as usize,
                if i == 0 { self.th.fg } else { self.th.accent },
            );
        }
        self.paint_snake_cell(self.snake_food as usize, self.th.error);

        self.hint(
            w,
            h,
            b"Arrows/WASD Move    P Pause    R Restart    Esc Back",
        );

        if self.snake_over {
            self.draw_overlay(
                w,
                h,
                b"Game Over",
                Some(self.snake_score),
                b"Enter Restart    Esc Back",
            );
        } else if self.snake_paused {
            self.draw_overlay(
                w,
                h,
                b"Paused",
                Some(self.snake_score),
                b"P / Enter Resume    Esc Back",
            );
        }
    }

    fn step_snake(&mut self) {
        let n = self.snake_n;
        self.snake_dir = self.snake_next;
        let old_tail = self.snake[self.snake_len - 1] as usize;
        let head = self.snake[0] as usize;
        let x = (head % n) as i32;
        let y = (head / n) as i32;

        let (nx, ny) = match self.snake_dir {
            0 => (x, y - 1),
            1 => (x + 1, y),
            2 => (x, y + 1),
            _ => (x - 1, y),
        };
        if nx < 0 || ny < 0 || nx >= n as i32 || ny >= n as i32 {
            self.snake_over = true;
            self.draw_snake_full(self.info.fb_width as i32, self.info.fb_height as i32);
            return;
        }
        let new_idx = ny as usize * n + nx as usize;
        let growing = new_idx == self.snake_food as usize;
        let limit = if growing {
            self.snake_len
        } else {
            self.snake_len.saturating_sub(1)
        };
        for i in 0..limit {
            if self.snake[i] as usize == new_idx {
                self.snake_over = true;
                self.draw_snake_full(self.info.fb_width as i32, self.info.fb_height as i32);
                return;
            }
        }

        if growing && self.snake_len < 900 {
            self.snake_len += 1;
        }
        for i in (1..self.snake_len).rev() {
            self.snake[i] = self.snake[i - 1];
        }
        self.snake[0] = new_idx as u16;

        if !growing {
            self.paint_snake_cell(old_tail, self.th.bg);
        }
        self.paint_snake_cell(head, self.th.accent);
        self.paint_snake_cell(new_idx, self.th.fg);

        if growing {
            self.snake_score += 10;
            let food = self.spawn_food();
            self.snake_food = food;
            self.paint_snake_cell(food as usize, self.th.error);
            let w = self.info.fb_width as i32;
            sys::fill_rect(w - 380, 58, 320, 40, self.th.bg);
            self.draw_score(w, self.snake_score);
        }
    }

    fn run_snake(&mut self) {
        let mut keys = [0u8; 16];
        loop {
            let n = sys::read_nb(sys::STDIN, &mut keys);
            if n != u64::MAX {
                for &c in &keys[..(n as usize).min(keys.len())] {
                    match c {
                        0x03 => exit_to_shell(),
                        0x1b => {
                            self.page = Page::Config(0);
                            self.cfg_sel = 0;
                            self.draw();
                            return;
                        }
                        0x82 | b'w' | b'W' => self.turn_snake(0),
                        0x81 | b'd' | b'D' => self.turn_snake(1),
                        0x83 | b's' | b'S' => self.turn_snake(2),
                        0x80 | b'a' | b'A' => self.turn_snake(3),
                        b'p' | b'P' => {
                            self.snake_paused = !self.snake_paused;
                            self.draw();
                        }
                        b'r' | b'R' => {
                            self.start_snake();
                            self.draw();
                        }
                        b'\n' if self.snake_over => {
                            self.start_snake();
                            self.draw();
                        }
                        b'\n' if self.snake_paused => {
                            self.snake_paused = false;
                            self.draw();
                        }
                        _ => {}
                    }
                }
            }

            if !self.snake_over && !self.snake_paused {
                let now = sys::ticks();
                if now.saturating_sub(self.snake_last) >= SNAKE_TICKS[self.cfg.snake_speed] {
                    self.snake_last = now;
                    self.step_snake();
                }
            }
            sys::sleep_ticks(1);
        }
    }

    fn turn_snake(&mut self, dir: u8) {
        if (dir + 2) % 4 != self.snake_dir {
            self.snake_next = dir;
        }
    }

    // ---------------- Mines ----------------

    fn start_mines(&mut self) {
        let d = self.cfg.mines_diff;
        self.mine_w = MINES_W[d];
        self.mine_h = MINES_H[d];
        self.mine_count = MINES_N[d];
        self.mines = [false; 480];
        self.revealed = [false; 480];
        self.flagged = [false; 480];
        self.mine_cursor = 0;
        self.mine_started = false;
        self.mine_over = false;
        self.mine_win = false;
        self.rng = self.rng.rotate_left(7) ^ sys::ticks() as u32;
    }

    fn mine_safe(&self, idx: usize, safe: usize) -> bool {
        let w = self.mine_w;
        let sx = (safe % w) as i32;
        let sy = (safe / w) as i32;
        let x = (idx % w) as i32;
        let y = (idx / w) as i32;
        (x - sx).abs() <= 1 && (y - sy).abs() <= 1
    }

    fn generate_mines(&mut self, safe: usize) {
        self.mines = [false; 480];
        let total = self.mine_w * self.mine_h;
        let mut placed = 0;
        for _ in 0..200_000 {
            if placed >= self.mine_count {
                break;
            }
            self.rng = self.rng.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let idx = (self.rng as usize) % total;
            if self.mines[idx] || self.mine_safe(idx, safe) {
                continue;
            }
            self.mines[idx] = true;
            placed += 1;
        }
        if placed < self.mine_count {
            for i in 0..total {
                if placed >= self.mine_count {
                    break;
                }
                if i != safe && !self.mines[i] {
                    self.mines[i] = true;
                    placed += 1;
                }
            }
        }
        self.mine_started = true;
    }

    fn neighbors(&self, idx: usize, out: &mut [usize; 8]) -> usize {
        let w = self.mine_w;
        let h = self.mine_h;
        let x = (idx % w) as i32;
        let y = (idx / w) as i32;
        let mut n = 0;
        for dy in -1..=1 {
            for dx in -1..=1 {
                if dx == 0 && dy == 0 {
                    continue;
                }
                let nx = x + dx;
                let ny = y + dy;
                if nx >= 0 && ny >= 0 && nx < w as i32 && ny < h as i32 {
                    out[n] = ny as usize * w + nx as usize;
                    n += 1;
                }
            }
        }
        n
    }

    fn count_adj(&self, idx: usize) -> u32 {
        let mut nb = [0usize; 8];
        let n = self.neighbors(idx, &mut nb);
        let mut count = 0;
        for i in 0..n {
            if self.mines[nb[i]] {
                count += 1;
            }
        }
        count
    }

    fn flags(&self) -> usize {
        let mut n = 0;
        for i in 0..self.mine_w * self.mine_h {
            if self.flagged[i] {
                n += 1;
            }
        }
        n
    }

    fn reveal(&mut self, idx: usize) {
        if self.mine_over || self.mine_win || self.flagged[idx] || self.revealed[idx] {
            return;
        }
        if !self.mine_started {
            self.generate_mines(idx);
        }
        if self.mines[idx] {
            self.mine_over = true;
            for i in 0..self.mine_w * self.mine_h {
                if self.mines[i] {
                    self.revealed[i] = true;
                }
            }
            self.draw();
            return;
        }

        let mut stack = [0u16; 480];
        self.revealed[idx] = true;
        stack[0] = idx as u16;
        let mut sp = 1;
        while sp > 0 {
            sp -= 1;
            let i = stack[sp] as usize;
            if self.count_adj(i) == 0 {
                let mut nb = [0usize; 8];
                let n = self.neighbors(i, &mut nb);
                for j in 0..n {
                    let v = nb[j];
                    if !self.revealed[v] && !self.flagged[v] && !self.mines[v] {
                        self.revealed[v] = true;
                        if sp < stack.len() {
                            stack[sp] = v as u16;
                            sp += 1;
                        }
                    }
                }
            }
        }

        let total = self.mine_w * self.mine_h;
        let mut won = true;
        for i in 0..total {
            if !self.mines[i] && !self.revealed[i] {
                won = false;
                break;
            }
        }
        self.mine_win = won;
        self.draw();
    }

    fn toggle_flag(&mut self, idx: usize) {
        if self.revealed[idx] || self.mine_over || self.mine_win {
            return;
        }
        self.flagged[idx] = !self.flagged[idx];
        self.draw();
    }

    fn move_mine_cursor(&mut self, dx: i32, dy: i32) {
        let w = self.mine_w as i32;
        let h = self.mine_h as i32;
        let x = ((self.mine_cursor % self.mine_w) as i32 + dx).clamp(0, w - 1);
        let y = ((self.mine_cursor / self.mine_w) as i32 + dy).clamp(0, h - 1);
        self.mine_cursor = y as usize * self.mine_w + x as usize;
        self.draw();
    }

    fn draw_mines(&self, w: i32, h: i32) {
        let bw = self.mine_w as i32;
        let bh = self.mine_h as i32;

        sys::text(60, 58, 3, self.th.accent, self.th.bg, b"Mines");
        sys::text(
            60,
            96,
            1,
            self.th.dim,
            self.th.bg,
            MINES_DETAIL[self.cfg.mines_diff].as_bytes(),
        );

        let left = self.mine_count as i32 - self.flags() as i32;
        let mut buf = [0u8; 32];
        let mut ln = 0;
        for &b in b"Mines left " {
            buf[ln] = b;
            ln += 1;
        }
        let mut sb = [0u8; 12];
        for &b in format_u32(left.max(0) as u32, &mut sb) {
            buf[ln] = b;
            ln += 1;
        }
        let sw = ln as i32 * 16;
        sys::text(w - 60 - sw, 64, 2, self.th.fg, self.th.bg, &buf[..ln]);

        let avail_w = w - 120;
        let avail_h = h - 300;
        let cell = (avail_w / bw).min(avail_h / bh).max(14);
        let side_w = cell * bw;
        let side_h = cell * bh;
        let bx = (w - side_w) / 2;
        let by = 120;

        sys::fill_rect(bx - 6, by - 6, (side_w + 12) as u32, (side_h + 12) as u32, self.th.accent);
        sys::fill_rect(bx, by, side_w as u32, side_h as u32, self.th.bg);

        for r in 0..self.mine_h {
            for c in 0..self.mine_w {
                let i = r * self.mine_w + c;
                let x = bx + c as i32 * cell;
                let y = by + r as i32 * cell;
                let inner = cell - 4;

                if self.revealed[i] {
                    if self.mines[i] {
                        sys::fill_rect(x + 2, y + 2, inner as u32, inner as u32, self.th.error);
                        self.cell_text(x, y, cell, b"*", self.th.bg, self.th.error);
                    } else {
                        sys::fill_rect(x + 2, y + 2, inner as u32, inner as u32, self.th.bg);
                        let n = self.count_adj(i);
                        if n > 0 {
                            let mut b = [0u8; 2];
                            b[0] = b'0' + n as u8;
                            self.cell_text(x, y, cell, &b, num_color(n), self.th.bg);
                        }
                    }
                } else if self.flagged[i] {
                    sys::fill_rect(x + 2, y + 2, inner as u32, inner as u32, self.th.error);
                    self.cell_text(x, y, cell, b"F", self.th.bg, self.th.error);
                } else {
                    sys::fill_rect(x + 2, y + 2, inner as u32, inner as u32, self.th.panel);
                }

                if i == self.mine_cursor && !self.mine_over && !self.mine_win {
                    let x0 = x + 1;
                    let y0 = y + 1;
                    let s = cell - 2;
                    sys::fill_rect(x0, y0, s as u32, 2, self.th.accent);
                    sys::fill_rect(x0, y0 + s - 2, s as u32, 2, self.th.accent);
                    sys::fill_rect(x0, y0, 2, s as u32, self.th.accent);
                    sys::fill_rect(x0 + s - 2, y0, 2, s as u32, self.th.accent);
                }
            }
        }

        self.hint(
            w,
            h,
            b"Arrows Move    Space Reveal    F Flag    R Restart    Esc Back",
        );

        if self.mine_over {
            self.draw_overlay(w, h, b"Game Over", None, b"Enter Restart    Esc Back");
        } else if self.mine_win {
            self.draw_overlay(w, h, b"You Win!", None, b"Enter Restart    Esc Back");
        }
    }

    fn cell_text(&self, x: i32, y: i32, cell: i32, text: &[u8], fg: u32, bg: u32) {
        let sc = if cell >= 34 { 2 } else { 1 };
        let tw = text.len() as i32 * 8 * sc;
        let tht = 16 * sc;
        sys::text(
            x + (cell - tw) / 2,
            y + (cell - tht) / 2,
            sc as u32,
            fg,
            bg,
            text,
        );
    }
}

fn num_color(n: u32) -> u32 {
    match n {
        1 => 0x60_A0_FF,
        2 => 0x60_D0_60,
        3 => 0xE0_60_50,
        4 => 0xA0_80_E0,
        5 => 0xE0_A0_40,
        6 => 0x40_C0_C0,
        7 => 0xE0_E0_E0,
        _ => 0x90_90_90,
    }
}

fn slide_line(line: &mut [u32; 10], n: usize) -> (bool, u32) {
    let mut tmp = [0u32; 10];
    let mut count = 0;
    for i in 0..n {
        if line[i] != 0 {
            tmp[count] = line[i];
            count += 1;
        }
    }

    let mut out = [0u32; 10];
    let mut olen = 0;
    let mut gained = 0;
    let mut i = 0;
    while i < count {
        if i + 1 < count && tmp[i] == tmp[i + 1] {
            let v = tmp[i] * 2;
            out[olen] = v;
            olen += 1;
            gained += v;
            i += 2;
        } else {
            out[olen] = tmp[i];
            olen += 1;
            i += 1;
        }
    }

    let mut changed = false;
    for i in 0..n {
        if line[i] != out[i] {
            changed = true;
        }
    }
    for i in 0..n {
        line[i] = out[i];
    }
    (changed, gained)
}

fn tile_color(v: u32) -> u32 {
    match v {
        2 => 0x22_30_3C,
        4 => 0x2A_40_50,
        8 => 0x2F_5A_66,
        16 => 0x2F_7A_6E,
        32 => 0x2F_9A_6E,
        64 => 0x30_B0_70,
        128 => 0xC0_90_30,
        256 => 0xC0_70_28,
        512 => 0xB0_50_28,
        1024 => 0xA0_30_30,
        2048 => 0xC0_30_60,
        _ => 0xE0_E0_E0,
    }
}

fn tile_text(v: u32) -> u32 {
    if v >= 128 {
        0x10_18_20
    } else {
        0xF0_FF_F8
    }
}

fn format_u32(mut v: u32, buf: &mut [u8; 12]) -> &[u8] {
    let mut i = buf.len();
    if v == 0 {
        i -= 1;
        buf[i] = b'0';
    } else {
        while v > 0 {
            i -= 1;
            buf[i] = b'0' + (v % 10) as u8;
            v /= 10;
        }
    }
    &buf[i..]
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
        if app.page == Page::PlaySnake {
            app.run_snake();
            continue;
        }

        let n = sys::read(sys::STDIN, &mut keys);
        if n == u64::MAX {
            continue;
        }
        for &c in &keys[..(n as usize).min(keys.len())] {
            match app.page {
                Page::Home => match c {
                    0x03 | 0x1b => exit_to_shell(),
                    0x80 | 0x82 => {
                        app.sel = step(app.sel, GAMES.len(), -1);
                        app.draw();
                    }
                    0x81 | 0x83 => {
                        app.sel = step(app.sel, GAMES.len(), 1);
                        app.draw();
                    }
                    b'c' | b'C' => {
                        app.page = Page::Config(app.sel);
                        app.cfg_sel = 0;
                        app.draw();
                    }
                    b'\n' => {
                        match app.sel {
                            0 => {
                                app.start_snake();
                                app.page = Page::PlaySnake;
                                app.draw();
                            }
                            1 => {
                                app.start_2048();
                                app.page = Page::Play2048;
                                app.draw();
                            }
                            _ => {
                                app.start_mines();
                                app.page = Page::PlayMines;
                                app.draw();
                            }
                        }
                    }
                    _ => {}
                },
                Page::Config(game) => match c {
                    0x03 => exit_to_shell(),
                    0x1b => {
                        app.page = Page::Home;
                        app.draw();
                    }
                    0x82 => {
                        app.cfg_sel = step(app.cfg_sel, app.config_rows(game), -1);
                        app.draw();
                    }
                    0x83 => {
                        app.cfg_sel = step(app.cfg_sel, app.config_rows(game), 1);
                        app.draw();
                    }
                    0x80 => app.config_change(game, -1),
                    0x81 => app.config_change(game, 1),
                    b'\n' => match game {
                        0 => {
                            app.start_snake();
                            app.page = Page::PlaySnake;
                            app.draw();
                        }
                        1 => {
                            app.start_2048();
                            app.page = Page::Play2048;
                            app.draw();
                        }
                        _ => {
                            app.start_mines();
                            app.page = Page::PlayMines;
                            app.draw();
                        }
                    },
                    _ => {}
                },
                Page::Play2048 => match c {
                    0x03 => exit_to_shell(),
                    0x1b => {
                        app.page = Page::Config(1);
                        app.cfg_sel = 0;
                        app.draw();
                    }
                    b'r' | b'R' => {
                        app.start_2048();
                        app.draw();
                    }
                    0x80 | b'a' | b'A' => app.do_move(0),
                    0x81 | b'd' | b'D' => app.do_move(1),
                    0x82 | b'w' | b'W' => app.do_move(2),
                    0x83 | b's' | b'S' => app.do_move(3),
                    b'\n' if app.over => {
                        app.start_2048();
                        app.draw();
                    }
                    _ => {}
                },
                Page::PlayMines => match c {
                    0x03 => exit_to_shell(),
                    0x1b => {
                        app.page = Page::Config(2);
                        app.cfg_sel = 0;
                        app.draw();
                    }
                    0x80 | b'a' | b'A' => app.move_mine_cursor(-1, 0),
                    0x81 | b'd' | b'D' => app.move_mine_cursor(1, 0),
                    0x82 | b'w' | b'W' => app.move_mine_cursor(0, -1),
                    0x83 | b's' | b'S' => app.move_mine_cursor(0, 1),
                    b'\n' if app.mine_over || app.mine_win => {
                        app.start_mines();
                        app.draw();
                    }
                    b' ' | b'\n' => {
                        let idx = app.mine_cursor;
                        app.reveal(idx);
                    }
                    b'f' | b'F' => {
                        let idx = app.mine_cursor;
                        app.toggle_flag(idx);
                    }
                    b'r' | b'R' => {
                        app.start_mines();
                        app.draw();
                    }
                    _ => {}
                },
                Page::PlaySnake => {}
            }
        }
    }
}

fn exit_to_shell() -> ! {
    sys::header(0);
    sys::clear();
    sys::exit(0);
}
