//! Drawing. Two surfaces: the Board (what needs me) and the Run (one
//! transcript, typeset like a page). Prose is serif and warm; machine things
//! (tools, paths, diffs) are mono and quiet; colour carries meaning only.

use bramble_proto::*;
use gpui_kit::*;

use crate::doc::{self, Inline, Mark, Md};
use crate::sys::Mode;
use crate::{Brambler, Conn, View};

// Phosphor console: green-black, soft phosphor text, one phosphor accent, CRT amber.
pub const BG: u32 = 0x0a0d0b;
pub const FG: u32 = 0xd8e6dc;
pub(crate) const PANEL: u32 = 0x101511;
pub(crate) const PANEL_HI: u32 = 0x162019;
pub(crate) const LINE: u32 = 0x1e2a21;
pub(crate) const MUTED: u32 = 0x93a89a;
pub(crate) const FAINT: u32 = 0x5c7064;
pub(crate) const ACCENT: u32 = 0x3dff9a; // phosphor: focus, selection, primary action
pub(crate) const MINT: u32 = 0x3dff9a;
pub(crate) const GREEN: u32 = 0x7ee2a8; // idle / live (calmer than the accent)
pub(crate) const AMBER: u32 = 0xffb000; // CRT amber: working
pub(crate) const RED: u32 = 0xff5555; // needs you, errors
pub(crate) const SLATE: u32 = 0x4dd2ff; // info / memory
/// One font everywhere — chrome and terminals (JetBrains Mono, bundled, OFL).
pub(crate) const MONO: &str = "JetBrains Mono";
pub(crate) const DISPLAY: &str = "JetBrains Mono";
pub(crate) const SERIF_D: &str = "JetBrains Mono";
pub(crate) const UI: &str = "JetBrains Mono";
/// Only for the giant wordmark and big numbers on home (Rubik Glitch, bundled, OFL).
pub(crate) const GLITCH: &str = "Rubik Glitch";
pub const RAIL: f32 = 0.0; // no fixed rail: chrome floats
pub const TOPBAR: f32 = 30.0; // drag strip under the traffic lights
pub const STATUS: f32 = 62.0; // room for the floating dock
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

/// The a16z-style tag: wide, small, uppercase.
pub(crate) fn label(text: &str, color: u32) -> Div {
    div().font_family(DISPLAY).text_size(px(10.0)).text_color(rgb(color)).child(text.to_uppercase())
}

pub(crate) fn small_caps(text: &str, color: u32) -> Div {
    label(text, color)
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
        // the drawer floats over the panes, so nothing is reserved on the left
        RAIL
    }

    pub(crate) fn toggle(&mut self, run: RunId, i: u32) {
        if !self.expanded.remove(&(run, i)) {
            self.expanded.insert((run, i));
        }
    }

    pub(crate) fn conn_line(&self) -> (u32, String) {
        match &self.conn {
            Conn::Online => (GREEN, if self.demo { "demo data, not connected".into() } else { format!("{} · live{}", if self.server.is_empty() { &self.host } else { &self.server }, if self.via.is_empty() { String::new() } else { format!(" · {}", self.via) }) }),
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

    /// The frame: content runs edge to edge; chrome floats over it as islands
    /// (a slim top strip, a bottom dock, a drawer that slides in and out).
    pub(crate) fn workbench(&self, cx: &mut Context<Self>) -> AnyElement {
        let body: AnyElement = match self.mode {
            Mode::Work => self.right(cx).into_any_element(),
            Mode::Procs => self.procs_view(cx).into_any_element(),
            Mode::Units => self.units_view(cx).into_any_element(),
            Mode::Files => self.files_view(cx).into_any_element(),
        };
        let mut root = div()
            .size_full()
            .relative()
            .bg(rgb(BG))
            .child(
                div()
                    .id(match self.mode {
                        Mode::Work => "body-work",
                        Mode::Procs => "body-procs",
                        Mode::Units => "body-units",
                        Mode::Files => "body-files",
                    })
                    .absolute()
                    .top(px(TOPBAR))
                    .left_0()
                    .right_0()
                    .bottom(px(STATUS))
                    .bg(rgb(BG))
                    .overflow_hidden()
                    .child(body),
            )
            .child(self.topstrip());
        if self.drawer_open {
            root = root
                .child(
                    div()
                        .id("scrim")
                        .absolute()
                        .top(px(TOPBAR))
                        .bottom(px(STATUS))
                        .left(px(crate::side::SIDE))
                        .right_0()
                        .bg(alpha(BG, 0.35))
                        .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.drawer_open = false;
                            cx.notify();
                        })),
                )
                .child(
                    div()
                        .absolute()
                        .top(px(TOPBAR))
                        .bottom(px(STATUS))
                        .left_0()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.sidebar(cx)),
                );
        }
        if let Some(c) = self.confirm_bar() {
            root = root.child(div().absolute().left_0().right_0().bottom(px(STATUS)).child(c));
        }
        root = root.child(self.dock(cx));
        if self.boot.is_some() {
            root = root.child(self.boot_view());
        }
        root.into_any_element()
    }

    /// Slim strip under the window buttons: wordmark, link, last message, vitals.
    fn topstrip(&self) -> Div {
        let (dot, line) = self.conn_line();
        let vit = self.machine.as_ref().map(|m| {
            format!(
                "cpu {:.0}%   ram {}/{}   load {:.2}   up {}",
                m.cpu * 100.0,
                human_bytes(m.mem_used),
                human_bytes(m.mem_total),
                m.load1,
                uptime(m.uptime_s)
            )
        });
        div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(TOPBAR))
            .on_mouse_down(MouseButton::Left, |ev: &MouseDownEvent, window, _| {
                if ev.click_count == 2 {
                    window.zoom_window();
                } else {
                    window.start_window_move();
                }
            })
            .pl(px(84.))
            .pr(px(14.))
            .flex()
            .items_center()
            .justify_between()
            .bg(rgb(0x070908))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().font_family(SERIF_D).text_size(px(13.0)).text_color(rgb(FG)).child("bramble"))
                    .child(div().flex().items_center().gap(px(6.)).child(pip(6., dot)).child(label(&line, MUTED))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(18.))
                    .children(self.notice.as_ref().map(|(err, t)| div().max_w(px(420.)).truncate().font_family(MONO).text_size(px(11.)).text_color(rgb(if *err { RED } else { GREEN })).child(t.clone())))
                    .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(vit.unwrap_or_else(|| "no vitals yet".into()))),
            )
    }

    /// The floating dock: drawer, surfaces, launchers.
    fn dock(&self, cx: &mut Context<Self>) -> Div {
        let need = self.tmux.iter().filter(|t| t.status == AgentStatus::NeedsYou).count() + self.runs.iter().filter(|r| r.status == AgentStatus::NeedsYou).count();
        let home_on = self.mode == Mode::Work && self.view == View::Board;
        let grid_on = self.mode == Mode::Work && matches!(self.view, View::Term(_) | View::Run(_));
        let btn = |id: &'static str, ic: &'static str, tag: &'static str, on: bool| -> Stateful<Div> {
            div()
                .id(id)
                .relative()
                .w(px(58.))
                .h(px(44.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(PANEL_HI)))
                .child(icon(ic, 17., if on { FG } else { FAINT }))
                .child(div().font_family(DISPLAY).text_size(px(10.0)).text_color(rgb(if on { FG } else { FAINT })).child(tag))
                .children(on.then(|| div().absolute().bottom_0().left(px(18.)).w(px(22.)).h(px(2.)).bg(rgb(FG))))
        };
        let sep = || div().w(px(1.)).h(px(26.)).mx(px(6.)).bg(rgb(LINE));
        let island = div()
            .flex()
            .items_center()
            .px(px(6.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(LINE))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(btn("d-drawer", if self.drawer_open { "panel-left-close" } else { "panel-left" }, "SESSIONS", self.drawer_open).on_click(cx.listener(|this, _, _, cx| {
                this.drawer_open = !this.drawer_open;
                cx.notify();
            })))
            .child(sep())
            .child(btn("d-home", "layout-grid", "HOME", home_on).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Work);
                this.view = View::Board;
                this.want_focus = Some(false);
                cx.notify();
            })))
            .child(btn("d-grid", "square-terminal", "LIVE", grid_on).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Work);
                if let Some(p) = this.panes.first().copied() {
                    this.view = View::Term(p);
                }
                cx.notify();
            })))
            .child(btn("d-procs", "cpu", "PROCS", self.mode == Mode::Procs).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Procs);
                cx.notify();
            })))
            .child(btn("d-units", "server-cog", "SERVICES", self.mode == Mode::Units).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Units);
                cx.notify();
            })))
            .child(btn("d-files", "folder-open", "FILES", self.mode == Mode::Files).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Files);
                cx.notify();
            })))
            .child(sep())
            .child(btn("d-claude", "bot", "+CLAUDE", false).on_click(cx.listener(|this, _, _, cx| {
                this.new_session(Some(AgentKind::Claude));
                cx.notify();
            })))
            .child(btn("d-agy", "sparkles", "+AGY", false).on_click(cx.listener(|this, _, _, cx| {
                this.new_session(Some(AgentKind::Agy));
                cx.notify();
            })))
            .child(btn("d-shell", "terminal", "+SHELL", false).on_click(cx.listener(|this, _, _, cx| {
                this.new_session(None);
                cx.notify();
            })))
            .child(btn("d-team", "users", "+TEAM", false).on_click(cx.listener(|this, _, _, cx| {
                this.new_team();
                cx.notify();
            })))
            .children((need > 0).then(|| {
                div().ml(px(6.)).px(px(8.)).h(px(26.)).flex().items_center().bg(rgb(RED)).font_family(DISPLAY).text_size(px(10.0)).text_color(rgb(BG)).child(format!("{need} NEED YOU"))
            }));
        div().absolute().left_0().right_0().bottom(px(9.)).flex().justify_center().child(island)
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

