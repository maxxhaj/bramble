//! Terminal cells to pixels: rows painted straight to the GPU on an exact grid
//! (a handful of shaped lines per row, not hundreds of elements), an ANSI
//! reader for tmux history, and the text helpers behind selection and links.

use bramble_proto::{Color, Row, Run, Style};
use gpui_kit::*;

use crate::term::{self, theme};

/// Double-width glyphs (CJK, most emoji). Live frames carry this from the
/// server; history captured from tmux does not, so it is derived here.
pub fn is_wide(c: char) -> bool {
    matches!(c as u32,
        0x1100..=0x115F | 0x2E80..=0xA4CF | 0xAC00..=0xD7A3 | 0xF900..=0xFAFF | 0xFE30..=0xFE4F |
        0xFF00..=0xFF60 | 0xFFE0..=0xFFE6 | 0x1F300..=0x1F64F | 0x1F900..=0x1F9FF | 0x20000..=0x3FFFD |
        0x231A..=0x231B | 0x23E9..=0x23EC | 0x2705 | 0x274C | 0x2753..=0x2755 | 0x2795..=0x2797 | 0x2B50 | 0x2B55)
}

/// One row's characters with the column each one starts at.
pub fn row_chars(row: &Row) -> Vec<(u16, String)> {
    let mut out = Vec::new();
    let mut col = 0u16;
    for run in &row.runs {
        if run.style.flags & Style::WIDE != 0 {
            out.push((col, run.text.clone()));
            col += 2;
        } else {
            for ch in run.text.chars() {
                out.push((col, ch.to_string()));
                col += 1;
            }
        }
    }
    out
}

/// Text between two (row, col) cells, inclusive, in reading order.
pub fn text_between(rows: &[Row], a: (usize, u16), b: (usize, u16)) -> String {
    let (s, e) = if a <= b { (a, b) } else { (b, a) };
    let mut out = String::new();
    for r in s.0..=e.0 {
        let Some(row) = rows.get(r) else { break };
        let c0 = if r == s.0 { s.1 } else { 0 };
        let c1 = if r == e.0 { e.1 } else { u16::MAX };
        let mut line = String::new();
        for (col, t) in row_chars(row) {
            let width = if row_is_wide(&t) { 2 } else { 1 };
            if col + width > c0 && col <= c1 {
                line.push_str(&t);
            }
        }
        out.push_str(line.trim_end());
        if r != e.0 {
            out.push('\n');
        }
    }
    out
}

fn row_is_wide(t: &str) -> bool {
    t.chars().next().map_or(false, is_wide)
}

/// The columns of the "word" under `col`, splitting on `stop` and spaces.
fn span_at(row: &Row, col: u16, stop: &str) -> Option<(u16, u16, String)> {
    let chars = row_chars(row);
    let i = chars.iter().rposition(|(c, _)| *c <= col)?;
    let word = |t: &String| !t.chars().all(|c| c.is_whitespace() || stop.contains(c));
    if !word(&chars[i].1) {
        return None;
    }
    let (mut a, mut b) = (i, i);
    while a > 0 && word(&chars[a - 1].1) {
        a -= 1;
    }
    while b + 1 < chars.len() && word(&chars[b + 1].1) {
        b += 1;
    }
    Some((chars[a].0, chars[b].0, chars[a..=b].iter().map(|c| c.1.as_str()).collect()))
}

/// Double-click selection: a path, identifier or word.
pub fn word_at(row: &Row, col: u16) -> Option<(u16, u16)> {
    span_at(row, col, "()[]{}<>\"'`|,;│┃").map(|(a, b, _)| (a, b))
}

/// A compiler's `file:line:col` under a cell, for cmd-click.
pub fn file_at(row: &Row, col: u16) -> Option<(String, u32)> {
    let (_, _, word) = span_at(row, col, "<>\"'`│┃ ")?;
    bramble_logic::paths::file_ref(&word)
}

/// The http(s) link under a cell, for cmd-click.
pub fn url_at(row: &Row, col: u16) -> Option<String> {
    let (_, _, word) = span_at(row, col, "<>\"'`│┃")?;
    let start = word.find("https://").or_else(|| word.find("http://"))?;
    Some(word[start..].trim_end_matches(['.', ',', ')', ']', ';', ':']).to_string())
}

/// Parse `tmux capture-pane -e` output: text with SGR colour escapes.
pub fn parse_ansi(text: &str) -> Vec<Row> {
    let mut style = Style::default();
    let mut rows = Vec::new();
    for line in text.split('\n') {
        let mut runs: Vec<Run> = Vec::new();
        let mut push = |ch: char, style: Style| {
            if is_wide(ch) {
                let mut s = style;
                s.flags |= Style::WIDE;
                runs.push(Run { text: ch.to_string(), style: s });
                return;
            }
            // zero-width joiners and variation selectors stick to the previous glyph
            let zero = matches!(ch as u32, 0x200B..=0x200F | 0xFE00..=0xFE0F | 0x0300..=0x036F);
            match runs.last_mut() {
                Some(r) if zero => r.text.push(ch),
                Some(r) if r.style == style => r.text.push(ch),
                _ if zero => {}
                _ => runs.push(Run { text: ch.to_string(), style }),
            }
        };
        let mut it = line.chars().peekable();
        while let Some(ch) = it.next() {
            if ch != '\x1b' {
                if !ch.is_control() {
                    push(ch, style);
                }
                continue;
            }
            match it.next() {
                Some('[') => {
                    let mut params = String::new();
                    let mut end = ' ';
                    for c in it.by_ref() {
                        if ('@'..='~').contains(&c) {
                            end = c;
                            break;
                        }
                        params.push(c);
                    }
                    if end == 'm' {
                        sgr(&mut style, &params);
                    }
                }
                // OSC (e.g. hyperlinks): skip to BEL or ESC \
                Some(']') => {
                    while let Some(c) = it.next() {
                        if c == '\x07' || (c == '\x1b' && it.next() == Some('\\')) {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
        rows.push(Row { runs });
    }
    while rows.last().map_or(false, |r| r.runs.iter().all(|x| x.text.trim().is_empty())) {
        rows.pop();
    }
    rows
}

fn sgr(s: &mut Style, params: &str) {
    let v: Vec<u32> = params.split([';', ':']).map(|p| p.parse().unwrap_or(0)).collect();
    let mut i = 0;
    while i < v.len() {
        match v[i] {
            0 => *s = Style::default(),
            1 => s.flags |= Style::BOLD,
            2 => s.flags |= Style::DIM,
            3 => s.flags |= Style::ITALIC,
            4 => s.flags |= Style::UNDERLINE,
            7 => s.flags |= Style::INVERSE,
            9 => s.flags |= Style::STRIKE,
            22 => s.flags &= !(Style::BOLD | Style::DIM),
            23 => s.flags &= !Style::ITALIC,
            24 => s.flags &= !Style::UNDERLINE,
            27 => s.flags &= !Style::INVERSE,
            29 => s.flags &= !Style::STRIKE,
            n @ 30..=37 => s.fg = Color::Indexed((n - 30) as u8),
            n @ 40..=47 => s.bg = Color::Indexed((n - 40) as u8),
            n @ 90..=97 => s.fg = Color::Indexed((n - 90 + 8) as u8),
            n @ 100..=107 => s.bg = Color::Indexed((n - 100 + 8) as u8),
            39 => s.fg = Color::Default,
            49 => s.bg = Color::Default,
            n @ (38 | 48) => {
                let c = match v.get(i + 1) {
                    Some(5) => {
                        let c = v.get(i + 2).map(|x| Color::Indexed(*x as u8));
                        i += 2;
                        c
                    }
                    Some(2) if i + 4 < v.len() => {
                        let c = Color::Rgb(v[i + 2] as u8, v[i + 3] as u8, v[i + 4] as u8);
                        i += 4;
                        Some(c)
                    }
                    _ => None,
                };
                if let Some(c) = c {
                    if n == 38 {
                        s.fg = c;
                    } else {
                        s.bg = c;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
}

/// Everything needed to paint a row.
#[derive(Clone)]
pub struct Painter {
    pub font: Font,
    pub size: f32,
    pub cw: f32,
    pub lh: f32,
}

impl Painter {
    /// Paint one row with its left edge at `origin`; `sel` is an inclusive column range.
    pub fn row(&self, row: &Row, origin: Point<Pixels>, sel: Option<(u16, u16)>, window: &mut Window, cx: &mut App) {
        let (ox, oy) = (origin.x, origin.y);
        let (cw, lh) = (self.cw, self.lh);
        let quad = |col: u16, cells: u16, color: Hsla, window: &mut Window| {
            window.paint_quad(fill(Bounds::new(point(ox + px(col as f32 * cw), oy), size(px(cells as f32 * cw), px(lh))), color));
        };
        let colors = |st: Style| -> (Hsla, Option<Hsla>) {
            let (mut fg, mut bg) = (term::color(st.fg, theme::FG), term::color(st.bg, theme::BG));
            if st.flags & Style::INVERSE != 0 {
                std::mem::swap(&mut fg, &mut bg);
            }
            if st.flags & Style::DIM != 0 {
                fg.a = 0.6;
            }
            (fg.into(), (bg != rgb(theme::BG)).then(|| bg.into()))
        };
        // backgrounds first, so the selection and glyphs sit on top
        let mut col = 0u16;
        for run in &row.runs {
            let n = if run.style.flags & Style::WIDE != 0 { 2 } else { run.text.chars().count() as u16 };
            if let Some(bg) = colors(run.style).1 {
                quad(col, n, bg, window);
            }
            col += n;
        }
        if let Some((a, b)) = sel {
            let mut c: Hsla = rgb(theme::ACCENT).into();
            c.a = 0.30;
            quad(a, b.saturating_sub(a) + 1, c, window);
        }
        // glyphs: monospace stretches are shaped together; anything that may come
        // from a fallback font is shaped alone at its own cell
        let mut seg = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        let mut seg_col = 0u16;
        let flush = |seg: &mut String, runs: &mut Vec<TextRun>, at: u16, window: &mut Window, cx: &mut App| {
            if seg.is_empty() {
                return;
            }
            if !seg.trim().is_empty() || runs.iter().any(|r| r.underline.is_some()) {
                let line = window.text_system().shape_line(SharedString::from(seg.clone()), px(self.size), runs, Some(px(cw)));
                let _ = line.paint(point(ox + px(at as f32 * cw), oy), px(lh), TextAlign::Left, None, window, cx);
            }
            seg.clear();
            runs.clear();
        };
        let mut col = 0u16;
        for run in &row.runs {
            let st = run.style;
            let (fg, _) = colors(st);
            let mut font = self.font.clone();
            if st.flags & Style::BOLD != 0 {
                font.weight = FontWeight::BOLD;
            }
            if st.flags & Style::ITALIC != 0 {
                font.style = FontStyle::Italic;
            }
            let mk = |len: usize| TextRun {
                len,
                font: font.clone(),
                color: fg,
                background_color: None,
                underline: (st.flags & Style::UNDERLINE != 0).then(|| UnderlineStyle { thickness: px(1.), color: Some(fg), wavy: false }),
                strikethrough: (st.flags & Style::STRIKE != 0).then(|| StrikethroughStyle { thickness: px(1.), color: Some(fg) }),
            };
            if st.flags & Style::WIDE != 0 {
                flush(&mut seg, &mut runs, seg_col, window, cx);
                let mut one = run.text.clone();
                let mut r = vec![mk(one.len())];
                flush(&mut one, &mut r, col, window, cx);
                col += 2;
                continue;
            }
            for ch in run.text.chars() {
                // ASCII, box drawing and block elements are in the mono font
                if ch.is_ascii() || ('\u{2500}'..='\u{259F}').contains(&ch) {
                    if seg.is_empty() {
                        seg_col = col;
                    }
                    seg.push(ch);
                    match runs.last_mut() {
                        Some(r) if r.color == fg && r.font == font && r.underline.is_some() == (st.flags & Style::UNDERLINE != 0) => r.len += ch.len_utf8(),
                        _ => runs.push(mk(ch.len_utf8())),
                    }
                } else {
                    flush(&mut seg, &mut runs, seg_col, window, cx);
                    let mut one = ch.to_string();
                    let mut r = vec![mk(one.len())];
                    flush(&mut one, &mut r, col, window, cx);
                }
                col += 1;
            }
        }
        flush(&mut seg, &mut runs, seg_col, window, cx);
    }
}

/// The selected column range on row `r`, given an (anchor, head) selection.
pub fn sel_on_row(sel: Option<((usize, u16), (usize, u16))>, r: usize, cols: u16) -> Option<(u16, u16)> {
    let (a, b) = sel?;
    let (s, e) = if a <= b { (a, b) } else { (b, a) };
    (r >= s.0 && r <= e.0).then(|| (if r == s.0 { s.1 } else { 0 }, if r == e.0 { e.1 } else { cols.saturating_sub(1) }))
}

#[cfg(test)]
mod tests {
    use super::{parse_ansi, sel_on_row, text_between, url_at, word_at};
    use bramble_proto::{Color, Style};

    #[test]
    fn ansi_history() {
        let rows = parse_ansi("\x1b[1;31merr\x1b[0m ok \x1b[38;5;208mx\x1b[38;2;1;2;3my\x1b[39m\n漢a\x1b]8;;http://x\x07link\x1b]8;;\x07\n   \n");
        assert_eq!(rows.len(), 2); // trailing blank lines dropped
        assert_eq!(rows[0].runs[0].text, "err");
        assert_eq!(rows[0].runs[0].style.fg, Color::Indexed(1));
        assert!(rows[0].runs[0].style.flags & Style::BOLD != 0);
        assert_eq!(rows[0].runs[2].style.fg, Color::Indexed(208));
        assert_eq!(rows[0].runs[3].style.fg, Color::Rgb(1, 2, 3));
        assert!(rows[1].runs[0].style.flags & Style::WIDE != 0);
        assert_eq!(text_between(&rows, (1, 0), (1, 20)), "漢alink");
    }

    #[test]
    fn words_and_links() {
        let rows = parse_ansi("see (https://a.dev/x?q=1). then src/main.rs:12 ok");
        assert_eq!(url_at(&rows[0], 10).as_deref(), Some("https://a.dev/x?q=1"));
        assert_eq!(url_at(&rows[0], 1), None);
        let (a, b) = word_at(&rows[0], 36).unwrap();
        assert_eq!(text_between(&rows, (0, a), (0, b)), "src/main.rs:12");
        assert_eq!(sel_on_row(Some(((2, 3), (0, 5))), 1, 80), Some((0, 79)));
    }
}
