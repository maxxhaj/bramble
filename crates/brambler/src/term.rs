//! Terminal helpers: the screen model, colours, and key → bytes.

use bramble_proto::{Color, Cursor, Frame, Row, Style};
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
    }

    /// Text between two (row, col) cells, inclusive, in reading order.
    /// A wide run is one cell of width 2 (the server decides widths).
    pub fn text_between(&self, a: (u16, u16), b: (u16, u16)) -> String {
        let (s, e) = if a <= b { (a, b) } else { (b, a) };
        let mut out = String::new();
        for r in s.0..=e.0 {
            let Some(row) = self.lines.get(r as usize) else { break };
            let c0 = if r == s.0 { s.1 } else { 0 };
            let c1 = if r == e.0 { e.1 } else { u16::MAX };
            let (mut line, mut col) = (String::new(), 0u16);
            for run in &row.runs {
                if run.style.flags & Style::WIDE != 0 {
                    if col + 2 > c0 && col <= c1 {
                        line.push_str(&run.text);
                    }
                    col += 2;
                } else {
                    for ch in run.text.chars() {
                        if col >= c0 && col <= c1 {
                            line.push(ch);
                        }
                        col += 1;
                    }
                }
            }
            out.push_str(line.trim_end());
            if r != e.0 {
                out.push('\n');
            }
        }
        out
    }
}

/// Theme: "bramble night". Warm dark base, berry accent.
pub mod theme {
    pub const BG: u32 = 0x0e0f13;
    pub const PANEL: u32 = 0x14161c;
    pub const PANEL_HI: u32 = 0x1c1f27;
    pub const LINE: u32 = 0x23262f;
    pub const FG: u32 = 0xd8dae0;
    pub const MUTED: u32 = 0x7d8290;
    pub const ACCENT: u32 = 0xc77dff; // bramble berry
    pub const GREEN: u32 = 0x7bd88f;
    pub const AMBER: u32 = 0xf5c46b;
    pub const RED: u32 = 0xff6b81;
}

const ANSI: [u32; 16] = [
    0x1b1d23, 0xff6b81, 0x7bd88f, 0xf5c46b, 0x6aa9ff, 0xc77dff, 0x5fd7d7, 0xc8ccd4, //
    0x4a4f5c, 0xff8a9c, 0x9ae6a8, 0xffd88a, 0x8cbcff, 0xd9a3ff, 0x87e5e5, 0xf2f3f5,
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

#[cfg(test)]
mod tests {
    use super::*;
    use bramble_proto::Run;

    fn row(parts: &[(&str, u8)]) -> Row {
        Row { runs: parts.iter().map(|(t, f)| Run { text: t.to_string(), style: Style { flags: *f, ..Default::default() } }).collect() }
    }

    #[test]
    fn selection_text() {
        let s = Screen { lines: vec![row(&[("hello world  ", 0)]), row(&[("a", 0), ("漢", Style::WIDE), ("b", 0)])], ..Default::default() };
        assert_eq!(s.text_between((0, 6), (0, 10)), "world");
        assert_eq!(s.text_between((0, 6), (1, 0)), "world  \na".replace("  \n", "\n"));
        assert_eq!(s.text_between((1, 3), (1, 0)), "a漢b"); // reversed, wide = 2 cols
    }
}
