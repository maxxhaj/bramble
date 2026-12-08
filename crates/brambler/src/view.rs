//! Drawing. Two surfaces: the Board (what needs me) and the Run (one
//! transcript, typeset like a page). Prose is serif and warm; machine things
//! (tools, paths, diffs) are mono and quiet; colour carries meaning only.

use bramble_proto::*;
use gpui_kit::*;

use crate::sys::Mode;
use crate::{Brambler, Conn, View};

// Indigo night: ink-blue black, ivory text, saffron as the one accent (focus, selection, primary),
// jade for "fine", periwinkle for "working", vermilion for "needs you". Geometric wolf, Marcellus voice.
pub const BG: u32 = 0x0b0d1a;
pub const FG: u32 = 0xf1ebdd;
pub(crate) const PANEL: u32 = 0x11142a;
pub(crate) const PANEL_HI: u32 = 0x1b1f3d;
pub(crate) const LINE: u32 = 0x262b4d;
pub(crate) const MUTED: u32 = 0x9fa2bf;
pub(crate) const FAINT: u32 = 0x5f6486;
pub(crate) const ACCENT: u32 = 0xf2c14e; // saffron: focus, selection, primary action
pub(crate) const GREEN: u32 = 0x6fd3a0; // idle / live (jade)
pub(crate) const AMBER: u32 = 0x8cb4ff; // working (periwinkle)
pub(crate) const RED: u32 = 0xff6a55; // needs you, errors (vermilion)
pub(crate) const SLATE: u32 = 0xc4a8ff; // memory (lilac)
/// Calm ivory-grey for things that are not focused: saffron is for focus only.
pub(crate) const STEEL: u32 = 0xc6c8dc;
#[allow(dead_code)]
pub(crate) const GOLD: u32 = 0xf2c14e;
pub(crate) const BRONZE: u32 = 0x3b4170;
/// Marcellus (bundled, OFL) is the voice of the chrome; code and terminals stay in Monaspace Krypton.
pub(crate) const MONO: &str = "Monaspace Krypton NF";
pub(crate) const UI: &str = "Marcellus";
pub(crate) const DISPLAY: &str = "Marcellus";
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
    // the official VS Code icons (Codicons); the bundled Lucide set covers anything not mapped
    let path = match crate::cod::codicon_for(name) {
        Some(c) => format!("brand/cod/{c}.svg"),
        None => format!("icons/{name}.svg"),
    };
    let color = crate::brand::own_color(name).unwrap_or(color);
    svg().path(SharedString::from(path)).size(px(size * 1.08)).flex_none().text_color(rgb(color))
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

/// Small uppercase heading.
pub(crate) fn label(text: &str, color: u32) -> Div {
    div().font_family(DISPLAY).text_size(px(10.0)).text_color(rgb(color)).child(text.to_uppercase())
}

pub(crate) fn small_caps(text: &str, color: u32) -> Div {
    label(text, color)
}

/// A small square key, not a pill: the number you can press, then what it does.
pub(crate) fn keycap(id: impl Into<ElementId>, label: String, key: Option<String>, primary: bool, danger: bool) -> Stateful<Div> {
    // a pill: saffron-filled when it is the thing to do, red outline when it cannot be undone
    let edge = if danger { RED } else if primary { ACCENT } else { LINE };
    let mut d = div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .h(px(30.))
        .px(px(14.))
        .rounded_full()
        .border_1()
        .border_color(alpha(edge, if primary || danger { 0.9 } else { 1.0 }))
        .bg(alpha(if danger { RED } else { ACCENT }, if primary || danger { 0.14 } else { 0.0 }))
        .font_family(UI)
        .text_size(px(13.))
        .text_color(rgb(FG))
        .cursor_pointer()
        .hover(move |d| d.bg(alpha(if danger { RED } else { ACCENT }, 0.24)).border_color(rgb(if danger { RED } else { ACCENT })));
    if let Some(k) = key {
        d = d.child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(MUTED)).child(k));
    }
    d.child(label)
}

/// A small, faint wolf mark in the top right; each screen has its own colour of it.
pub(crate) fn wallpaper(screen: &'static str, w: f32, _h: f32) -> Div {
    let side = (w * 0.2).clamp(160., 300.);
    div()
        .absolute()
        .top_0()
        .left_0()
        .size_full()
        .overflow_hidden()
        .child(img(SharedString::from(format!("brand/art-{screen}.svg"))).absolute().right(px(24.)).top(px(20.)).size(px(side)))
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
            Conn::Lost(_) if self.restarting => (AMBER, format!("{} is restarting, back in a moment. Your sessions keep running.", self.host)),
            Conn::Online if self.health.map_or(false, |(l, c)| l > c as f32 * 2.0) => (AMBER, format!("{} overloaded (load {:.0} on {} cores)", self.host, self.health.unwrap().0, self.health.unwrap().1)),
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
            Mode::Git => self.git_view(cx).into_any_element(),
            Mode::Web => self.web_view(cx).into_any_element(),
            Mode::Logs => self.logs_view(cx).into_any_element(),
            Mode::Client => self.client_view(cx).into_any_element(),
            Mode::Prs => self.prs_view(cx).into_any_element(),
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
                        Mode::Git => "body-git",
                        Mode::Web => "body-web",
                        Mode::Logs => "body-logs",
                        Mode::Client => "body-client",
                        Mode::Prs => "body-prs",
                        Mode::Procs => "body-procs",
                        Mode::Units => "body-units",
                        Mode::Files => "body-files",
                    })
                    .absolute()
                    .top(px(TOPBAR))
                    .left(px(crate::radial::RAIL + self.side_w()))
                    .right_0()
                    .bottom(px(STATUS))
                    .bg(rgb(BG))
                    .overflow_hidden()
                    .child(wallpaper(
                        match self.mode {
                            Mode::Work if self.view == View::Board => "home",
                            Mode::Work => "live",
                            Mode::Git => "git",
                            Mode::Web => "web",
                            Mode::Logs => "units",
                            Mode::Client => "web",
                            Mode::Prs => "git",
                            Mode::Procs => "procs",
                            Mode::Units => "units",
                            Mode::Files => "files",
                        },
                        self.win_w,
                        self.win_h,
                    ))
                    .child(div().absolute().top_0().left_0().size_full().child(body))
                    // a new screen rises into place
                    .with_animation(crate::fx::id("screen", self.screen_gen), crate::fx::ms(340, crate::fx::out_quint), |el, e| el.opacity(0.25 + 0.75 * e).top(px(TOPBAR + (1.0 - e) * 18.0))),
            )
            .child(self.topbar(cx));
        if self.side_w() > 0.0 {
            root = root.child(div().absolute().top(px(TOPBAR)).bottom(px(STATUS)).left(px(crate::radial::RAIL)).child(self.sidebar(cx)));
        } else if self.drawer_open {
            root = root
                .child(
                    div()
                        .id("scrim")
                        .absolute()
                        .top(px(TOPBAR))
                        .bottom(px(STATUS))
                        .left(px(crate::radial::RAIL + crate::spaces::SIDE))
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
                        .left(px(crate::radial::RAIL))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(self.sidebar(cx)),
                );
        }
        if let Some(c) = self.confirm_bar() {
            root = root.child(div().absolute().left_0().right_0().bottom(px(STATUS)).child(c));
        }
        root = root.child(self.rail(cx));
        if self.new_menu {
            root = root.child(self.launcher_view(cx));
        }
        if let Some((err, text)) = self.notice.clone() {
            root = root.child(
                div()
                    .id("toast")
                    .absolute()
                    .top(px(TOPBAR + 10.0))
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
                    .child(text)
                    // slides in from the right edge with a little overshoot
                    .with_animation(crate::fx::id("toast", self.notice_n), crate::fx::ms(320, crate::fx::out_back), |el, e| el.opacity(e.clamp(0.0, 1.0)).right(px(14.0 - (1.0 - e) * 60.0))),
            );
        }
        if let Some(strip) = self.transfer_strip(cx) {
            root = root.child(strip);
        }
        if let Some(offer) = self.clip_toast(cx) {
            root = root.child(offer);
        }
        if let Some(b) = self.ask_banner(cx) {
            root = root.child(b);
        }
        if let Some(p) = self.replay_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.control_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.activity_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.accounts_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.race_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.vault_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.beam_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.ext_view(cx) {
            root = root.child(p);
        }
        if let Some(p) = self.pair_view(cx) {
            root = root.child(p);
        }
        if self.palette.is_some() {
            root = root.child(self.palette_view(cx));
        }
        if let Some(r) = self.radial_view(cx) {
            root = root.child(r);
        }
        if self.boot.is_some() {
            root = root.child(self.boot_view());
        }
        if let Some(w) = self.welcome_view(cx) {
            root = root.child(w);
        }
        root.into_any_element()
    }

    /// A slim title bar: the wolf, where you are, the link, two vitals, New.
    fn topbar(&self, cx: &mut Context<Self>) -> Div {
        let (dot, line) = self.conn_line();
        let place = match (self.mode, self.view) {
            (Mode::Work, View::Board) => "home",
            (Mode::Work, _) => "agents",
            (Mode::Git, _) => "tasks",
            (Mode::Web, _) => "preview",
            (Mode::Logs, _) => "logs",
            (Mode::Client, _) => "client",
            (Mode::Prs, _) => "pull requests",
            (Mode::Procs, _) => "processes",
            (Mode::Units, _) => "services",
            (Mode::Files, _) => "files",
        };
        let vit = self.machine.as_ref().filter(|_| self.win_w > 900.0).map(|m| format!("cpu {:.0}%   ram {:.0}%   load {:.2}", m.cpu * 100.0, m.mem_used as f32 / m.mem_total.max(1) as f32 * 100.0, m.load1));
        let link = match &self.conn {
            Conn::Online => format!("{} via {}", if self.server.is_empty() { &self.host } else { &self.server }, if self.via.is_empty() { "ssh" } else { self.via }),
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
            .pl(px(84.))
            .pr(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .font_family(UI)
            .bg(rgb(BG))
            .border_b_1()
            .border_color(alpha(BRONZE, 0.6))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().text_size(px(12.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(FG)).child("bramble"))
                    .child(div().text_size(px(12.)).text_color(rgb(FAINT)).child(format!("/ {place}"))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .min_w_0()
                    .children(vit.map(|v| div().text_size(px(10.5)).text_color(rgb(FAINT)).child(v)))
                    .child(div().flex().items_center().gap(px(6.)).min_w_0().child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(dot))).children((self.win_w > 720.0).then(|| div().max_w(px(220.)).truncate().text_size(px(10.5)).text_color(rgb(MUTED)).child(link))))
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
                            .text_size(px(11.5))
                            .text_color(rgb(FG))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.new_menu {
                                    this.new_menu = false;
                                } else {
                                    this.open_launcher(crate::launch::Who::Solo(Some(AgentKind::Claude)), None);
                                }
                                cx.notify();
                            }))
                            .child(icon("plus", 12., STEEL))
                            .child("New"),
                    ),
            )
    }

    /// Open the Live grid: the focused pane, or the picker when nothing is attached.
    pub(crate) fn show_live(&mut self) {
        self.set_mode(Mode::Work);
        if !matches!(self.view, View::Term(_)) {
            self.view = self.panes.first().map_or(View::Live, |p| View::Term(*p));
        }
        // nothing open yet: go straight to the agent that needs you, else one that is working, else the first
        if self.panes.is_empty() {
            let pick = |st: AgentStatus| self.tmux.iter().find(|t| t.agent.is_some() && t.status == st).map(|t| t.name.clone());
            if let Some(name) = pick(AgentStatus::NeedsYou).or_else(|| pick(AgentStatus::Working)).or_else(|| self.tmux.iter().find(|t| t.agent.is_some()).map(|t| t.name.clone())) {
                self.open_tmux(&name);
            }
        }
        self.want_focus = Some(false);
    }

    /// What "New" opens: an agent, a shell or a team, in the chosen project.
    fn right(&self, cx: &mut Context<Self>) -> Div {
        if matches!(self.view, View::Term(_) | View::Live) {
            return self.panes_view(cx);
        }
        if let View::Run(id) = self.view {
            return self.cc_run(id, cx);
        }
        self.den(cx)
    }

}

