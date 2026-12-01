//! Drawing. Two surfaces: the Board (what needs me) and the Run (one
//! transcript, typeset like a page). Prose is serif and warm; machine things
//! (tools, paths, diffs) are mono and quiet; colour carries meaning only.

use bramble_proto::*;
use gpui_kit::*;

use crate::doc::{self, Inline, Mark, Md};
use crate::sys::Mode;
use crate::{Brambler, Conn, View};
use bramble_proto::VERSION;

pub const BG: u32 = 0x0a0f0f;
pub const FG: u32 = 0xdce8e6;
pub(crate) const PANEL: u32 = 0x0e1514;
pub(crate) const PANEL_HI: u32 = 0x192120;
pub(crate) const LINE: u32 = 0x242e2d;
pub(crate) const MUTED: u32 = 0xa2adac;
pub(crate) const FAINT: u32 = 0x6d7876;
const PROSE: u32 = 0xdce8e6; // warm, so long reading doesn't feel clinical
pub(crate) const ACCENT: u32 = 0x9bd0cc;
pub(crate) const GREEN: u32 = 0x34c359;
pub(crate) const AMBER: u32 = 0xe3e4c5;
pub(crate) const RED: u32 = 0xfa746f;
const SERIF: &str = "Charter";
pub(crate) const MONO: &str = "Menlo";
const COL: f32 = 720.0; // reading measure
pub const TOPBAR: f32 = 34.0;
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

fn status_color(s: AgentStatus) -> u32 {
    match s {
        AgentStatus::NeedsYou => RED,
        AgentStatus::Working => AMBER,
        AgentStatus::Idle => GREEN,
        AgentStatus::Unknown => MUTED,
    }
}

fn styled(i: &Inline) -> StyledText {
    let hl = i.spans.iter().map(|(r, m)| {
        let st = match m {
            Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(hs(0xf6faf9)), ..Default::default() },
            Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
            Mark::Code => HighlightStyle { color: Some(hs(0xb8ede9)), background_color: Some(hs(PANEL_HI)), ..Default::default() },
            Mark::Link => HighlightStyle {
                color: Some(hs(ACCENT)),
                underline: Some(UnderlineStyle { thickness: px(1.), color: Some(alpha(ACCENT, 0.5)), wavy: false }),
                ..Default::default()
            },
        };
        (r.clone(), st)
    });
    StyledText::new(i.text.clone()).with_highlights(hl)
}

pub(crate) fn small_caps(text: &str, color: u32) -> Div {
    div().text_size(px(10.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(color)).child(text.to_uppercase())
}

fn markdown(src: &str) -> Div {
    let mut col = div().flex().flex_col().gap(px(2.));
    for m in doc::parse(src) {
        col = col.child(match m {
            Md::Heading(l, t) => {
                let (sz, top) = match l {
                    1 => (24., 10.),
                    2 => (20., 8.),
                    _ => (17., 4.),
                };
                div().mt(px(top + 8.)).font_family(SERIF).font_weight(FontWeight::SEMIBOLD).text_size(px(sz)).text_color(rgb(0xf6faf9)).child(styled(&t))
            }
            Md::Para(t) => div().mt(px(8.)).font_family(SERIF).text_size(px(16.)).line_height(relative(1.7)).text_color(rgb(PROSE)).child(styled(&t)),
            Md::Item(depth, n, t) => div()
                .mt(px(3.))
                .flex()
                .gap(px(10.))
                .pl(px(6. + depth as f32 * 20.))
                .font_family(SERIF)
                .text_size(px(16.))
                .line_height(relative(1.7))
                .text_color(rgb(PROSE))
                .child(div().w(px(18.)).flex_none().text_color(rgb(if n.is_some() { MUTED } else { ACCENT })).child(match n {
                    Some(n) => format!("{n}."),
                    None => "–".into(),
                }))
                .child(div().flex_1().child(styled(&t))),
            Md::Quote(t) => div()
                .mt(px(8.))
                .pl_4()
                .border_l_2()
                .border_color(rgb(FAINT))
                .font_family(SERIF)
                .italic()
                .text_size(px(16.))
                .line_height(relative(1.7))
                .text_color(rgb(MUTED))
                .child(styled(&t)),
            Md::Code(src) => {
                let mut b = div().mt(px(8.)).rounded_md().bg(rgb(PANEL)).px_4().py_3().font_family(MONO).text_size(px(12.5)).text_color(rgb(0xcddcd3)).overflow_hidden();
                for l in src.lines() {
                    b = b.child(div().h(px(20.)).whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.to_string() }));
                }
                b
            }
            Md::Rule => div().h(px(1.)).my(px(10.)).bg(rgb(LINE)),
        });
    }
    col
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
        .rounded(px(2.))
        .border_1()
        .border_color(if primary { alpha(ACCENT, 0.75) } else { hs(FAINT) })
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

pub(crate) struct Item {
    pub run: Option<RunId>,
    pub tag: String,
    pub title: String,
    pub sub: String,
    pub lane: usize,
    pub status: AgentStatus,
    pub activity: String,
    pub stats: Option<(u32, u32, u32)>,
    pub cost: f32,
}

fn human_bytes(b: u64) -> String {
    format!("{:.1}G", b as f64 / 1e9)
}

fn uptime(s: u64) -> String {
    if s >= 86400 { format!("{}d{}h", s / 86400, s % 86400 / 3600) } else { format!("{}h{}m", s / 3600, s % 3600 / 60) }
}

fn meter(label: &str, frac: f32, text: String) -> Div {
    let f = frac.clamp(0.0, 1.0);
    let c = if f > 0.9 { RED } else if f > 0.7 { AMBER } else { 0x8e9a98 };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(div().text_color(rgb(FAINT)).child(label.to_string()))
        .child(div().w(px(36.)).h(px(4.)).bg(rgb(LINE)).child(div().h_full().w(px(36. * f)).bg(rgb(c))))
        .child(div().text_color(rgb(MUTED)).child(text))
}

pub(crate) fn th(w: Option<f32>, text: &str) -> Div {
    let d = div().text_size(px(10.)).text_color(rgb(FAINT)).child(text.to_uppercase());
    match w {
        Some(w) => d.w(px(w)).flex_none(),
        None => d.flex_1(),
    }
}

fn section(name: &str, note: String) -> Div {
    div()
        .flex()
        .items_center()
        .justify_between()
        .h(px(26.))
        .px(px(14.))
        .mt(px(10.))
        .border_b_1()
        .border_color(rgb(LINE))
        .child(small_caps(name, MUTED))
        .child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).child(note))
}

impl Brambler {
    /// Left pane width: scales with the window, hidden with ⌘\.
    pub(crate) fn left_w(&self) -> f32 {
        if self.left_hidden || self.mode != Mode::Work { 0.0 } else { crate::side::SIDE }
    }

    pub(crate) fn toggle(&mut self, run: RunId, i: u32) {
        if !self.expanded.remove(&(run, i)) {
            self.expanded.insert((run, i));
        }
    }

    fn conn_line(&self) -> (u32, String) {
        match &self.conn {
            Conn::Online => (GREEN, if self.demo { "demo data, not connected".into() } else { format!("{} · live", if self.server.is_empty() { &self.host } else { &self.server }) }),
            Conn::Connecting => (AMBER, format!("reaching {}…", self.host)),
            Conn::Lost(_) => (RED, format!("lost {}, reconnecting. Your runs keep going there.", self.host)),
        }
    }

    // ───────────────────────── composer ─────────────────────────

    fn composer(&self, _placeholder: &str, hint: &str, big: bool) -> Div {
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

    pub(crate) fn items(&self) -> Vec<Item> {
        let mut items: Vec<Item> = Vec::new();
        for t in &self.tasks {
            let lead = t.runs.first().and_then(|id| self.runs.iter().find(|r| r.id == *id));
            items.push(Item {
                run: lead.map(|r| r.id),
                tag: format!("t{}", t.id),
                title: t.title.clone(),
                sub: format!("{}:{}", t.repo.rsplit('/').next().unwrap_or(""), t.branch),
                lane: match t.state {
                    TaskState::NeedsYou => 0,
                    TaskState::Working => 1,
                    TaskState::Review => 2,
                    TaskState::Merged | TaskState::Discarded => 3,
                },
                status: lead.map_or(AgentStatus::Unknown, |r| r.status),
                activity: lead.map(|r| r.activity.clone()).unwrap_or_default(),
                stats: Some((t.added, t.removed, t.files)),
                cost: lead.map_or(0.0, |r| r.cost_usd),
            });
        }
        for r in self.runs.iter().filter(|r| r.task.is_none()) {
            items.push(Item {
                run: Some(r.id),
                tag: format!("r{}", r.id),
                title: r.title.clone(),
                sub: r.cwd.rsplit('/').next().unwrap_or("").to_string(),
                lane: match r.status {
                    AgentStatus::NeedsYou => 0,
                    AgentStatus::Working => 1,
                    _ => 3,
                },
                status: r.status,
                activity: r.activity.clone(),
                stats: None,
                cost: r.cost_usd,
            });
        }
        items.sort_by_key(|i| i.lane); // stable: attention first
        items
    }

    /// Selectable rows in the order the left pane shows them.
    pub(crate) fn order(&self) -> Vec<View> {
        let mut v: Vec<View> = self.items().iter().filter_map(|i| i.run).map(View::Run).collect();
        v.extend(self.sessions.iter().filter(|s| s.alive).map(|s| View::Term(s.id)));
        v
    }

    pub(crate) fn workbench(&self, cx: &mut Context<Self>) -> AnyElement {
        let body: AnyElement = match self.mode {
            Mode::Work => div().size_full().flex().children((!self.left_hidden).then(|| self.sidebar(cx))).child(self.right(cx)).into_any_element(),
            Mode::Procs => self.procs_view(cx).into_any_element(),
            Mode::Units => self.units_view(cx).into_any_element(),
            Mode::Files => self.files_view(cx).into_any_element(),
        };
        let hint = match (self.mode, self.view) {
            (Mode::Work, View::Term(_)) => "every key goes to the shell   ⌘↑↓ switch   ⌘T shell   ⌘N task   ⌘C/⌘V copy·paste   wheel scrolls history",
            (Mode::Work, _) => "↑↓ select   ↵ send   1–9 answer   ⌘. interrupt   ⌘T shell   ⌘N task",
            _ => "esc back to work   / filter",
        };
        let notice = self.notice.clone();
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(self.topbar(cx))
            .child(div().flex_1().min_h_0().child(body))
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

    fn topbar(&self, cx: &mut Context<Self>) -> Div {
        let (dot, line) = self.conn_line();
        let items = self.items();
        let need = items.iter().filter(|i| i.lane == 0).count();
        let work = items.iter().filter(|i| i.lane == 1).count();
        let mut v = div().flex().items_center().gap(px(14.));
        match &self.machine {
            Some(m) => {
                let mem = m.mem_used as f32 / m.mem_total.max(1) as f32;
                let disk = m.disk_used as f32 / m.disk_total.max(1) as f32;
                v = v
                    .child(meter("cpu", m.cpu, format!("{:.0}%", m.cpu * 100.0)))
                    .child(meter("mem", mem, format!("{}/{}", human_bytes(m.mem_used), human_bytes(m.mem_total))))
                    .children((self.win_w > 1250.0).then(|| meter("dsk", disk, format!("{}/{}", human_bytes(m.disk_used), human_bytes(m.disk_total)))))
                    .children((self.win_w > 1100.0).then(|| div().flex().gap(px(6.)).child(div().text_color(rgb(FAINT)).child("load")).child(div().text_color(rgb(MUTED)).child(format!("{:.2}", m.load1)))))
                    .children((self.win_w > 1350.0).then(|| div().flex().gap(px(6.)).child(div().text_color(rgb(FAINT)).child("up")).child(div().text_color(rgb(MUTED)).child(uptime(m.uptime_s)))));
            }
            None => v = v.child(div().text_color(rgb(FAINT)).child("no vitals yet")),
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
            .pl(px(84.))
            .pr(px(14.))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(rgb(LINE))
            .font_family(MONO)
            .text_size(px(11.5))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(div().font_weight(FontWeight::BOLD).text_color(rgb(ACCENT)).child("bramble"))
                    .child(div().flex().items_center().gap(px(6.)).text_color(rgb(MUTED)).child(div().size(px(6.)).bg(rgb(dot))).child(line)),
            )
            .child({
                let mut tabs = div().flex().items_center().h_full();
                for (m, name, key) in [(Mode::Work, "sessions", "⌘J"), (Mode::Procs, "procs", "⌘P"), (Mode::Units, "services", "⌘U"), (Mode::Files, "files", "⌘O")] {
                    let on = self.mode == m;
                    let badge = if m == Mode::Work && need > 0 { format!(" {need}!") } else if m == Mode::Work && work > 0 { format!(" {work}") } else { String::new() };
                    tabs = tabs.child(
                        div()
                            .id(name)
                            .h_full()
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .cursor_pointer()
                            .border_b_2()
                            .border_color(if on { hs(ACCENT) } else { alpha(BG, 0.0) })
                            .text_color(rgb(if on { FG } else { MUTED }))
                            .hover(|d| d.text_color(rgb(FG)))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_mode(m);
                                cx.notify();
                            }))
                            .child(name)
                            .children((!badge.is_empty()).then(|| div().text_color(rgb(if need > 0 { RED } else { AMBER })).child(badge)))
                            .child(div().text_size(px(10.)).text_color(rgb(FAINT)).child(key)),
                    );
                }
                tabs
            })
            .child(v)
    }

    fn left(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let items = self.items();
        let mut pane = div().id("left").w(px(self.left_w())).flex_none().h_full().overflow_y_scroll().border_r_1().border_color(rgb(LINE)).pb(px(20.)).font_family(MONO).text_size(px(12.));

        // ── work
        pane = pane.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(26.))
                .px(px(14.))
                .mt(px(10.))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(div().flex().gap(px(10.)).child(small_caps("Work", MUTED)).child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{} tasks & runs", items.len()))))
                .child(keycap("new-task", "new task".into(), Some("⌘N".into()), self.view == View::Board, false).on_click(cx.listener(|this, _, _, cx| {
                    this.go(View::Board);
                    cx.notify();
                }))),
        );
        pane = pane.child(
            div().flex().items_center().h(px(20.)).pl(px(16.)).pr(px(14.)).gap(px(8.)).child(th(Some(14.), "")).child(th(Some(34.), "id")).child(th(None, "title")).child(th(Some(120.), "doing")).child(th(Some(86.), "diff")).child(th(Some(40.), "$")),
        );
        if items.is_empty() {
            pane = pane.child(div().px(px(16.)).py(px(8.)).text_color(rgb(FAINT)).child(match &self.conn {
                Conn::Online => "no tasks or runs yet. ⌘N describes one; it gets its own worktree.".to_string(),
                Conn::Connecting => format!("reaching {}…", self.host),
                Conn::Lost(_) => format!("lost {}; reconnecting. Work there continues.", self.host),
            }));
        }
        for (n, it) in items.iter().enumerate() {
            let run = it.run;
            let sel = run.is_some() && self.view == View::Run(run.unwrap());
            let mut row = div()
                .id(ElementId::Name(format!("w{n}").into()))
                .flex()
                .flex_col()
                .cursor_pointer()
                .border_l_2()
                .border_color(if sel { rgb(ACCENT) } else { alpha(BG, 0.0).into() })
                .bg(if sel { alpha(PANEL_HI, 1.0) } else { alpha(BG, 0.0) })
                .hover(|d| d.bg(rgb(PANEL)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(r) = run {
                        this.go(View::Run(r));
                        cx.notify();
                    }
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .h(px(26.))
                        .pl(px(14.))
                        .pr(px(14.))
                        .gap(px(8.))
                        .child(div().w(px(14.)).flex_none().text_size(px(9.)).text_color(rgb(status_color(it.status))).child("■"))
                        .child(div().w(px(34.)).flex_none().text_color(rgb(FAINT)).child(it.tag.clone()))
                        .child(div().flex_1().truncate().text_color(rgb(if sel { 0xf6faf9 } else { FG })).child(it.title.clone()))
                        .child(div().w(px(120.)).flex_none().truncate().text_color(rgb(if it.status == AgentStatus::NeedsYou { RED } else { AMBER })).child(it.activity.clone()))
                        .child(
                            div().w(px(86.)).flex_none().flex().gap(px(6.)).justify_end().children(it.stats.map(|(a, r, _)| {
                                div().flex().gap(px(6.)).children((a > 0).then(|| div().text_color(rgb(GREEN)).child(format!("+{a}")))).children((r > 0).then(|| div().text_color(rgb(RED)).child(format!("−{r}"))))
                            })),
                        )
                        .child(div().w(px(40.)).flex_none().text_color(rgb(FAINT)).flex().justify_end().child(if it.cost > 0.0 { format!("{:.2}", it.cost) } else { String::new() })),
                );
            if let Some((idx, Block::Ask { title, options, .. })) = run.and_then(|r| self.pending_ask(r)) {
                let r = run.unwrap();
                let mut keys = div().flex().items_center().gap(px(6.)).pl(px(70.)).pb(px(7.));
                keys = keys.child(div().max_w(px(220.)).truncate().text_color(rgb(0xff9993)).child(format!("? {title}")));
                for (k, o) in options.iter().enumerate() {
                    let deny = matches!(o.to_lowercase().as_str(), "deny" | "reject" | "no");
                    keys = keys.child(keycap(ElementId::Name(format!("ak{r}-{k}").into()), o.clone(), (k < 9).then(|| format!("{}", k + 1)), k == 0, deny).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.answer(r, idx, k as u8);
                        cx.notify();
                    })));
                }
                row = row.child(keys);
            }
            pane = pane.child(row);
        }

        // ── terminals: real shells on the VM
        let alive: Vec<&bramble_proto::SessionInfo> = self.sessions.iter().filter(|s| s.alive).collect();
        pane = pane.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .h(px(26.))
                .px(px(14.))
                .mt(px(10.))
                .border_b_1()
                .border_color(rgb(LINE))
                .child(div().flex().gap(px(10.)).child(small_caps("Terminals", MUTED)).child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{}", alive.len()))))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(keycap("new-shell", "shell".into(), Some("⌘T".into()), false, false).on_click(cx.listener(|this, _, _, cx| {
                            this.spawn_shell();
                            cx.notify();
                        })))
                        .child(keycap("new-claude", "claude".into(), Some("+".into()), false, false).on_click(cx.listener(|this, _, _, cx| {
                            this.spawn_cli("claude");
                            cx.notify();
                        })))
                        .child(keycap("new-agy", "agy".into(), Some("+".into()), false, false).on_click(cx.listener(|this, _, _, cx| {
                            this.spawn_cli("agy");
                            cx.notify();
                        }))),
                ),
        );
        if alive.is_empty() {
            pane = pane.child(div().px(px(16.)).py(px(6.)).text_color(rgb(FAINT)).child("no shells. ⌘T opens one on the VM."));
        }
        for s in alive {
            let id = s.id;
            let sel = self.view == View::Term(id);
            let c = if s.status == AgentStatus::Unknown { 0x34c359 } else { status_color(s.status) };
            let title = self.screens.get(&id).map(|sc| sc.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| s.cwd.replace("/home/herd", "~"));
            pane = pane.child(
                div()
                    .id(ElementId::Name(format!("tm{id}").into()))
                    .flex()
                    .items_center()
                    .h(px(24.))
                    .pl(px(14.))
                    .pr(px(14.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .border_l_2()
                    .border_color(if sel { rgb(ACCENT) } else { alpha(BG, 0.0).into() })
                    .bg(if sel { alpha(PANEL_HI, 1.0) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.go(View::Term(id));
                        cx.notify();
                    }))
                    .child(div().w(px(14.)).flex_none().text_size(px(9.)).text_color(rgb(c)).child("■"))
                    .child(div().w(px(34.)).flex_none().text_color(rgb(FAINT)).child(format!("s{id}")))
                    .child(div().w(px(80.)).flex_none().truncate().text_color(rgb(if sel { 0xf6faf9 } else { FG })).child(s.name.clone()))
                    .child(div().flex_1().truncate().text_color(rgb(MUTED)).child(title))
                    .child(div().w(px(64.)).flex_none().text_color(rgb(FAINT)).flex().justify_end().child(format!("{}×{}", s.cols, s.rows))),
            );
        }

        // ── repos
        let shown = if self.repos_all { self.repos.len() } else { self.repos.len().min(9) };
        pane = pane.child(section("Repos", format!("{} on {}  ·  ↵ starts a task in the marked one", self.repos.len(), self.host)));
        for (n, r) in self.repos.iter().take(shown).enumerate() {
            let picked = n == self.repo_pick;
            pane = pane.child(
                div()
                    .id(ElementId::Name(format!("rp{n}").into()))
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .pl(px(14.))
                    .pr(px(14.))
                    .gap(px(8.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo_pick = n;
                        cx.notify();
                    }))
                    .child(div().w(px(14.)).flex_none().text_color(rgb(ACCENT)).child(if picked { "▸" } else { "" }))
                    .child(div().w(px(130.)).flex_none().truncate().text_color(rgb(if picked { 0xf6faf9 } else { FG })).child(r.name.clone()))
                    .child(div().w(px(96.)).flex_none().truncate().text_color(rgb(MUTED)).child(r.branch.clone()))
                    .child(div().w(px(34.)).flex_none().text_color(rgb(AMBER)).child(if r.dirty > 0 { format!("±{}", r.dirty) } else { String::new() }))
                    .child(div().w(px(46.)).flex_none().text_color(rgb(FAINT)).child(if r.ahead + r.behind > 0 { format!("↑{}↓{}", r.ahead, r.behind) } else { String::new() }))
                    .child(div().flex_1().truncate().text_color(rgb(FAINT)).child(r.last_commit.clone())),
            );
        }
        if self.repos.len() > 9 {
            pane = pane.child(
                div()
                    .id("repos-more")
                    .pl(px(36.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .text_color(rgb(MUTED))
                    .hover(|d| d.text_color(rgb(ACCENT)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.repos_all = !this.repos_all;
                        cx.notify();
                    }))
                    .child(if self.repos_all { "show fewer".to_string() } else { format!("+{} more", self.repos.len() - shown) }),
            );
        }

        // ── ports
        pane = pane.child(section("Listening", format!("{}", self.ports.len())));
        for p in self.ports.iter() {
            pane = pane.child(
                div()
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .pl(px(36.))
                    .pr(px(14.))
                    .gap(px(8.))
                    .child(div().w(px(54.)).flex_none().text_color(rgb(FG)).child(format!(":{}", p.port)))
                    .child(div().w(px(110.)).flex_none().truncate().text_color(rgb(MUTED)).child(p.process.clone()))
                    .child(div().w(px(44.)).flex_none().text_color(rgb(if p.local_only { FAINT } else { AMBER })).child(if p.local_only { "local" } else { "open" }))
                    .child(div().flex_1().truncate().text_color(rgb(FAINT)).child(p.cwd.clone())),
            );
        }
        pane
    }

    fn right(&self, cx: &mut Context<Self>) -> Div {
        if let View::Term(id) = self.view {
            return self.terminal_pane(id, cx);
        }
        if let View::Run(id) = self.view {
            return self.cc_run(id, cx);
        }
        let pane = div().flex_1().min_w_0().h_full().flex().flex_col();
        let View::Run(id) = self.view else {
            let repo = self.repos.get(self.repo_pick);
            let hint = match repo {
                Some(r) => format!("↵ new task in {} · its own worktree, your checkout untouched until you merge", r.name),
                None => "waiting for the repo list…".into(),
            };
            let kind = self.new_kind;
            let chip = |id: &'static str, label: &'static str, on: bool, k: AgentKind, cx: &mut Context<Self>| {
                keycap(id, label.into(), None, on, false).on_click(cx.listener(move |this, _, _, cx| {
                    this.new_kind = k;
                    this.want_focus = Some(true);
                    cx.notify();
                }))
            };
            return pane
                .px(px(28.))
                .pt(px(22.))
                .gap(px(12.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(small_caps("New task", MUTED))
                        .child(div().flex().items_center().gap(px(6.)).child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).mr(px(4.)).child("agent")).child(chip("k-claude", "Claude", kind == AgentKind::Claude, AgentKind::Claude, cx)).child(chip("k-agy", "agy", kind == AgentKind::Agy, AgentKind::Agy, cx))),
                )
                .child(self.composer("", &hint, true))
                .child(
                    div()
                        .mt(px(18.))
                        .font_family(MONO)
                        .text_size(px(11.5))
                        .text_color(rgb(FAINT))
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child("or open the real CLI in a terminal:  + claude  ·  + agy  (Terminals, left)")
                        .child("⌘P processes   ⌘U services   ⌘O files   ⌘\\ hide the left pane"),
                );
        };
        let info = self.runs.iter().find(|r| r.id == id);
        let blocks = self.blocks.get(&id);
        let title = info.map_or("Run".to_string(), |r| r.title.clone());
        let status = info.map_or(AgentStatus::Unknown, |r| r.status);
        let activity = match info {
            Some(r) if !r.activity.is_empty() => r.activity.clone(),
            _ => match status {
                AgentStatus::NeedsYou => "needs you".into(),
                AgentStatus::Working => "working".into(),
                AgentStatus::Idle => "idle".into(),
                AgentStatus::Unknown => String::new(),
            },
        };
        let meta = info.map(|r| format!("{} · {} · {}", r.model, r.cwd.replace("/home/herd", "~"), if r.cost_usd > 0.0 { format!("${:.2}", r.cost_usd) } else { "$0".into() })).unwrap_or_default();

        let mut flow = div().w_full().max_w(px(COL)).flex().flex_col().gap(px(14.)).pt(px(14.)).pb(px(24.));
        match blocks {
            None => {
                flow = flow.child(div().font_family(SERIF).italic().text_color(rgb(MUTED)).child(match &self.conn {
                    Conn::Online => "Opening the transcript…".to_string(),
                    _ => format!("Waiting for {} to answer…", self.host),
                }))
            }
            Some(v) if v.is_empty() => flow = flow.child(div().font_family(SERIF).italic().text_color(rgb(MUTED)).child("Nothing has been said yet.")),
            Some(v) => {
                for (i, b) in v.iter().enumerate() {
                    let tight = i > 0 && matches!((&v[i - 1], b), (Block::Tool { .. }, Block::Tool { .. }));
                    if let Some(e) = self.block(id, i as u32, b, cx) {
                        flow = flow.child(div().mt(px(if tight { -10. } else { 0. })).child(e));
                    }
                }
            }
        }

        let plan = blocks.and_then(|v| v.iter().rev().find_map(|b| if let Block::Plan { items } = b { Some(items) } else { None }));
        let mut plan_el = div();
        if let Some(items) = plan {
            let done = items.iter().filter(|p| p.state == "completed").count();
            let mut l = div().flex().flex_col().gap(px(2.)).py(px(8.)).border_b_1().border_color(rgb(LINE)).font_family(MONO).text_size(px(11.5));
            l = l.child(div().flex().gap_2().child(small_caps("Plan", MUTED)).child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{done}/{}", items.len()))));
            for p in items {
                let (g, c) = match p.state.as_str() {
                    "completed" => ("■", GREEN),
                    "in_progress" => ("▶", AMBER),
                    _ => ("□", FAINT),
                };
                let mut t = div().flex_1().truncate().text_color(rgb(if p.state == "completed" { FAINT } else { 0xcddcd3 })).child(p.text.clone());
                if p.state == "completed" {
                    t = t.line_through();
                }
                l = l.child(div().flex().gap_2().child(div().w(px(14.)).text_size(px(9.)).text_color(rgb(c)).child(g)).child(t));
            }
            plan_el = div().flex_none().px(px(28.)).child(l);
        }

        let working = status == AgentStatus::Working;
        let hint = if working { "↵ send · ⌘. interrupt" } else { "↵ send · ⇧↵ newline" };
        pane.child(
            div()
                .flex_none()
                .px(px(28.))
                .pt(px(16.))
                .pb(px(10.))
                .border_b_1()
                .border_color(rgb(LINE))
                .flex()
                .flex_col()
                .gap(px(5.))
                .child(div().font_family(SERIF).font_weight(FontWeight::SEMIBOLD).text_size(px(21.)).line_height(relative(1.25)).text_color(rgb(0xf6faf9)).child(title))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .font_family(MONO)
                        .text_size(px(11.))
                        .child(div().size(px(7.)).bg(rgb(status_color(status))))
                        .child(div().text_color(rgb(if working { AMBER } else { MUTED })).child(activity))
                        .child(div().text_color(rgb(FAINT)).child(meta)),
                ),
        )
        .child(plan_el)
        .child(div().id("run-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).px(px(28.)).child(flow))
        .child(div().flex_none().px(px(28.)).pb(px(14.)).pt(px(8.)).border_t_1().border_color(rgb(LINE)).child(self.composer("Tell it what to do next.", hint, false)))
    }

    fn block(&self, run: RunId, i: u32, b: &Block, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = |p: &str| ElementId::Name(format!("{p}{run}-{i}").into());
        Some(match b {
            Block::User { text } => div()
                .mt_3()
                .pl_4()
                .border_l_2()
                .border_color(alpha(ACCENT, 0.7))
                .font_family(SERIF)
                .text_size(px(17.))
                .line_height(relative(1.55))
                .text_color(rgb(0xf6faf9))
                .child(text.clone())
                .into_any_element(),
            Block::Text { text } => markdown(text).into_any_element(),
            Block::Thinking { text } => {
                let open = self.expanded.contains(&(run, i));
                let first = text.lines().next().unwrap_or("");
                let mut d = div().id(key("th")).cursor_pointer().flex().flex_col().gap_1().font_family(SERIF).italic().text_size(px(14.5)).line_height(relative(1.6)).text_color(rgb(MUTED)).on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle(run, i);
                    cx.notify();
                }));
                d = d.child(div().flex().gap_2().child(div().not_italic().text_size(px(10.)).text_color(rgb(FAINT)).child(if open { "▾" } else { "▸" })).child(if open { "Thinking".to_string() } else { format!("Thinking · {}…", first.chars().take(72).collect::<String>().trim_end()) }));
                if open {
                    d = d.child(div().pl_4().child(text.clone()));
                }
                d.into_any_element()
            }
            Block::Tool { kind, title, state, output, diff, .. } => {
                let (g, c) = match state {
                    ToolState::Running => ("◌", AMBER),
                    ToolState::Done => ("✓", 0x34c359),
                    ToolState::Failed => ("✕", RED),
                };
                let default_open = diff.is_some() || *state == ToolState::Failed;
                let open = self.expanded.contains(&(run, i)) != default_open;
                let expandable = !output.is_empty() || diff.is_some();
                let mut head = div().id(key("tool")).flex().items_center().gap_3().py(px(2.)).font_family(MONO).text_size(px(12.5));
                if expandable {
                    head = head.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle(run, i);
                        cx.notify();
                    }));
                }
                let head = head
                    .child(div().w(px(12.)).text_color(rgb(c)).child(g))
                    .child(div().w(px(44.)).text_size(px(10.)).text_color(rgb(FAINT)).child(kind.to_uppercase()))
                    .child(div().flex_1().truncate().text_color(rgb(0xcddcd3)).child(title.clone()))
                    .children(expandable.then(|| div().text_size(px(10.)).text_color(rgb(FAINT)).child(if open { "▾" } else { "▸" })));
                let mut d = div().flex().flex_col().gap_1().child(head);
                if open {
                    if let Some(df) = diff {
                        d = d.child(diff_view(df));
                    }
                    if !output.is_empty() {
                        let mut o = div().ml(px(24.)).px_3().py_2().rounded_md().bg(rgb(PANEL)).font_family(MONO).text_size(px(11.5)).text_color(rgb(if *state == ToolState::Failed { 0xff9993 } else { MUTED })).overflow_hidden();
                        for l in output.lines().take(14) {
                            o = o.child(div().h(px(18.)).whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.to_string() }));
                        }
                        d = d.child(o);
                    }
                }
                d.into_any_element()
            }
            Block::Ask { title, detail, options, answered } => {
                let mut btns = div().flex().flex_wrap().gap_2().pt_2();
                for (k, o) in options.iter().enumerate() {
                    let deny = matches!(o.to_lowercase().as_str(), "deny" | "reject" | "no");
                    let chosen = *answered == Some(k as u8);
                    let b = keycap(ElementId::Name(format!("ask{run}-{i}-{k}").into()), o.clone(), answered.is_none().then(|| format!("{}", k + 1)), chosen || (answered.is_none() && k == 0), deny);
                    btns = btns.child(if answered.is_some() {
                        b.opacity(if chosen { 1.0 } else { 0.35 })
                    } else {
                        b.on_click(cx.listener(move |this, _, _, cx| {
                            this.answer(run, i, k as u8);
                            cx.notify();
                        }))
                    });
                }
                div()
                    .my_2()
                    .pl_4()
                    .border_l_2()
                    .border_color(if answered.is_some() { hs(LINE) } else { alpha(RED, 0.8) })
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(small_caps(if answered.is_some() { "Decided" } else { "Needs you" }, if answered.is_some() { FAINT } else { RED }))
                    .child(div().font_family(SERIF).font_weight(FontWeight::SEMIBOLD).text_size(px(18.)).text_color(rgb(0xf6faf9)).child(title.clone()))
                    .children((!detail.is_empty()).then(|| div().font_family(MONO).text_size(px(12.)).text_color(rgb(MUTED)).child(detail.clone())))
                    .child(btns)
                    .into_any_element()
            }
            Block::Plan { .. } => return None, // pinned above the page instead
            Block::Notice { text, error } => div().font_family(MONO).text_size(px(12.)).text_color(rgb(if *error { 0xff9993 } else { MUTED })).child(text.clone()).into_any_element(),
            Block::TurnEnd { cost_usd, duration_ms } => div()
                .flex()
                .items_center()
                .gap_3()
                .my_2()
                .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
                .child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{:.1}s · ${:.3}", *duration_ms as f32 / 1000.0, cost_usd)))
                .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
                .into_any_element(),
        })
    }
}

fn diff_view(f: &FileDiff) -> Div {
    let mut d = div().ml(px(24.)).rounded_md().bg(rgb(PANEL)).overflow_hidden().font_family(MONO).text_size(px(12.)).child(
        div()
            .flex()
            .justify_between()
            .px_3()
            .py(px(6.))
            .border_b_1()
            .border_color(rgb(LINE))
            .text_color(rgb(MUTED))
            .child(f.path.clone())
            .child(div().flex().gap_2().child(div().text_color(rgb(GREEN)).child(format!("+{}", f.added))).child(div().text_color(rgb(RED)).child(format!("−{}", f.removed)))),
    );
    for h in &f.hunks {
        d = d.child(div().px_3().py(px(3.)).text_color(rgb(FAINT)).child(h.header.clone()));
        for (tag, text) in &h.lines {
            let (bg, fg, mark) = match tag {
                '+' => (Some(alpha(GREEN, 0.11)), 0xb5ccba, "+"),
                '-' => (Some(alpha(RED, 0.12)), 0xff9993, "−"),
                _ => (None, MUTED, " "),
            };
            let mut l = div().flex().h(px(19.)).px_3().whitespace_nowrap().text_color(rgb(fg)).child(div().w(px(14.)).flex_none().text_color(rgb(FAINT)).child(mark)).child(if text.is_empty() { " ".to_string() } else { text.clone() });
            if let Some(b) = bg {
                l = l.bg(b);
            }
            d = d.child(l);
        }
    }
    d
}
