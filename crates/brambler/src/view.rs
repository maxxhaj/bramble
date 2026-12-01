//! Drawing. Two surfaces: the Board (what needs me) and the Run (one
//! transcript, typeset like a page). Prose is serif and warm; machine things
//! (tools, paths, diffs) are mono and quiet; colour carries meaning only.

use bramble_proto::*;
use gpui_kit::*;

use crate::doc::{self, Inline, Mark, Md};
use crate::sys::Mode;
use crate::{Brambler, Conn, View};
use bramble_proto::VERSION;

pub const BG: u32 = 0x0d0b0c; // "Sakura Arcade": warm ink
pub const FG: u32 = 0xf7eef0; // milk
pub(crate) const PANEL: u32 = 0x161214;
pub(crate) const PANEL_HI: u32 = 0x221a1d;
pub(crate) const LINE: u32 = 0x2b2326;
pub(crate) const MUTED: u32 = 0xbfaeb3;
pub(crate) const FAINT: u32 = 0x806d72;
const PROSE: u32 = 0xdce8e6; // warm, so long reading doesn't feel clinical
pub(crate) const ACCENT: u32 = 0xff4f8b; // hot sakura pink (pink, never purple)
pub(crate) const MINT: u32 = 0x4ff0c1; // live / working
pub(crate) const GREEN: u32 = 0x4ff0c1;
pub(crate) const AMBER: u32 = 0xffd84d; // lemon
pub(crate) const RED: u32 = 0xff6b4a; // coral: needs you, errors
const SERIF: &str = "Charter";
pub(crate) const MONO: &str = "Menlo";
/// Headings, labels, numbers: condensed and loud, like Opera GX.
pub(crate) const DISPLAY: &str = "Departure Mono"; // bundled pixel font, crisp at 11px multiples
/// Everything else readable.
pub(crate) const UI: &str = "Departure Mono";
pub const RAIL: f32 = 60.0;
const COL: f32 = 720.0; // reading measure
pub const TOPBAR: f32 = 40.0;
pub const STATUS: f32 = 22.0;
pub const TERM_HEAD: f32 = 44.0;
pub const PAD: f32 = 12.0;

pub(crate) fn hs(c: u32) -> Hsla {
    rgb(c).into()
}

pub(crate) fn alpha(c: u32, a: f32) -> Hsla {
    let mut h: Hsla = rgb(c).into();
    h.a = a;
    h
}

/// A Lucide icon from the bundled set — never a text glyph.
pub(crate) fn icon(name: &str, size: f32, color: u32) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(rgb(color))
}

/// A solid square status pip.
pub(crate) fn pip(size: f32, color: u32) -> Div {
    div().size(px(size)).flex_none().bg(rgb(color))
}

#[allow(dead_code)]
fn status_color(s: AgentStatus) -> u32 {
    match s {
        AgentStatus::NeedsYou => RED,
        AgentStatus::Working => AMBER,
        AgentStatus::Idle => GREEN,
        AgentStatus::Unknown => MUTED,
    }
}

pub(crate) fn small_caps(text: &str, color: u32) -> Div {
    div().font_family(DISPLAY).text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(rgb(color)).child(text.to_uppercase())
}

/// A small square key, not a pill: the number you can press, then what it does.
pub(crate) fn keycap(id: impl Into<ElementId>, label: String, key: Option<String>, primary: bool, danger: bool) -> Stateful<Div> {
    let mut d = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(6.))
        .h(px(22.))
        .px(px(7.))
        .border_1()
        .border_color(if primary { hs(ACCENT) } else { hs(LINE) })
        .font_family(MONO)
        .text_size(px(11.5))
        .text_color(rgb(FG))
        .cursor_pointer()
        .hover(move |d| d.bg(alpha(if danger { RED } else { ACCENT }, 0.16)));
    if let Some(k) = key {
        d = d.child(div().text_color(rgb(MUTED)).child(k));
    }
    d.child(label)
}

pub(crate) fn human_bytes(b: u64) -> String {
    format!("{:.1}G", b as f64 / 1e9)
}

pub(crate) fn uptime(s: u64) -> String {
    if s >= 86400 { format!("{}d{}h", s / 86400, s % 86400 / 3600) } else { format!("{}h{}m", s / 3600, s % 3600 / 60) }
}

pub(crate) fn th(w: Option<f32>, text: &str) -> Div {
    let d = div().text_size(px(10.)).text_color(rgb(FAINT)).child(text.to_uppercase());
    match w {
        Some(w) => d.w(px(w)).flex_none(),
        None => d.flex_1(),
    }
}

impl Brambler {
    /// Left pane width: scales with the window, hidden with ⌘\.
    pub(crate) fn left_w(&self) -> f32 {
        RAIL + if self.left_hidden || self.mode != Mode::Work { 0.0 } else { crate::side::SIDE }
    }

    pub(crate) fn toggle(&mut self, run: RunId, i: u32) {
        if !self.expanded.remove(&(run, i)) {
            self.expanded.insert((run, i));
        }
    }

    pub(crate) fn conn_line(&self) -> (u32, String) {
        match &self.conn {
            Conn::Online => (GREEN, if self.demo { "demo data, not connected".into() } else { format!("{} · live", if self.server.is_empty() { &self.host } else { &self.server }) }),
            Conn::Connecting => (AMBER, format!("reaching {}...", self.host)),
            Conn::Lost(_) => (RED, format!("lost {}, reconnecting. Your runs keep going there.", self.host)),
        }
    }

    // ───────────────────────── composer ─────────────────────────

    pub(crate) fn composer(&self, _placeholder: &str, hint: &str, big: bool) -> Div {
        let empty = self.draft.is_empty();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .rounded(px(5.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(if empty { hs(LINE) } else { alpha(ACCENT, 0.55) })
                    .px(px(14.))
                    .py(px(if big { 12. } else { 8. }))
                    .min_h(px(if big { 96. } else { 40. }))
                    .font_family(MONO)
                    .text_size(px(14.))
                    .text_color(rgb(FG))
                    .child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)),
            )
            .child(div().px_2().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).child(hint.to_string()))
    }

    // ───────────────────────── workbench ─────────────────────────

    pub(crate) fn workbench(&self, cx: &mut Context<Self>) -> AnyElement {
        let body: AnyElement = match self.mode {
            Mode::Work => div().size_full().flex().children((!self.left_hidden).then(|| self.sidebar(cx))).child(self.right(cx)).into_any_element(),
            Mode::Procs => self.procs_view(cx).into_any_element(),
            Mode::Units => self.units_view(cx).into_any_element(),
            Mode::Files => self.files_view(cx).into_any_element(),
        };
        let hint = match (self.mode, self.view) {
            (Mode::Work, View::Term(_)) => "every key goes to the shell   cmd+up/down switch   cmd+T shell   cmd+N task   cmd+C/cmd+V copy·paste   wheel scrolls history",
            (Mode::Work, _) => "up/down select   enter send   1-9 answer   cmd+. interrupt   cmd+T shell   cmd+N task",
            _ => "esc back to work   / filter",
        };
        let notice = self.notice.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.topbar())
            .child(div().flex_1().min_h_0().flex().child(self.rail(cx)).child(div().flex_1().min_w_0().h_full().child(body)))
            .children(self.confirm_bar())
            .child(
                div()
                    .flex_none()
                    .h(px(STATUS))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(16.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .font_family(MONO)
                    .text_size(px(10.5))
                    .text_color(rgb(FAINT))
                    .child(div().flex_none().child(hint))
                    .child(match notice {
                        Some((err, t)) => div()
                            .id("notice")
                            .min_w_0()
                            .truncate()
                            .cursor_pointer()
                            .text_color(rgb(if err { RED } else { GREEN }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.notice = None;
                                cx.notify();
                            }))
                            .child(t),
                        None => div().id("notice").child(format!("proto v{}", VERSION)),
                    }),
            )
            .into_any_element()
    }

    /// GX-style top bar: wordmark, link state, segmented vitals.
    fn topbar(&self) -> Div {
        let (dot, line) = self.conn_line();
        let seg = |label: &str, frac: f32, val: String| -> Div {
            let f = frac.clamp(0.0, 1.0);
            let lit = (f * 12.0).ceil() as usize;
            let c = if f > 0.9 { RED } else if f > 0.75 { AMBER } else { ACCENT };
            let mut bar = div().flex().gap(px(2.)).items_center();
            for i in 0..12 {
                bar = bar.child(div().w(px(5.)).h(px(12.)).bg(if i < lit { hs(c) } else { hs(LINE) }));
            }
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(13.)).text_color(rgb(FAINT)).child(label.to_string()))
                .child(bar)
                .child(div().flex_none().whitespace_nowrap().font_family(DISPLAY).text_size(px(14.)).text_color(rgb(FG)).child(val))
        };
        let mut v = div().flex().items_center().gap(px(18.));
        match &self.machine {
            Some(m) => {
                let mem = m.mem_used as f32 / m.mem_total.max(1) as f32;
                let disk = m.disk_used as f32 / m.disk_total.max(1) as f32;
                v = v
                    .child(seg("CPU", m.cpu, format!("{:.0}%", m.cpu * 100.0)))
                    .child(seg("RAM", mem, format!("{}/{}", human_bytes(m.mem_used), human_bytes(m.mem_total))))
                    .children((self.win_w > 1250.0).then(|| seg("DSK", disk, format!("{:.0}%", disk * 100.0))))
                    .children((self.win_w > 1100.0).then(|| div().font_family(DISPLAY).text_size(px(14.)).text_color(rgb(FAINT)).child(format!("LOAD {:.2}  ·  UP {}", m.load1, uptime(m.uptime_s).to_uppercase()))));
            }
            None => v = v.child(div().font_family(DISPLAY).text_size(px(14.)).text_color(rgb(FAINT)).child("NO VITALS YET")),
        }
        div()
            .flex_none()
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                if ev.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
            .h(px(TOPBAR))
            .pl(px(86.))
            .pr(px(16.))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(0x090708))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(22.)).text_color(rgb(ACCENT)).child("BRAMBLE"))
                    .child(div().w(px(1.)).h(px(16.)).bg(rgb(LINE)))
                    .child(div().flex().items_center().gap(px(7.)).font_family(DISPLAY).text_size(px(14.)).text_color(rgb(MUTED)).child(div().size(px(7.)).bg(rgb(dot))).child(line.to_uppercase())),
            )
            .child(v)
    }

    fn right(&self, cx: &mut Context<Self>) -> Div {
        if let View::Term(_) = self.view {
            return self.panes_view(cx);
        }
        if let View::Run(id) = self.view {
            return self.cc_run(id, cx);
        }
        self.home(cx)
    }

}

