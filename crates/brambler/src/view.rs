//! Drawing. Two surfaces: the Board (what needs me) and the Run (one
//! transcript, typeset like a page). Prose is serif and warm; machine things
//! (tools, paths, diffs) are mono and quiet; colour carries meaning only.

use bramble_proto::*;
use gpui_kit::*;

use crate::sys::Mode;
use crate::{Brambler, Conn, View};

// Moonlit steel: deep slate, silver text, one ice-blue accent; warm colours only for status.
pub const BG: u32 = 0x0b0d11;
pub const FG: u32 = 0xdbe2ea;
pub(crate) const PANEL: u32 = 0x12161c;
pub(crate) const PANEL_HI: u32 = 0x1a2029;
pub(crate) const LINE: u32 = 0x222a35;
pub(crate) const MUTED: u32 = 0x93a1b1;
pub(crate) const FAINT: u32 = 0x5a6675;
pub(crate) const ACCENT: u32 = 0x6fc3e8; // ice: focus, selection, primary action
pub(crate) const GREEN: u32 = 0x74cfa0; // idle / live
pub(crate) const AMBER: u32 = 0xe3b062; // working
pub(crate) const RED: u32 = 0xee6f6a; // needs you, errors
pub(crate) const SLATE: u32 = 0x7ea6f0; // memory
/// Terminals and tables.
pub(crate) const MONO: &str = "JetBrains Mono";
/// Everything else is a native app: the system font.
pub(crate) const UI: &str = ".SystemUIFont";
pub(crate) const DISPLAY: &str = ".SystemUIFont";
pub const TOPBAR: f32 = 40.0; // the one bar: window buttons, surfaces, new, vitals
pub const STATUS: f32 = 0.0; // nothing is reserved at the bottom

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
            .child(self.topbar(cx));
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
        if self.new_menu {
            root = root.child(self.new_menu_view(cx));
        }
        if let Some((err, text)) = self.notice.clone() {
            root = root.child(
                div()
                    .id("toast")
                    .absolute()
                    .bottom(px(14.))
                    .right(px(14.))
                    .max_w(px(460.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .bg(rgb(PANEL_HI))
                    .border_1()
                    .border_color(alpha(if err { RED } else { ACCENT }, 0.6))
                    .font_family(UI)
                    .text_size(px(12.))
                    .text_color(rgb(FG))
                    .cursor_pointer()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.notice = None;
                        cx.notify();
                    }))
                    .child(text),
            );
        }
        if self.boot.is_some() {
            root = root.child(self.boot_view());
        }
        root.into_any_element()
    }

    /// The one bar: surfaces as text tabs, "New", the link and two vitals.
    fn topbar(&self, cx: &mut Context<Self>) -> Div {
        let (dot, line) = self.conn_line();
        let need = self.tmux.iter().filter(|t| t.status == AgentStatus::NeedsYou).count() + self.runs.iter().filter(|r| r.status == AgentStatus::NeedsYou).count();
        let home_on = self.mode == Mode::Work && self.view == View::Board;
        let live_on = self.mode == Mode::Work && !home_on;
        let tab = |id: &'static str, text: &'static str, on: bool| -> Stateful<Div> {
            div()
                .id(id)
                .relative()
                .h(px(TOPBAR - 1.0))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .text_size(px(12.))
                .text_color(rgb(if on { FG } else { MUTED }))
                .hover(|d| d.text_color(rgb(FG)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(text)
                .children(on.then(|| div().absolute().bottom_0().left(px(10.)).right(px(10.)).h(px(2.)).bg(rgb(ACCENT))))
        };
        let square = |id: &'static str, ic: &'static str, on: bool| -> Stateful<Div> {
            div()
                .id(id)
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.))
                .cursor_pointer()
                .bg(if on { hs(PANEL_HI) } else { alpha(BG, 0.0) })
                .hover(|d| d.bg(rgb(PANEL_HI)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(icon(ic, 14., MUTED))
        };
        let tabs = div()
            .flex()
            .items_center()
            .child(tab("t-home", "Home", home_on).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Work);
                this.view = View::Board;
                this.want_focus = Some(false);
                cx.notify();
            })))
            .child(
                tab("t-live", "Live", live_on)
                    .children((need > 0).then(|| div().min_w(px(15.)).h(px(15.)).px(px(4.)).flex().items_center().justify_center().rounded_full().bg(rgb(RED)).text_size(px(9.5)).font_weight(FontWeight::BOLD).text_color(rgb(BG)).child(need.to_string())))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_mode(Mode::Work);
                        if let Some(p) = this.panes.first().copied() {
                            if !matches!(this.view, View::Term(_)) {
                                this.view = View::Term(p);
                                this.want_focus = Some(false);
                            }
                        }
                        cx.notify();
                    })),
            )
            .child(tab("t-procs", "Processes", self.mode == Mode::Procs).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Procs);
                cx.notify();
            })))
            .child(tab("t-units", "Services", self.mode == Mode::Units).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Units);
                cx.notify();
            })))
            .child(tab("t-files", "Files", self.mode == Mode::Files).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Files);
                cx.notify();
            })));
        let vit = self.machine.as_ref().filter(|_| self.win_w > 980.0).map(|m| format!("CPU {:.0}%    RAM {:.0}%", m.cpu * 100.0, m.mem_used as f32 / m.mem_total.max(1) as f32 * 100.0));
        let link = match &self.conn {
            Conn::Online => if self.via.is_empty() { "live".to_string() } else { self.via.to_string() },
            _ => line,
        };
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
            .pl(px(82.))
            .pr(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .font_family(UI)
            .bg(rgb(BG))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(div().flex().items_center().gap(px(6.)).child(square("t-drawer", "panel-left", self.drawer_open).on_click(cx.listener(|this, _, _, cx| {
                this.drawer_open = !this.drawer_open;
                cx.notify();
            }))).child(tabs))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .min_w_0()
                    .children(vit.map(|v| div().text_size(px(11.)).font_family(MONO).text_color(rgb(FAINT)).child(v)))
                    .child(div().flex().items_center().gap(px(5.)).min_w_0().child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(dot))).children((self.win_w > 760.0).then(|| div().max_w(px(180.)).truncate().text_size(px(11.)).text_color(rgb(MUTED)).child(link))))
                    .child(
                        div()
                            .id("t-new")
                            .h(px(26.))
                            .px(px(10.))
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(5.))
                            .rounded(px(6.))
                            .bg(alpha(ACCENT, 0.16))
                            .cursor_pointer()
                            .hover(|d| d.bg(alpha(ACCENT, 0.28)))
                            .text_size(px(12.))
                            .text_color(rgb(FG))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.new_menu = !this.new_menu;
                                cx.notify();
                            }))
                            .child(icon("plus", 12., ACCENT))
                            .child("New"),
                    ),
            )
    }

    /// What "New" opens: an agent, a shell or a team, in the chosen project.
    fn new_menu_view(&self, cx: &mut Context<Self>) -> Div {
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let item = |id: &'static str, ic: &'static str, text: &'static str| -> Stateful<Div> {
            div()
                .id(id)
                .h(px(30.))
                .px(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(PANEL_HI)))
                .text_size(px(12.5))
                .text_color(rgb(FG))
                .child(icon(ic, 13., MUTED))
                .child(text)
        };
        div()
            .absolute()
            .top(px(TOPBAR + 4.0))
            .right(px(10.))
            .w(px(220.))
            .p(px(5.))
            .flex()
            .flex_col()
            .font_family(UI)
            .rounded(px(10.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(LINE))
            .shadow_lg()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(div().px(px(10.)).py(px(5.)).text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("in {repo}")))
            .child(item("n-claude", "bot", "Claude Code").on_click(cx.listener(|this, _, _, cx| {
                this.new_menu = false;
                this.new_session(Some(AgentKind::Claude));
                cx.notify();
            })))
            .child(item("n-agy", "sparkles", "agy").on_click(cx.listener(|this, _, _, cx| {
                this.new_menu = false;
                this.new_session(Some(AgentKind::Agy));
                cx.notify();
            })))
            .child(item("n-team", "users", "Team: lead, worker, shell").on_click(cx.listener(|this, _, _, cx| {
                this.new_menu = false;
                this.new_team();
                cx.notify();
            })))
            .child(item("n-shell", "terminal", "Shell").on_click(cx.listener(|this, _, _, cx| {
                this.new_menu = false;
                this.new_session(None);
                cx.notify();
            })))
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

