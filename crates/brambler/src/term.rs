//! Terminal helpers: the screen model, colours, and key → bytes.

use bramble_proto::{Color, Cursor, Frame, Row};
use gpui_kit::{self as gpui, KeyDownEvent, Rgba};

#[derive(Default)]
pub struct Screen {
    pub cols: u16,
    pub rows: u16,
    pub lines: Vec<Row>,
    pub cursor: Cursor,
    pub title: String,
    pub offset: u32,
    pub history: u32,
    pub alt_screen: bool,
    pub mouse: bool,
    pub pred: crate::predict::Predictor,
}

impl Screen {
    pub fn apply(&mut self, f: Frame) {
        if f.full || f.rows != self.rows || f.cols != self.cols {
            self.lines = vec![Row::default(); f.rows as usize];
        }
        self.cols = f.cols;
        self.rows = f.rows;
        for (i, row) in f.changed {
            if let Some(slot) = self.lines.get_mut(i as usize) {
                *slot = row;
            }
        }
        self.cursor = f.cursor;
        self.offset = f.offset;
        self.history = f.history;
        self.alt_screen = f.alt_screen;
        self.mouse = f.mouse;
        if let Some(t) = f.title {
            self.title = t;
        }
        self.pred.frame((self.cursor.row, self.cursor.col), self.alt_screen || self.mouse);
    }
}

/// Theme: moonlit steel.
pub mod theme {
    pub const BG: u32 = 0x070707;
    pub const FG: u32 = 0xdcd6d0;
    pub const MUTED: u32 = 0x9a938e;
    pub const ACCENT: u32 = 0xc8443d;
}

// Moonlit steel: red/green/yellow keep their hue so diffs and errors stay readable.
const ANSI: [u32; 16] = [
    0x2a2a2a, 0xe0605a, 0x8fb67a, 0xd9a441, 0xc98f5f, 0xd48a8a, 0xb5a98a, 0xcdbfb3, //
    0x5e5955, 0xff8a80, 0xa9d494, 0xf0c26a, 0xe0a878, 0xe6a3a3, 0xd8c9a3, 0xf4eae0,
];

pub fn color(c: Color, default: u32) -> Rgba {
    gpui::rgb(match c {
        Color::Default => default,
        Color::Rgb(r, g, b) => (r as u32) << 16 | (g as u32) << 8 | b as u32,
        Color::Indexed(i) if i < 16 => ANSI[i as usize],
        Color::Indexed(i) if i < 232 => {
            let i = i - 16;
            let lv = |v: u8| if v == 0 { 0 } else { 55 + v as u32 * 40 };
            lv(i / 36) << 16 | lv((i / 6) % 6) << 8 | lv(i % 6)
        }
        Color::Indexed(i) => {
            let v = 8 + (i as u32 - 232) * 10;
            v << 16 | v << 8 | v
        }
    })
}

/// Translate a key press into the bytes a terminal program expects.
/// Returns None for keys the app handles itself (cmd shortcuts).
pub fn key_bytes(ev: &KeyDownEvent) -> Option<Vec<u8>> {
    let k = &ev.keystroke;
    let m = &k.modifiers;
    if m.platform {
        return None;
    }
    // shift/option+enter is "newline" in Claude Code and agy; option+arrows move by word
    match k.key.as_str() {
        "enter" if m.shift || m.alt => return Some(b"\x1b\r".to_vec()),
        "left" if m.alt => return Some(b"\x1bb".to_vec()),
        "right" if m.alt => return Some(b"\x1bf".to_vec()),
        _ => {}
    }
    let s: &[u8] = match k.key.as_str() {
        "enter" => b"\r",
        "backspace" => b"\x7f",
        "tab" if m.shift => b"\x1b[Z",
        "tab" => b"\t",
        "escape" => b"\x1b",
        "up" => b"\x1b[A",
        "down" => b"\x1b[B",
        "right" => b"\x1b[C",
        "left" => b"\x1b[D",
        "home" => b"\x1b[H",
        "end" => b"\x1b[F",
        "pageup" => b"\x1b[5~",
        "pagedown" => b"\x1b[6~",
        "delete" => b"\x1b[3~",
        "insert" => b"\x1b[2~",
        _ => b"",
    };
    if !s.is_empty() {
        let mut v = Vec::new();
        if m.alt {
            v.push(0x1b);
        }
        v.extend_from_slice(s);
        return Some(v);
    }
    if m.control {
        let c = k.key.chars().next()?;
        let b = match c {
            'a'..='z' => c as u8 - b'a' + 1,
            '@' | ' ' | '2' => 0,
            '[' | '3' => 0x1b,
            '\\' | '4' => 0x1c,
            ']' | '5' => 0x1d,
            '^' | '6' => 0x1e,
            '_' | '-' | '7' => 0x1f,
            _ => return None,
        };
        return Some(if m.alt { vec![0x1b, b] } else { vec![b] });
    }
    let text = k.key_char.clone().or_else(|| (k.key.chars().count() == 1).then(|| k.key.clone()))?;
    let mut v = Vec::new();
    if m.alt && k.key_char.as_deref() == Some(k.key.as_str()) {
        v.push(0x1b);
    }
    v.extend_from_slice(text.as_bytes());
    Some(v)
}
