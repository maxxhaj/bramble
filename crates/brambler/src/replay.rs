//! Replay: watch what an agent did, like a video of its terminal. The VM records every pane
//! (asciicast-style frames); we download one recording and play it locally, so scrubbing is instant.

use bramble_proto::{ClientMsg, Color as PColor, Recording};
use gpui_kit::*;

use crate::activity::{age, dur, now_s};
use crate::term;
use crate::view::{alpha, ACCENT, BG, FAINT, FG, LINE, MONO, MUTED, PANEL, PANEL_HI, UI};
use crate::Brambler;

pub struct Replay {
    pub open: bool,
    pub recs: Vec<Recording>,
    pub pick: Option<String>,
    stream: Option<u32>,
    frames: Vec<(u32, Vec<u8>)>,
    loaded: bool,
    size: (u16, u16),
    parser: Option<vt100::Parser>,
    fed: usize,
    /// pane size changes during the recording: (t_ms, rows, cols)
    resizes: Vec<(u32, u16, u16)>,
    rfed: usize,
    pub pos: u32,
    pub playing: bool,
    pub speed: f32,
    frac: f32,
    note: Option<String>,
}

impl Replay {
    pub fn new() -> Self {
        Self { open: false, recs: vec![], pick: None, stream: None, frames: vec![], loaded: false, size: (24, 80), parser: None, fed: 0, resizes: vec![], rfed: 0, pos: 0, playing: false, speed: 4.0, frac: 0.0, note: None }
    }

    fn total(&self) -> u32 {
        self.frames.last().map_or(0, |f| f.0)
    }

    /// Bring the emulator to time `self.pos`: feed forward, or rebuild when rewinding.
    fn sync(&mut self) {
        let (rows, cols) = self.size;
        let rewind = self.fed > 0 && self.fed <= self.frames.len() && self.frames[self.fed - 1].0 > self.pos;
        if self.parser.is_none() || rewind {
            self.parser = Some(vt100::Parser::new(rows, cols, 0));
            self.fed = 0;
            self.rfed = 0;
        }
        let p = self.parser.as_mut().unwrap();
        while self.fed < self.frames.len() && self.frames[self.fed].0 <= self.pos {
            // a resize recorded before this frame applies first
            while self.rfed < self.resizes.len() && self.resizes[self.rfed].0 <= self.frames[self.fed].0 {
                let (_, r, c) = self.resizes[self.rfed];
                p.set_size(r.max(1), c.max(1));
                self.rfed += 1;
            }
            p.process(&self.frames[self.fed].1);
            self.fed += 1;
        }
    }
}

fn conv(c: vt100::Color) -> PColor {
    match c {
        vt100::Color::Default => PColor::Default,
        vt100::Color::Idx(i) => PColor::Indexed(i),
        vt100::Color::Rgb(r, g, b) => PColor::Rgb(r, g, b),
    }
}

/// Bare `\n` becomes `\r\n`.
pub fn crlf(d: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(d.len() + 64);
    let mut prev = 0u8;
    for &b in d {
        if b == b'\n' && prev != b'\r' {
            out.push(b'\r');
        }
        out.push(b);
        prev = b;
    }
    out
}

/// "m:ss" for a position in ms.
pub fn clock(ms: u32) -> String {
    let s = ms / 1000;
    format!("{}:{:02}", s / 60, s % 60)
}

impl Brambler {
    pub(crate) fn open_replay(&mut self) {
        self.rp.open = true;
        self.send(ClientMsg::ListRecordings);
    }

    pub(crate) fn on_recordings(&mut self, v: Vec<Recording>) {
        self.rp.recs = v;
        // --replay: play the biggest recording straight away (used to check screens)
        if std::env::args().any(|a| a == "--replay") && self.rp.pick.is_none() {
            if let Some(r) = self.rp.recs.iter().max_by_key(|r| r.bytes).cloned() {
                self.replay_load(r.tmux, r.start);
            }
        }
    }

    fn replay_load(&mut self, tmux: String, start: i64) {
        if let Some(s) = self.rp.stream.take() {
            self.send(ClientMsg::ReplayStop { stream: s });
        }
        self.rp.pick = Some(tmux.clone());
        self.rp.frames.clear();
        self.rp.resizes.clear();
        self.rp.loaded = false;
        self.rp.parser = None;
        self.rp.fed = 0;
        self.rp.pos = 0;
        self.rp.playing = false;
        self.rp.note = Some("downloading the recording...".into());
        // `from`/`to` are unix ms; speed 0 = as fast as possible
        self.send(ClientMsg::Replay { tmux, from: start * 1000, to: 0, speed: 0.0 });
    }

    pub(crate) fn on_replay_start(&mut self, stream: u32, cols: u16, rows: u16) {
        if self.rp.pick.is_some() && self.rp.stream.is_none() {
            self.rp.stream = Some(stream);
            self.rp.size = (rows.max(1), cols.max(1));
        }
    }

    pub(crate) fn on_replay_resize(&mut self, stream: u32, t_ms: u32, cols: u16, rows: u16) {
        if self.rp.stream == Some(stream) {
            self.rp.resizes.push((t_ms, rows, cols));
        }
    }

    pub(crate) fn on_replay_frame(&mut self, stream: u32, t_ms: u32, data: Vec<u8>) {
        if self.rp.stream == Some(stream) {
            // the screen snapshot that starts a segment is `capture-pane` text with bare LFs: a real
            // terminal would stair-step it, so give it carriage returns
            let data = if t_ms == 0 { crlf(&data) } else { data };
            self.rp.frames.push((t_ms, data));
        }
    }

    pub(crate) fn on_replay_end(&mut self, stream: u32) {
        if self.rp.stream == Some(stream) {
            self.rp.loaded = true;
            self.rp.note = None;
            if std::env::var("BRAMBLER_LOG").is_ok() {
                eprintln!("[replay] {} frames, last t_ms {}, {} bytes", self.rp.frames.len(), self.rp.total(), self.rp.frames.iter().map(|f| f.1.len()).sum::<usize>());
            }
            // start at the end of the burst that rebuilds the screen: the first interesting moment
            self.rp.pos = 0;
            self.rp.sync();
            self.rp.playing = true;
        }
    }

    /// Called from the 30 fps ticker.
    pub(crate) fn replay_tick(&mut self) -> bool {
        if !self.rp.open || !self.rp.playing || !self.rp.loaded {
            return false;
        }
        self.rp.frac += 33.0 * self.rp.speed;
        let step = self.rp.frac as u32;
        self.rp.frac -= step as f32;
        let total = self.rp.total();
        self.rp.pos = (self.rp.pos + step).min(total);
        if self.rp.pos >= total {
            self.rp.playing = false;
        }
        self.rp.sync();
        true
    }

    fn seek(&mut self, to: i64) {
        self.rp.pos = to.clamp(0, self.rp.total() as i64) as u32;
        self.rp.sync();
    }

    pub(crate) fn replay_close(&mut self) {
        self.rp.open = false;
        self.rp.playing = false;
        if let Some(s) = self.rp.stream.take() {
            self.send(ClientMsg::ReplayStop { stream: s });
        }
    }

    pub(crate) fn replay_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.rp.open {
            return None;
        }
        let r = &self.rp;
        let t_now = now_s();
        let btn = |id: String, text: String, hot: bool| {
            div()
                .id(ElementId::Name(id.into()))
                .h(px(24.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if hot { ACCENT } else { LINE }))
                .text_size(px(11.))
                .text_color(rgb(if hot { FG } else { MUTED }))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                .child(text)
        };
        let mut body = div().flex().flex_col().gap(px(10.));
        // recordings
        let mut list = div().flex().flex_wrap().gap(px(6.));
        for rec in &r.recs {
            let on = r.pick.as_deref() == Some(rec.tmux.as_str());
            let (name, start) = (rec.tmux.clone(), rec.start);
            list = list.child(btn(format!("rp-{}", rec.tmux), format!("{}  {} · {}", crate::side::pretty_name(&rec.tmux), dur(rec.end - rec.start), age(rec.end, t_now)), on).on_click(cx.listener(move |this, _, _, cx| {
                this.replay_load(name.clone(), start);
                cx.notify();
            })));
        }
        if r.recs.is_empty() {
            list = list.child(div().text_size(px(12.)).text_color(rgb(FAINT)).child("no recordings yet (needs server v29)"));
        }
        body = body.child(list);
        if let Some(n) = &r.note {
            body = body.child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(format!("{n} {} frames", r.frames.len())));
        }
        if r.loaded {
            // transport
            let total = r.total().max(1);
            let frac = r.pos as f32 / total as f32;
            let mut bar = div().flex().items_center().gap(px(6.));
            bar = bar.child(btn("rp-play".into(), if r.playing { "pause".into() } else { "play".into() }, true).on_click(cx.listener(|this, _, _, cx| {
                if this.rp.pos >= this.rp.total() {
                    this.seek(0);
                }
                this.rp.playing = !this.rp.playing;
                cx.notify();
            })));
            for (label, d) in [("-60s", -60_000i64), ("-10s", -10_000), ("+10s", 10_000), ("+60s", 60_000)] {
                bar = bar.child(btn(format!("rp-s{label}"), label.into(), false).on_click(cx.listener(move |this, _, _, cx| {
                    let to = this.rp.pos as i64 + d;
                    this.seek(to);
                    cx.notify();
                })));
            }
            for sp in [1.0f32, 4.0, 16.0, 64.0] {
                bar = bar.child(btn(format!("rp-x{sp}"), format!("{sp}x"), (r.speed - sp).abs() < 0.1).on_click(cx.listener(move |this, _, _, cx| {
                    this.rp.speed = sp;
                    cx.notify();
                })));
            }
            bar = bar.child(div().flex_1()).child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(format!("{} / {}", clock(r.pos), clock(r.total()))));
            body = body.child(bar).child(div().h(px(3.)).w_full().bg(rgb(LINE)).child(div().h_full().w(relative(frac)).bg(rgb(ACCENT))));
            // the screen
            let mut screen = div().flex().flex_col().p(px(8.)).rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).font_family(MONO).text_size(px(11.)).line_height(px(14.)).overflow_hidden();
            if let Some(p) = &r.parser {
                let s = p.screen();
                let (rows, cols) = s.size();
                for row in 0..rows {
                    let mut line = div().flex().whitespace_nowrap().h(px(14.));
                    let mut run = String::new();
                    let mut key: Option<(vt100::Color, vt100::Color, bool, bool, bool)> = None;
                    let flush = |line: Div, run: &mut String, key: &Option<(vt100::Color, vt100::Color, bool, bool, bool)>| -> Div {
                        if run.is_empty() {
                            return line;
                        }
                        let (fg, bg, bold, inv, ul) = key.unwrap_or((vt100::Color::Default, vt100::Color::Default, false, false, false));
                        let (fg, bg) = if inv { (bg, fg) } else { (fg, bg) };
                        let mut d = div().child(std::mem::take(run)).text_color(term::color(conv(fg), if inv { 0x070707 } else { 0xdcd6d0 }));
                        if !matches!(bg, vt100::Color::Default) || inv {
                            d = d.bg(term::color(conv(bg), 0xdcd6d0));
                        }
                        if bold {
                            d = d.font_weight(FontWeight::BOLD);
                        }
                        if ul {
                            d = d.underline();
                        }
                        line.child(d)
                    };
                    for col in 0..cols {
                        let Some(cell) = s.cell(row, col) else { continue };
                        if cell.is_wide_continuation() {
                            continue;
                        }
                        let k = (cell.fgcolor(), cell.bgcolor(), cell.bold(), cell.inverse(), cell.underline());
                        if key != Some(k) {
                            line = flush(line, &mut run, &key);
                            key = Some(k);
                        }
                        let t = cell.contents();
                        run.push_str(if t.is_empty() { " " } else { &t });
                    }
                    line = flush(line, &mut run, &key);
                    screen = screen.child(line);
                }
            }
            body = body.child(div().id("rp-screen").max_h(px(500.)).overflow_y_scroll().child(screen));
        }
        Some(
            div()
                .id("replay")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.85))
                .font_family(UI)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.replay_close();
                    cx.notify();
                }))
                .child(
                    div()
                        .id("replay-card")
                        .w(px(1000.))
                        .max_w_full()
                        .max_h(px(780.))
                        .p(px(18.))
                        .flex()
                        .flex_col()
                        .gap(px(10.))
                        .rounded(px(12.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(15.)).text_color(rgb(FG)).child("Replay"))
                        .child(div().id("replay-body").overflow_y_scroll().flex_1().child(body))
                        .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("esc to close")),
                ),
        )
        .map(|d: Stateful<Div>| d.bg(alpha(PANEL_HI, 0.0)))
    }
}

#[cfg(test)]
mod tests {
    use super::{clock, crlf, Replay};

    #[test]
    fn lf_gets_cr() {
        assert_eq!(crlf(b"a\nb\r\nc"), b"a\r\nb\r\nc".to_vec());
    }

    #[test]
    fn clock_format() {
        assert_eq!(clock(61_000), "1:01");
    }

    #[test]
    fn seeking_back_rebuilds_the_screen() {
        let mut r = Replay::new();
        r.size = (3, 10);
        r.frames = vec![(0, b"one".to_vec()), (1000, b"\r\ntwo".to_vec())];
        r.pos = 1000;
        r.sync();
        assert!(r.parser.as_ref().unwrap().screen().contents().contains("two"));
        r.pos = 0;
        r.sync();
        let c = r.parser.as_ref().unwrap().screen().contents();
        assert!(c.contains("one") && !c.contains("two"), "{c}");
    }
}
