//! brambler — the laptop window onto bramble. Everything runs on the VM
//! (brambled); this app only draws the state it is sent and forwards keys.

mod term;
mod transport;

use std::collections::HashMap;

use bramble_proto::{AgentStatus, ClientMsg, ServerMsg, SessionId, SessionInfo, Style};
use futures::StreamExt;
use gpui_kit::*;
use term::{theme, Screen};
use tokio::sync::mpsc::UnboundedSender;
use transport::Event;

const SIDEBAR: f32 = 240.0;
const TOPBAR: f32 = 38.0;
const PAD: f32 = 12.0;

#[derive(PartialEq)]
enum Conn {
    Connecting,
    Online,
    Lost(String),
}

struct Brambler {
    host: String,
    net: UnboundedSender<ClientMsg>,
    conn: Conn,
    server: String,
    sessions: Vec<SessionInfo>,
    active: Option<SessionId>,
    screens: HashMap<SessionId, Screen>,
    sent_size: Option<(SessionId, u16, u16)>,
    focus: FocusHandle,
    font: String,
    font_size: f32,
    toast: Option<String>,
    /// Mouse selection as (row, col) cells: anchor and head. `cell` is (width, height) in px.
    sel: Option<((u16, u16), (u16, u16))>,
    dragging: bool,
    cell: (f32, f32),
    _rx: Task<()>,
}

impl Brambler {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = std::env::args().nth(1).or_else(|| std::env::var("BRAMBLE_HOST").ok()).unwrap_or("bramble".into());
        let (ui_tx, mut ui_rx) = futures::channel::mpsc::unbounded::<Event>();
        let net = transport::start(host.clone(), ui_tx);
        let rx = cx.spawn(async move |this, cx| {
            while let Some(ev) = ui_rx.next().await {
                if this
                    .update(cx, |app, cx| {
                        app.on_event(ev);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let default_font = if cfg!(target_os = "macos") { "Menlo" } else { "DejaVu Sans Mono" };
        Self {
            host,
            net,
            conn: Conn::Connecting,
            server: String::new(),
            sessions: Vec::new(),
            active: None,
            screens: HashMap::new(),
            sent_size: None,
            focus,
            font: std::env::var("BRAMBLER_FONT").unwrap_or(default_font.into()),
            font_size: std::env::var("BRAMBLER_FONT_SIZE").ok().and_then(|s| s.parse().ok()).unwrap_or(13.5),
            toast: None,
            sel: None,
            dragging: false,
            cell: (8.0, 18.0),
            _rx: rx,
        }
    }

    fn send(&self, m: ClientMsg) {
        let _ = self.net.send(m);
    }

    fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Connecting => {
                if !matches!(self.conn, Conn::Lost(_)) {
                    self.conn = Conn::Connecting
                }
            }
            Event::Connected => {
                self.conn = Conn::Online;
                self.sent_size = None;
                if let Some(id) = self.active {
                    self.send(ClientMsg::Subscribe { session: id });
                }
            }
            Event::Lost(e) => self.conn = Conn::Lost(e),
            Event::Msg(m) => match m {
                ServerMsg::Welcome { server, .. } => self.server = server,
                ServerMsg::Sessions(s) => {
                    self.sessions = s;
                    if self.active.map_or(true, |a| !self.sessions.iter().any(|s| s.id == a)) {
                        let first = self.sessions.iter().find(|s| s.alive).map(|s| s.id);
                        self.active = None;
                        if let Some(id) = first {
                            self.select(id);
                        }
                    }
                }
                ServerMsg::Spawned { session } => self.select(session),
                ServerMsg::Frame(f) => self.screens.entry(f.session).or_default().apply(f),
                ServerMsg::Exited { .. } => self.send(ClientMsg::ListSessions),
                ServerMsg::Error(e) => self.toast = Some(e),
                ServerMsg::Pong(_) => {}
                _ => {} // ponytail: Machine/Repos/Ports/Layout are for Field v0
            },
        }
    }

    fn select(&mut self, id: SessionId) {
        if self.active == Some(id) {
            return;
        }
        if let Some(old) = self.active {
            self.send(ClientMsg::Unsubscribe { session: old });
        }
        self.active = Some(id);
        self.sent_size = None;
        self.send(ClientMsg::Subscribe { session: id });
    }

    fn spawn(&mut self, name: &str, cmd: &[&str]) {
        self.send(ClientMsg::Spawn {
            name: name.into(),
            cwd: None,
            cmd: cmd.iter().map(|s| s.to_string()).collect(),
        });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        if k.modifiers.platform {
            match k.key.as_str() {
                "t" => self.spawn("shell", &[]),
                "v" => {
                    if let (Some(id), Some(text)) = (self.active, cx.read_from_clipboard().and_then(|c| c.text())) {
                        let mut data = b"\x1b[200~".to_vec();
                        data.extend_from_slice(text.as_bytes());
                        data.extend_from_slice(b"\x1b[201~");
                        self.send(ClientMsg::Input { session: id, data });
                    }
                }
                "c" => {
                    let text = self.sel.zip(self.active.and_then(|id| self.screens.get(&id))).map(|(s, sc)| sc.text_between(s.0, s.1));
                    match text {
                        Some(t) if !t.is_empty() => cx.write_to_clipboard(ClipboardItem::new_string(t)),
                        _ => return, // ponytail: no selection → fall through, nothing to copy
                    }
                }
                "=" | "+" => self.font_size = (self.font_size + 1.0).min(28.0),
                "-" => self.font_size = (self.font_size - 1.0).max(9.0),
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0" => {
                    let n = d.parse::<usize>().unwrap() - 1;
                    if let Some(s) = self.sessions.get(n) {
                        let id = s.id;
                        self.select(id);
                    }
                }
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if let (Some(id), Some(data)) = (self.active, term::key_bytes(ev)) {
            self.sel = None;
            self.send(ClientMsg::Input { session: id, data });
            cx.stop_propagation();
        }
    }

    /// Window point → (row, col) in the active screen, clamped to its edges.
    fn cell_at(&self, p: Point<Pixels>) -> Option<(u16, u16)> {
        let sc = self.screens.get(&self.active?)?;
        let col = ((f32::from(p.x) - SIDEBAR - PAD) / self.cell.0).floor().clamp(0.0, sc.cols.saturating_sub(1) as f32);
        let row = ((f32::from(p.y) - TOPBAR - PAD) / self.cell.1).floor().clamp(0.0, sc.rows.saturating_sub(1) as f32);
        Some((row as u16, col as u16))
    }

    // ---------- view ----------

    fn sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let (dot, label) = match &self.conn {
            Conn::Online => (theme::GREEN, format!("{} · live", if self.server.is_empty() { &self.host } else { &self.server })),
            Conn::Connecting => (theme::AMBER, format!("{} · connecting…", self.host)),
            Conn::Lost(_) => (theme::RED, format!("{} · reconnecting…", self.host)),
        };
        let mut list = div().flex().flex_col().gap_1().px_2();
        for (i, s) in self.sessions.iter().enumerate() {
            let id = s.id;
            let active = self.active == Some(id);
            let (sc, st) = match (s.alive, s.status) {
                (false, _) => (theme::MUTED, "exited"),
                (_, AgentStatus::NeedsYou) => (theme::RED, "needs you"),
                (_, AgentStatus::Working) => (theme::AMBER, "working"),
                (_, AgentStatus::Idle) => (theme::GREEN, "idle"),
                _ => (theme::GREEN, "running"),
            };
            let title = self.screens.get(&id).map(|sc| sc.title.clone()).filter(|t| !t.is_empty()).unwrap_or(s.cwd.clone());
            let mut row = div()
                .id(ElementId::Name(format!("s{id}").into()))
                .flex()
                .gap_2()
                .items_center()
                .px_2()
                .py_1p5()
                .rounded_md()
                .cursor_pointer()
                .hover(|d| d.bg(rgb(theme::PANEL_HI)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.select(id);
                    window.focus(&this.focus, cx);
                    cx.notify();
                }));
            if active {
                row = row.bg(rgb(theme::PANEL_HI)).border_l_2().border_color(rgb(theme::ACCENT));
            }
            let key = if i < 9 { format!("⌘{}", i + 1) } else { String::new() };
            list = list.child(
                row.child(div().size(px(8.)).flex_none().rounded_full().bg(rgb(sc))).child(
                    div()
                        .flex()
                        .flex_col()
                        .overflow_hidden()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(if active { theme::FG } else { 0xb4b8c2 }))
                                .child(format!("{}  {}", s.name, key)),
                        )
                        .child(div().text_xs().text_color(rgb(theme::MUTED)).truncate().child(format!("{st} · {title}"))),
                ),
            );
        }
        let button = |label: &'static str, cmd: &'static [&'static str], cx: &mut Context<Self>| {
            div()
                .id(label)
                .flex_1()
                .py_1()
                .text_xs()
                .text_center()
                .rounded_md()
                .border_1()
                .border_color(rgb(theme::LINE))
                .text_color(rgb(theme::FG))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(theme::PANEL_HI)).border_color(rgb(theme::ACCENT)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    let name = if cmd.is_empty() { "shell" } else { cmd[0] };
                    this.spawn(name, cmd);
                    window.focus(&this.focus, cx);
                }))
                .child(label)
        };
        let b1 = button("+ shell", &[], cx);
        let b2 = button("+ claude", &["claude"], cx);
        let b3 = button("+ agy", &["agy"], cx);
        div()
            .w(px(SIDEBAR))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(theme::PANEL))
            .border_r_1()
            .border_color(rgb(theme::LINE))
            .child(
                div()
                    .px_4()
                    .pt_4()
                    .pb_3()
                    .child(div().text_lg().font_weight(FontWeight::BOLD).text_color(rgb(theme::ACCENT)).child("⬡ brambler"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .mt_1()
                            .child(div().size(px(6.)).rounded_full().bg(rgb(dot)))
                            .child(div().text_xs().text_color(rgb(theme::MUTED)).child(label)),
                    ),
            )
            .child(div().px_4().pb_1().text_xs().text_color(rgb(theme::MUTED)).child("SESSIONS"))
            .child(div().flex_1().child(list))
            .child(
                div()
                    .p_3()
                    .flex()
                    .gap_1p5()
                    .border_t_1()
                    .border_color(rgb(theme::LINE))
                    .child(b1)
                    .child(b2)
                    .child(b3),
            )
    }

    fn terminal(&mut self, window: &mut Window) -> AnyElement {
        let fid = window.text_system().resolve_font(&font(self.font.clone()));
        let fs = px(self.font_size);
        let cw: f32 = window.text_system().advance(fid, fs, 'm').map(|s| s.width.into()).unwrap_or(self.font_size * 0.6);
        let lh = (self.font_size * 1.32).round();
        self.cell = (cw, lh);

        let Some(id) = self.active else {
            return div()
                .flex_1()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .child(div().text_xl().text_color(rgb(theme::FG)).child("Nothing running yet"))
                .child(div().text_sm().text_color(rgb(theme::MUTED)).child("⌘T for a shell, or start claude / agy from the sidebar"))
                .into_any_element();
        };

        // Size follows this window: tell brambled how many cells fit.
        let vp = window.viewport_size();
        let w: f32 = f32::from(vp.width) - SIDEBAR - PAD * 2.0;
        let h: f32 = f32::from(vp.height) - TOPBAR - PAD * 2.0;
        let cols = ((w / cw).floor() as u16).max(20);
        let rows = ((h / lh).floor() as u16).max(5);
        if self.conn == Conn::Online && self.sent_size != Some((id, cols, rows)) {
            self.sent_size = Some((id, cols, rows));
            self.send(ClientMsg::Resize { session: id, cols, rows });
        }

        let Some(screen) = self.screens.get(&id) else {
            return div().flex_1().into_any_element();
        };
        let mut body = div().relative().font_family(self.font.clone()).text_size(fs).line_height(px(lh));
        for row in &screen.lines {
            let mut line = div().h(px(lh)).flex().flex_row().whitespace_nowrap();
            for run in &row.runs {
                let st = run.style;
                let (mut fg, mut bg) = (term::color(st.fg, theme::FG), term::color(st.bg, theme::BG));
                if st.flags & Style::INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if st.flags & Style::DIM != 0 {
                    fg.a = 0.6;
                }
                let mut span = div().text_color(fg);
                if bg != rgb(theme::BG) {
                    span = span.bg(bg);
                }
                if st.flags & Style::BOLD != 0 {
                    span = span.font_weight(FontWeight::BOLD);
                }
                if st.flags & Style::ITALIC != 0 {
                    span = span.italic();
                }
                if st.flags & Style::WIDE != 0 {
                    span = span.w(px(cw * 2.0)).flex_none();
                }
                line = line.child(span.child(run.text.clone()));
            }
            body = body.child(line);
        }
        if let Some((a, b)) = self.sel {
            let (s, e) = if a <= b { (a, b) } else { (b, a) };
            let mut c = rgb(theme::ACCENT);
            c.a = 0.28;
            for r in s.0..=e.0.min(screen.rows.saturating_sub(1)) {
                let c0 = if r == s.0 { s.1 } else { 0 };
                let c1 = if r == e.0 { e.1 } else { screen.cols.saturating_sub(1) };
                body = body.child(
                    div().absolute().left(px(c0 as f32 * cw)).top(px(r as f32 * lh)).w(px((c1 - c0 + 1) as f32 * cw)).h(px(lh)).bg(c),
                );
            }
        }
        if screen.cursor.visible {
            let mut c = rgb(theme::ACCENT);
            c.a = 0.55;
            body = body.child(
                div()
                    .absolute()
                    .left(px(screen.cursor.col as f32 * cw))
                    .top(px(screen.cursor.row as f32 * lh))
                    .w(px(cw))
                    .h(px(lh))
                    .bg(c),
            );
        }
        let title = if screen.title.is_empty() { "terminal".to_string() } else { screen.title.clone() };
        div()
            .flex_1()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .h(px(TOPBAR))
                    .flex_none()
                    .px_4()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(theme::LINE))
                    .child(div().text_sm().text_color(rgb(theme::FG)).truncate().child(title))
                    .child(div().text_xs().text_color(rgb(theme::MUTED)).child(format!("{}×{}", screen.cols, screen.rows))),
            )
            .child(div().flex_1().p(px(PAD)).overflow_hidden().child(body))
            .into_any_element()
    }
}

impl Render for Brambler {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let sidebar = self.sidebar(cx);
        let terminal = self.terminal(window);
        let mut root = div()
            .size_full()
            .relative()
            .flex()
            .flex_row()
            .bg(rgb(theme::BG))
            .text_color(rgb(theme::FG))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    this.sel = None;
                    if f32::from(ev.position.x) >= SIDEBAR {
                        if let Some(c) = this.cell_at(ev.position) {
                            this.sel = Some((c, c));
                            this.dragging = true;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                if this.dragging {
                    if let (Some(c), Some((a, _))) = (this.cell_at(ev.position), this.sel) {
                        this.sel = Some((a, c));
                        cx.notify();
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    this.dragging = false;
                    if this.sel.map_or(false, |(a, b)| a == b) {
                        this.sel = None; // plain click, not a drag
                    }
                    cx.notify();
                }),
            )
            .child(sidebar)
            .child(terminal);
        if let Some(t) = self.toast.clone() {
            root = root.child(
                div()
                    .id("toast")
                    .absolute()
                    .bottom(px(16.))
                    .right(px(16.))
                    .px_3()
                    .py_2()
                    .rounded_md()
                    .bg(rgb(theme::PANEL_HI))
                    .border_1()
                    .border_color(rgb(theme::RED))
                    .text_sm()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.toast = None;
                        cx.notify();
                    }))
                    .child(t),
            );
        }
        root
    }
}

fn main() {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(1240.), px(800.)), cx);
        let opts = WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() };
        gpui_kit::open_window(opts, cx, |window, cx| cx.new(|cx| Brambler::new(window, cx))).expect("open window");
    });
}
