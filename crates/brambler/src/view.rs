//! Drawing. Two surfaces: the Board (what needs me) and the Run (one
//! transcript, typeset like a page). Prose is serif and warm; machine things
//! (tools, paths, diffs) are mono and quiet; colour carries meaning only.

use bramble_proto::*;
use gpui_kit::*;

use crate::doc::{self, Inline, Mark, Md};
use crate::{Brambler, Conn, View};

pub const BG: u32 = 0x0e0f13;
pub const FG: u32 = 0xd8dae0;
const PANEL: u32 = 0x14161c;
const PANEL_HI: u32 = 0x1c1f27;
const LINE: u32 = 0x23262f;
const MUTED: u32 = 0x7d8290;
const FAINT: u32 = 0x4b5060;
const PROSE: u32 = 0xdcd7cf; // warm, so long reading doesn't feel clinical
const ACCENT: u32 = 0xc77dff;
const GREEN: u32 = 0x7bd88f;
const AMBER: u32 = 0xf5c46b;
const RED: u32 = 0xff6b81;
const SERIF: &str = "Charter";
const MONO: &str = "Menlo";
const COL: f32 = 700.0; // reading measure
const INSET: f32 = 44.0; // clears the traffic lights

fn hs(c: u32) -> Hsla {
    rgb(c).into()
}

fn alpha(c: u32, a: f32) -> Hsla {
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
            Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::SEMIBOLD), color: Some(hs(0xf1ede6)), ..Default::default() },
            Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
            Mark::Code => HighlightStyle { color: Some(hs(0xe6bdff)), background_color: Some(hs(PANEL_HI)), ..Default::default() },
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

fn small_caps(text: &str, color: u32) -> Div {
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
                div().mt(px(top + 8.)).font_family(SERIF).font_weight(FontWeight::SEMIBOLD).text_size(px(sz)).text_color(rgb(0xf1ede6)).child(styled(&t))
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
                let mut b = div().mt(px(8.)).rounded_md().bg(rgb(PANEL)).px_4().py_3().font_family(MONO).text_size(px(12.5)).text_color(rgb(0xc9ccd4)).overflow_hidden();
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

fn pill(id: impl Into<ElementId>, label: String, hint: Option<String>, accent: bool, danger: bool) -> Stateful<Div> {
    let mut d = div()
        .id(id)
        .flex()
        .items_center()
        .gap_2()
        .px(px(14.))
        .py(px(6.))
        .rounded_full()
        .border_1()
        .border_color(if accent { alpha(ACCENT, 0.6) } else { hs(LINE) })
        .bg(if accent { alpha(ACCENT, 0.12) } else { alpha(PANEL, 1.0) })
        .text_size(px(13.))
        .text_color(rgb(FG))
        .cursor_pointer()
        .hover(move |d| d.border_color(rgb(if danger { RED } else { ACCENT })).bg(alpha(if danger { RED } else { ACCENT }, 0.14)))
        .child(label);
    if let Some(h) = hint {
        d = d.child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).child(h));
    }
    d
}

impl Brambler {
    fn toggle(&mut self, run: RunId, i: u32) {
        if !self.expanded.remove(&(run, i)) {
            self.expanded.insert((run, i));
        }
    }

    pub(crate) fn toast_view(&self, text: String, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("toast")
            .absolute()
            .bottom(px(24.))
            .right(px(24.))
            .max_w(px(360.))
            .px_4()
            .py_3()
            .rounded_lg()
            .bg(rgb(PANEL_HI))
            .border_1()
            .border_color(alpha(RED, 0.6))
            .text_size(px(13.))
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.toast = None;
                cx.notify();
            }))
            .child(text)
    }

    fn conn_line(&self) -> (u32, String) {
        match &self.conn {
            Conn::Online => (GREEN, if self.demo { "demo data, not connected".into() } else { format!("{} · live", if self.server.is_empty() { &self.host } else { &self.server }) }),
            Conn::Connecting => (AMBER, format!("reaching {}…", self.host)),
            Conn::Lost(_) => (RED, format!("lost {}, reconnecting. Your runs keep going there.", self.host)),
        }
    }

    // ───────────────────────── composer ─────────────────────────

    fn composer(&self, placeholder: &str, hint: &str, big: bool) -> Div {
        let empty = self.draft.is_empty();
        let text: StyledText = if empty {
            StyledText::new(placeholder.to_string()).with_highlights([(0..placeholder.len(), HighlightStyle { color: Some(hs(FAINT)), ..Default::default() })])
        } else {
            let t = format!("{}▎", self.draft);
            let n = self.draft.len();
            let len = t.len();
            StyledText::new(t).with_highlights([(n..len, HighlightStyle { color: Some(hs(ACCENT)), ..Default::default() })])
        };
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .rounded(px(16.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(if empty { hs(LINE) } else { alpha(ACCENT, 0.45) })
                    .px(px(20.))
                    .py(px(if big { 18. } else { 14. }))
                    .min_h(px(if big { 84. } else { 48. }))
                    .font_family(SERIF)
                    .text_size(px(if big { 19. } else { 16. }))
                    .line_height(relative(1.55))
                    .text_color(rgb(PROSE))
                    .child(text),
            )
            .child(div().px_2().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).child(hint.to_string()))
    }

    // ───────────────────────── board ─────────────────────────

    pub(crate) fn board(&self, cx: &mut Context<Self>) -> AnyElement {
        struct Item {
            run: Option<RunId>,
            title: String,
            sub: String,
            lane: usize,
            status: AgentStatus,
            activity: String,
            stats: Option<(u32, u32, u32)>,
            cost: f32,
        }
        let mut items: Vec<Item> = Vec::new();
        for t in &self.tasks {
            let lead = t.runs.first().and_then(|id| self.runs.iter().find(|r| r.id == *id));
            items.push(Item {
                run: lead.map(|r| r.id),
                title: t.title.clone(),
                sub: format!("{} · {}", t.repo, t.branch),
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
        let need = items.iter().filter(|i| i.lane == 0).count();
        let work = items.iter().filter(|i| i.lane == 1).count();
        let (dot, line) = self.conn_line();
        let summary = match (need, work) {
            (0, 0) => String::new(),
            (n, 0) => format!("{n} need you"),
            (0, w) => format!("{w} working"),
            (n, w) => format!("{n} need you · {w} working"),
        };

        let repo = self.repos.get(self.repo_pick);
        let hint = match repo {
            Some(r) => format!("↵ new task in {} (its own worktree)   ⇧↵ newline", r.name),
            None => "waiting for the repo list…".into(),
        };
        let mut lanes = div().flex().flex_col().gap(px(30.));
        for (lane, (name, color)) in [("Needs you", RED), ("Working", AMBER), ("Review", ACCENT), ("Done", MUTED)].into_iter().enumerate().map(|(i, x)| (i, x)) {
            let here: Vec<&Item> = items.iter().filter(|i| i.lane == lane).collect();
            if here.is_empty() {
                continue;
            }
            let mut rows = div().flex().flex_col();
            for (n, it) in here.iter().enumerate() {
                let run = it.run;
                let mut row = div()
                    .id(ElementId::Name(format!("item{lane}-{n}").into()))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .py(px(14.))
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .cursor_pointer()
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
                            .gap_3()
                            .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(status_color(it.status))))
                            .child(div().flex_1().truncate().font_family(SERIF).text_size(px(18.)).text_color(rgb(0xece8e0)).child(it.title.clone()))
                            .children(it.stats.map(|(a, r, f)| {
                                div()
                                    .flex()
                                    .gap_2()
                                    .font_family(MONO)
                                    .text_size(px(12.))
                                    .children((a > 0).then(|| div().text_color(rgb(GREEN)).child(format!("+{a}"))))
                                    .children((r > 0).then(|| div().text_color(rgb(RED)).child(format!("−{r}"))))
                                    .child(div().text_color(rgb(FAINT)).child(format!("{f} file{}", if f == 1 { "" } else { "s" })))
                            })),
                    )
                    .child(
                        div()
                            .pl(px(19.))
                            .flex()
                            .gap_2()
                            .font_family(MONO)
                            .text_size(px(12.))
                            .text_color(rgb(MUTED))
                            .child(it.sub.clone())
                            .children((!it.activity.is_empty()).then(|| div().text_color(rgb(AMBER)).child(format!("· {}", it.activity))))
                            .children((it.cost > 0.0).then(|| div().text_color(rgb(FAINT)).child(format!("· ${:.2}", it.cost)))),
                    );
                // The question itself, answerable here.
                if let Some((idx, Block::Ask { title, detail, options, .. })) = run.and_then(|r| self.pending_ask(r)) {
                    let r = run.unwrap();
                    let mut btns = div().flex().gap_2().pt_1();
                    for (k, o) in options.iter().enumerate() {
                        let deny = matches!(o.to_lowercase().as_str(), "deny" | "reject" | "no");
                        btns = btns.child(
                            pill(ElementId::Name(format!("ask{r}-{k}").into()), o.clone(), (lane == 0 && n == 0 && k < 9).then(|| format!("⌘{}", k + 1)), k == 0, deny).on_click(
                                cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.answer(r, idx, k as u8);
                                    cx.notify();
                                }),
                            ),
                        );
                    }
                    row = row.child(
                        div()
                            .ml(px(19.))
                            .mt_1()
                            .pl_4()
                            .border_l_2()
                            .border_color(alpha(RED, 0.7))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().font_family(SERIF).text_size(px(16.)).text_color(rgb(PROSE)).child(title.clone()))
                            .child(div().font_family(MONO).text_size(px(12.)).text_color(rgb(MUTED)).child(detail.clone()))
                            .child(btns),
                    );
                }
                rows = rows.child(row);
            }
            lanes = lanes.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(div().flex().items_center().gap_2().child(div().size(px(6.)).rounded_full().bg(rgb(color))).child(small_caps(name, MUTED)).child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{}", here.len()))))
                    .child(rows),
            );
        }

        let empty = items.is_empty();
        let empty_note = match &self.conn {
            Conn::Online => "Nothing is running. Describe something above and bramble will give it its own worktree.".to_string(),
            Conn::Connecting => format!("Reaching {}…", self.host),
            Conn::Lost(_) => format!("Lost the connection to {}. Reconnecting; anything already running keeps going there.", self.host),
        };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .window_control_area(WindowControlArea::Drag)
                    .pt(px(INSET))
                    .px(px(56.))
                    .pb(px(20.))
                    .child(div().max_w(px(880.)).flex().items_end().justify_between().child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(div().font_family(SERIF).italic().text_size(px(34.)).text_color(rgb(ACCENT)).child("bramble"))
                            .child(div().flex().items_center().gap_2().text_size(px(12.)).text_color(rgb(MUTED)).child(div().size(px(6.)).rounded_full().bg(rgb(dot))).child(line)),
                    ).child(div().font_family(SERIF).italic().text_size(px(15.)).text_color(rgb(MUTED)).child(summary))),
            )
            .child(
                div().id("board-scroll").flex_1().min_h_0().overflow_y_scroll().px(px(56.)).pb(px(40.)).child(
                    div()
                        .max_w(px(880.))
                        .flex()
                        .flex_col()
                        .gap(px(34.))
                        .child(
                            div()
                                .id("repo-chip-row")
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(small_caps("Start something", MUTED))
                                .child(self.composer("What should we work on?", &hint, true))
                                .children((self.repos.len() > 1).then(|| {
                                    pill("repo-next", format!("in {}", repo.map_or("…", |r| r.name.as_str())), Some("change".into()), false, false)
                                        .w(px(190.))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.repo_pick = (this.repo_pick + 1) % this.repos.len().max(1);
                                            cx.notify();
                                        }))
                                })),
                        )
                        .child(if empty { div().font_family(SERIF).italic().text_size(px(16.)).line_height(relative(1.6)).text_color(rgb(MUTED)).child(empty_note) } else { lanes }),
                ),
            )
            .into_any_element()
    }

    // ───────────────────────── run ─────────────────────────

    pub(crate) fn run_view(&self, id: RunId, cx: &mut Context<Self>) -> AnyElement {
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
        let meta = info.map(|r| format!("{} · {}", r.model, r.cwd.rsplit('/').next().unwrap_or(""))).unwrap_or_default();
        let cost = info.filter(|r| r.cost_usd > 0.0).map(|r| format!("${:.2}", r.cost_usd)).unwrap_or_default();

        let mut flow = div().w_full().max_w(px(COL)).mx_auto().flex().flex_col().gap(px(14.)).pt_4().pb(px(28.));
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

        // The plan stays in view, quietly, above the page.
        let plan = blocks.and_then(|v| v.iter().rev().find_map(|b| if let Block::Plan { items } = b { Some(items) } else { None }));
        let mut plan_el = div();
        if let Some(items) = plan {
            let done = items.iter().filter(|p| p.state == "completed").count();
            let mut l = div().w_full().max_w(px(COL)).mx_auto().flex().flex_col().gap(px(3.)).py_2().border_y_1().border_color(rgb(LINE));
            l = l.child(div().flex().gap_2().child(small_caps("Plan", MUTED)).child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{done}/{}", items.len()))));
            for p in items {
                let (g, c) = match p.state.as_str() {
                    "completed" => ("●", GREEN),
                    "in_progress" => ("◐", AMBER),
                    _ => ("○", FAINT),
                };
                let mut t = div().flex_1().truncate().text_size(px(13.)).text_color(rgb(if p.state == "completed" { FAINT } else { 0xb9bcc6 })).child(p.text.clone());
                if p.state == "completed" {
                    t = t.line_through();
                }
                l = l.child(div().flex().gap_2().child(div().w(px(14.)).text_size(px(11.)).text_color(rgb(c)).child(g)).child(t));
            }
            plan_el = div().flex_none().px(px(40.)).child(l);
        }

        let working = status == AgentStatus::Working;
        let hint = if working { "↵ send · ⌘. interrupt · esc back" } else { "↵ send · ⇧↵ newline · esc back" };

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_none()
                    .window_control_area(WindowControlArea::Drag)
                    .pt(px(INSET))
                    .px(px(40.))
                    .pb(px(10.))
                    .child(
                        div()
                            .w_full()
                            .max_w(px(COL))
                            .mx_auto()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .id("back")
                                    .cursor_pointer()
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .hover(|d| d.text_color(rgb(ACCENT)))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.go(View::Board);
                                        cx.notify();
                                    }))
                                    .child("‹ Board"),
                            )
                            .child(div().font_family(SERIF).font_weight(FontWeight::SEMIBOLD).text_size(px(23.)).line_height(relative(1.25)).text_color(rgb(0xf1ede6)).child(title))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .text_size(px(12.))
                                    .child(div().size(px(6.)).rounded_full().bg(rgb(status_color(status))))
                                    .child(div().text_color(rgb(if working { AMBER } else { MUTED })).child(activity))
                                    .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(meta))
                                    .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(cost)),
                            ),
                    ),
            )
            .child(plan_el)
            .child(div().id("run-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).px(px(40.)).child(flow))
            .child(div().flex_none().px(px(40.)).pb(px(22.)).pt_2().child(div().w_full().max_w(px(COL)).mx_auto().child(self.composer("Tell it what to do next…", hint, false))))
            .into_any_element()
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
                .text_color(rgb(0xf1ede6))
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
                    ToolState::Done => ("✓", 0x5aa66f),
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
                    .child(div().flex_1().truncate().text_color(rgb(0xb9bcc6)).child(title.clone()))
                    .children(expandable.then(|| div().text_size(px(10.)).text_color(rgb(FAINT)).child(if open { "▾" } else { "▸" })));
                let mut d = div().flex().flex_col().gap_1().child(head);
                if open {
                    if let Some(df) = diff {
                        d = d.child(diff_view(df));
                    }
                    if !output.is_empty() {
                        let mut o = div().ml(px(24.)).px_3().py_2().rounded_md().bg(rgb(PANEL)).font_family(MONO).text_size(px(11.5)).text_color(rgb(if *state == ToolState::Failed { 0xffa3b0 } else { MUTED })).overflow_hidden();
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
                    let b = pill(ElementId::Name(format!("ask{run}-{i}-{k}").into()), o.clone(), answered.is_none().then(|| format!("⌘{}", k + 1)), chosen || (answered.is_none() && k == 0), deny);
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
                    .child(div().font_family(SERIF).font_weight(FontWeight::SEMIBOLD).text_size(px(18.)).text_color(rgb(0xf1ede6)).child(title.clone()))
                    .children((!detail.is_empty()).then(|| div().font_family(MONO).text_size(px(12.)).text_color(rgb(MUTED)).child(detail.clone())))
                    .child(btns)
                    .into_any_element()
            }
            Block::Plan { .. } => return None, // pinned above the page instead
            Block::Notice { text, error } => div().font_family(MONO).text_size(px(12.)).text_color(rgb(if *error { 0xffa3b0 } else { MUTED })).child(text.clone()).into_any_element(),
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
                '+' => (Some(alpha(GREEN, 0.11)), 0xa6e3b5, "+"),
                '-' => (Some(alpha(RED, 0.12)), 0xffa3b0, "−"),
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
