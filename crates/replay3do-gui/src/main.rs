//! Minimal RePlay3DO GUI.
//!
//! Uses `minifb` for the window and `font8x8` for small text overlays.
//! Features: disc/BIOS selection from the command line or an in-window file
//! list, game display, keyboard input, pause/reset, disc swap, save states and
//! a volume setting.
//!
//! Known limitations: no audio output backend, no gamepad backend, no
//! fullscreen toggle (the window is resizable instead). See KNOWN_ISSUES.md.

use std::path::{Path, PathBuf};

use font8x8::UnicodeFonts;
use minifb::{Key, Scale, Window, WindowOptions};
use replay3do_core::{
    Machine, MachineConfig, SwapPolicy, PAD_A, PAD_B, PAD_C, PAD_DOWN, PAD_LEFT, PAD_RIGHT,
    PAD_START, PAD_UP,
};

const VIEW_W: usize = 320;
const VIEW_H: usize = 240;
const SCREEN_W: usize = 640;
const SCREEN_H: usize = 480;

struct App {
    machine: Machine,
    window: Window,
    buffer: Vec<u32>,
    list_dir: PathBuf,
    list: Vec<PathBuf>,
    selected: usize,
    message: String,
    volume: u8,
    paused: bool,
    frame: u64,
    quit: bool,
}

impl App {
    fn new(config: MachineConfig) -> Result<Self, Box<dyn std::error::Error>> {
        let window = Window::new(
            "RePlay3DO",
            SCREEN_W,
            SCREEN_H,
            WindowOptions {
                resize: true,
                scale: Scale::X1,
                ..Default::default()
            },
        )?;
        let machine = Machine::new(config)?;
        let list_dir = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
        let mut app = Self {
            machine,
            window,
            buffer: vec![0xFF10_1010; SCREEN_W * SCREEN_H],
            list_dir,
            list: Vec::new(),
            selected: 0,
            message: String::new(),
            volume: 80,
            paused: false,
            frame: 0,
            quit: false,
        };
        app.refresh_list();
        Ok(app)
    }

    fn refresh_list(&mut self) {
        self.list.clear();
        if let Ok(entries) = std::fs::read_dir(&self.list_dir) {
            let mut items: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        || p.extension()
                            .and_then(|e| e.to_str())
                            .map(|e| {
                                ["cue", "iso", "zmd", "m3u", "chd"]
                                    .iter()
                                    .any(|x| e.eq_ignore_ascii_case(x))
                            })
                            .unwrap_or(false)
                })
                .collect();
            items.sort();
            self.list = items;
        }
        self.selected = 0;
    }

    fn draw_text(&mut self, x: usize, y: usize, text: &str, color: u32) {
        let mut cx = x;
        for ch in text.chars() {
            if let Some(glyph) = font8x8::BASIC_FONTS.get(ch) {
                for (row, bits) in glyph.iter().enumerate() {
                    for col in 0..8 {
                        if bits & (1 << col) != 0 {
                            let px = cx + col;
                            let py = y + row;
                            if px < SCREEN_W && py < SCREEN_H {
                                self.buffer[py * SCREEN_W + px] = color;
                            }
                        }
                    }
                }
            }
            cx += 8;
        }
    }

    fn draw_game(&mut self) {
        let (fb, w, _h) = self.machine.screenshot();
        // Center a 320x240 view scaled 2x.
        for y in 0..VIEW_H {
            for x in 0..VIEW_W {
                let src = fb[y * w as usize + x];
                let r = (src >> 16) & 0xFF;
                let g = (src >> 8) & 0xFF;
                let b = src & 0xFF;
                let px = 0xFF00_0000 | (r << 16) | (g << 8) | b;
                for dy in 0..2 {
                    for dx in 0..2 {
                        let ox = 160 + x * 2 + dx;
                        let oy = 120 + y * 2 + dy;
                        if ox < SCREEN_W && oy < SCREEN_H {
                            self.buffer[oy * SCREEN_W + ox] = px;
                        }
                    }
                }
            }
        }
    }

    fn draw_overlay(&mut self) {
        let status = format!(
            "frame {}  vol {}  {}  [P]ause [R]eset [1-3]disc [F5]save [F8]load",
            self.frame,
            self.volume,
            if self.paused { "PAUSED" } else { "RUN" }
        );
        self.draw_text(4, 4, &status, 0xFFFFFF00);
        if !self.message.is_empty() {
            self.draw_text(4, 16, &self.message.clone(), 0xFFFF8000);
        }
    }

    fn draw_file_list(&mut self) {
        self.draw_text(
            4,
            4,
            &format!("Select disc in {}", self.list_dir.display()),
            0xFFFFFF00,
        );
        let entries: Vec<(usize, String)> = self
            .list
            .iter()
            .enumerate()
            .take(24)
            .map(|(i, item)| {
                (
                    i,
                    item.file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                )
            })
            .collect();
        for (i, name) in entries {
            let color = if i == self.selected {
                0xFFFFFF00
            } else {
                0xFFC0C0C0
            };
            self.draw_text(8, 20 + i * 10, &name, color);
        }
        self.draw_text(
            4,
            SCREEN_H - 20,
            "[Enter] load  [Backspace] parent  [Esc] quit",
            0xFF80FF80,
        );
    }

    fn handle_input(&mut self) {
        let keys: Vec<Key> = self.window.get_keys_pressed(minifb::KeyRepeat::Yes);
        for key in keys {
            match key {
                Key::Escape => self.quit = true,
                Key::P => self.paused = !self.paused,
                Key::R => self.machine.reset(),
                Key::Key1 => self.swap(0),
                Key::Key2 => self.swap(1),
                Key::Key3 => self.swap(2),
                Key::F5 => {
                    if let Err(e) = self.machine.save_state("replay3do-gui.state") {
                        self.message = format!("save failed: {e}");
                    } else {
                        self.message = "state saved".into();
                    }
                }
                Key::F8 => {
                    if let Err(e) = self.machine.load_state("replay3do-gui.state") {
                        self.message = format!("load failed: {e}");
                    } else {
                        self.message = "state loaded".into();
                    }
                }
                Key::Equal => self.volume = self.volume.saturating_add(5).min(100),
                Key::Minus => self.volume = self.volume.saturating_sub(5),
                Key::Up => {
                    if !self.machine.bus.media.has_disc() && self.selected > 0 {
                        self.selected -= 1;
                    }
                }
                Key::Down => {
                    if !self.machine.bus.media.has_disc() && self.selected + 1 < self.list.len() {
                        self.selected += 1;
                    }
                }
                Key::Backspace => {
                    if !self.machine.bus.media.has_disc() {
                        if let Some(parent) = self.list_dir.parent() {
                            self.list_dir = parent.to_path_buf();
                            self.refresh_list();
                        }
                    }
                }
                Key::Enter if !self.machine.bus.media.has_disc() => {
                    if let Some(path) = self.list.get(self.selected).cloned() {
                        if path.is_dir() {
                            self.list_dir = path;
                            self.refresh_list();
                        } else if let Err(e) = self.machine.insert_disc(&path) {
                            self.message = format!("load failed: {e}");
                        } else {
                            self.message = format!("loaded {}", path.display());
                        }
                    }
                }
                _ => {}
            }
        }
        // Held keys drive the pad.
        let mut buttons = 0u16;
        if self.window.is_key_down(Key::Up) {
            buttons |= PAD_UP;
        }
        if self.window.is_key_down(Key::Down) {
            buttons |= PAD_DOWN;
        }
        if self.window.is_key_down(Key::Left) {
            buttons |= PAD_LEFT;
        }
        if self.window.is_key_down(Key::Right) {
            buttons |= PAD_RIGHT;
        }
        if self.window.is_key_down(Key::Z) {
            buttons |= PAD_A;
        }
        if self.window.is_key_down(Key::X) {
            buttons |= PAD_B;
        }
        if self.window.is_key_down(Key::C) {
            buttons |= PAD_C;
        }
        if self.window.is_key_down(Key::Enter) {
            buttons |= PAD_START;
        }
        self.machine.bus.input.set_buttons(0, buttons);
    }

    fn swap(&mut self, index: usize) {
        if index < self.machine.disc_count() {
            match self.machine.insert_disc_index(index) {
                Ok(report) => {
                    self.message = format!("disc {} ({:?})", index, report.reset_action())
                }
                Err(e) => self.message = format!("disc swap failed: {e}"),
            }
        }
    }

    fn run(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        while self.window.is_open() && !self.quit {
            self.handle_input();
            if self.machine.bus.media.has_disc() {
                if !self.paused {
                    // Count only completed frames: a debugger stop returns a
                    // paused frame that will be resumed, not a new one.
                    if let Ok(result) = self.machine.run_frame() {
                        if !result.paused && !result.halted {
                            self.frame += 1;
                        }
                    }
                }
                self.draw_game();
            } else {
                self.buffer.fill(0xFF10_1010);
                self.draw_file_list();
            }
            self.draw_overlay();
            self.window
                .update_with_buffer(&self.buffer, SCREEN_W, SCREEN_H)?;
        }
        let _ = self.machine.save_nvram_if_dirty();
        Ok(())
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut config = MachineConfig {
        swap_policy: SwapPolicy::AutoReset,
        audio_enabled: false,
        ..Default::default()
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--disc" => config.disc_path = args.next().map(PathBuf::from),
            "--bios" => config.bios_path = args.next().map(PathBuf::from),
            "--nvram" => config.nvram_path = args.next().map(PathBuf::from),
            "--debug" => config.debug = true,
            "--help" | "-h" => {
                println!("replay3do-gui [--disc PATH] [--bios PATH] [--nvram PATH] [--debug]");
                return Ok(());
            }
            other => eprintln!("ignoring unknown argument {other}"),
        }
    }
    if let Some(disc) = config.disc_path.as_ref() {
        if !Path::new(disc).exists() {
            eprintln!("disc not found: {}", disc.display());
            config.disc_path = None;
        }
    }
    let mut app = App::new(config)?;
    app.run()
}
