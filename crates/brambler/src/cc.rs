//! An agent run drawn the way Claude Code (and agy) draw it in a terminal,
//! but natively: ⏺ bullets, Tool(arg) with ⎿ results, numbered diffs, the
//! boxed permission prompt, ✻ status line and the > input box.

use bramble_proto::{AgentKind, AgentStatus, Block, FileDiff, PlanItem, RunId, ToolState};
use gpui_kit::component::input::Textarea;
use gpui_kit::*;

use crate::doc::{self, Inline, Mark, Md};
use crate::view::{STEEL, alpha, hs, ACCENT, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, RED};
use crate::{Brambler, Conn, View};

const SIZE: f32 = 13.0;
const LH: f32 = 20.0;
const ORANGE: u32 = 0xd77757; // Claude's spinner colour
const CODE: u32 = 0xe0a878; // inline code, Caelestia tertiary
pub(crate) const ADD_BG: u32 = 0x233a1e;
pub(crate) const DEL_BG: u32 = 0x4d1a1a;

fn mono() -> Div {
    div().font_family(MONO).text_size(px(SIZE)).line_height(px(LH))
}

/// "⏺ " gutter + content, the shape of every Claude Code entry.
fn entry(mark: &str, color: u32, body: impl IntoElement) -> Div {
    // drawn marks, never text glyphs: a dot for messages/tools, a star for thinking
    let m: AnyElement = match mark {
        "star" => crate::view::icon("asterisk", 13., color).into_any_element(),
        _ => div().size(px(8.)).rounded_full().bg(rgb(color)).into_any_element(),
    };
    mono().flex().child(div().w(px(22.)).h(px(LH)).flex_none().flex().items_center().child(m)).child(div().flex_1().min_w_0().child(body))
}

/// "  ⎿  " result line(s) under a tool.
fn result(body: impl IntoElement) -> Div {
    mono()
        .flex()
        .pl(px(22.))
        .child(div().w(px(36.)).flex_none().pl(px(4.)).child(div().mt(px(3.)).w(px(10.)).h(px(9.)).border_l_1().border_b_1().border_color(rgb(FAINT))))
        .child(div().flex_1().min_w_0().child(body))
}

fn inline(i: &Inline) -> StyledText {
    let hl = i.spans.iter().map(|(r, m)| {
        (
            r.clone(),
            match m {
                Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() },
                Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
                Mark::Code => HighlightStyle { color: Some(hs(CODE)), ..Default::default() },
                Mark::Link => HighlightStyle { color: Some(hs(STEEL)), underline: Some(UnderlineStyle { thickness: px(1.), color: Some(alpha(ACCENT, 0.6)), wavy: false }), ..Default::default() },
            },
        )
    });
    StyledText::new(i.text.clone()).with_highlights(hl)
}

/// Markdown the way a terminal shows it: same font, weight and colour only.
fn md(src: &str) -> Div {
    let mut col = div().w_full().min_w_0().flex().flex_col().text_color(rgb(FG));
    let mut first = true;
    for m in doc::parse(src) {
        let gap = if first { 0. } else { LH * 0.5 };
        first = false;
        col = col.child(match m {
            Md::Heading(_, t) => div().mt(px(gap)).font_weight(FontWeight::BOLD).child(inline(&t)),
            Md::Para(t) => div().mt(px(gap)).child(inline(&t)),
            Md::Item(d, n, t) => div()
                .pl(px(d as f32 * 16.))
                .flex()
                .child(div().w(px(22.)).flex_none().text_color(rgb(MUTED)).child(match n {
                    Some(n) => format!("{n}."),
                    None => "-".into(),
                }))
                .child(div().flex_1().min_w_0().child(inline(&t))),
            Md::Quote(t) => div().mt(px(gap)).pl(px(12.)).border_l_2().border_color(rgb(LINE)).text_color(rgb(MUTED)).italic().child(inline(&t)),
            Md::Code(s) => {
                let mut b = div().mt(px(gap)).pl(px(12.)).flex().flex_col().text_color(rgb(0xcdbfb3));
                for l in s.lines() {
                    b = b.child(div().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.to_string() }));
                }
                b
            }
            Md::Rule => div().mt(px(gap)).h(px(1.)).bg(rgb(LINE)),
        });
    }
    col
}

/// Tool name and argument as Claude Code prints them: Update(src/x.rs).
fn tool_head(kind: &str, title: &str, detail: &str) -> (String, String) {
    let (verb, rest) = title.split_once(' ').unwrap_or((title, ""));
    let name = match kind {
        "edit" => "Update".to_string(),
        "write" => "Write".into(),
        "read" => "Read".into(),
        "bash" => "Bash".into(),
        "search" => "Search".into(),
        "fetch" => "Fetch".into(),
        "task" => "Task".into(),
        _ => verb.to_string(),
    };
    let mut arg = if !detail.is_empty() && kind == "bash" { detail.to_string() } else { rest.to_string() };
    if kind == "bash" {
        arg = arg.strip_prefix("Run ").unwrap_or(&arg).to_string();
    }
    (name, arg)
}

/// Numbered diff like Claude Code's Update result.
pub(crate) fn diff(f: &FileDiff) -> Div {
    let mut d = div().flex().flex_col().pl(px(58.)).font_family(MONO).text_size(px(12.5)).line_height(px(19.));
    for h in &f.hunks {
        // "@@ -118,7 +118,11 @@" → starting line numbers
        let nums: Vec<u32> = h.header.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
        let (mut old, mut new) = (nums.first().copied().unwrap_or(1), nums.get(2).copied().unwrap_or(1));
        for (tag, text) in &h.lines {
            let (n, bg, mark, fg) = match tag {
                '+' => {
                    new += 1;
                    (new - 1, Some(ADD_BG), "+", FG)
                }
                '-' => {
                    old += 1;
                    (old - 1, Some(DEL_BG), "-", FG)
                }
                _ => {
                    old += 1;
                    new += 1;
                    (new - 1, None, " ", MUTED)
                }
            };
            let mut l = div()
                .flex()
                .whitespace_nowrap()
                .text_color(rgb(fg))
                .child(div().w(px(44.)).flex_none().pr(px(8.)).flex().justify_end().text_color(rgb(FAINT)).child(n.to_string()))
                .child(div().w(px(16.)).flex_none().child(mark))
                .child(if text.is_empty() { " ".to_string() } else { text.replace('\t', "    ") });
            if let Some(b) = bg {
                l = l.bg(rgb(b));
            }
            d = d.child(l);
        }
    }
    d
}

fn todos(items: &[PlanItem]) -> Div {
    let mut d = div().flex().flex_col();
    for p in items {
        let (done, c, strike, bold) = match p.state.as_str() {
            "completed" => (true, FAINT, true, false),
            "in_progress" => (false, FG, false, true),
            _ => (false, MUTED, false, false),
        };
        let boxm = div().mt(px(4.)).size(px(11.)).flex_none().flex().items_center().justify_center().border_1().border_color(rgb(c)).children(done.then(|| crate::view::icon("check", 9., c)));
        let mut t = div().flex().gap(px(8.)).text_color(rgb(c)).child(boxm);
        let mut txt = div().child(p.text.clone());
        if strike {
            txt = txt.line_through();
        }
        if bold {
            txt = txt.font_weight(FontWeight::BOLD);
        }
        t = t.child(txt);
        d = d.child(t);
    }
    d
}

impl Brambler {
    fn cc_block(&self, run: RunId, i: u32, b: &Block, pending: Option<u32>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = |p: &str| ElementId::Name(format!("{p}{run}-{i}").into());
        Some(match b {
            Block::User { text } => mono()
                .flex()
                .px(px(6.))
                .py(px(2.))
                .bg(rgb(0x121212))
                .text_color(rgb(MUTED))
                .child(div().w(px(16.)).flex_none().child(">"))
                .child(div().flex_1().min_w_0().text_color(rgb(FG)).child(text.clone()))
                .into_any_element(),
            Block::Text { text } => entry("dot", FG, md(text)).into_any_element(),
            Block::Thinking { text } => {
                let open = self.expanded.contains(&(run, i));
                let mut d = div().id(key("th")).cursor_pointer().flex().flex_col().on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle(run, i);
                    cx.notify();
                }));
                d = d.child(entry("star", FAINT, div().italic().text_color(rgb(FAINT)).child(if open { "Thinking..." } else { "Thinking... (click to expand)" })));
                if open {
                    d = d.child(mono().pl(px(22.)).italic().text_color(rgb(FAINT)).child(text.clone()));
                }
                d.into_any_element()
            }
            Block::Tool { kind, title, detail, state, output, diff: df, .. } => {
                let (name, arg) = tool_head(kind, title, detail);
                let dot = match state {
                    ToolState::Running => MUTED,
                    ToolState::Done => GREEN,
                    ToolState::Failed => RED,
                };
                let head = div().flex().child(div().font_weight(FontWeight::BOLD).child(name)).children((!arg.is_empty()).then(|| div().text_color(rgb(FG)).child(format!("({arg})"))));
                let mut d = div().flex().flex_col().child(entry("dot", dot, head));
                let open = self.expanded.contains(&(run, i));
                let lines: Vec<&str> = output.lines().collect();
                if let Some(f) = df {
                    d = d.child(result(div().text_color(rgb(MUTED)).child(format!(
                        "Updated {} with {} addition{} and {} removal{}",
                        f.path,
                        f.added,
                        if f.added == 1 { "" } else { "s" },
                        f.removed,
                        if f.removed == 1 { "" } else { "s" }
                    ))));
                    d = d.child(diff(f));
                } else if *state == ToolState::Running {
                    d = d.child(result(div().text_color(rgb(FAINT)).child("Running...")));
                } else if kind == "read" && !lines.is_empty() {
                    d = d.child(result(div().text_color(rgb(MUTED)).child(format!("Read {} lines", lines.len()))));
                } else if !lines.is_empty() {
                    let fail = *state == ToolState::Failed;
                    let show = if open || fail { lines.len().min(200) } else { lines.len().min(4) };
                    let mut o = div().flex().flex_col().text_color(rgb(if fail { 0xff8a80 } else { MUTED }));
                    for l in &lines[..show] {
                        o = o.child(div().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.replace('\t', "    ") }));
                    }
                    if lines.len() > show {
                        o = o.child(
                            div()
                                .id(key("more"))
                                .cursor_pointer()
                                .text_color(rgb(FAINT))
                                .hover(|d| d.text_color(rgb(FG)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.toggle(run, i);
                                    cx.notify();
                                }))
                                .child(format!("... +{} lines (click to expand)", lines.len() - show)),
                        );
                    }
                    d = d.child(result(o));
                }
                d.into_any_element()
            }
            Block::Ask { title, detail, options, answered } => {
                if let Some(a) = answered {
                    return Some(
                        result(div().text_color(rgb(FAINT)).child(format!("{} -> {}", title, options.get(*a as usize).cloned().unwrap_or_default()))).into_any_element(),
                    );
                }
                let live = pending == Some(i);
                let mut opts = div().flex().flex_col().mt(px(LH * 0.5));
                for (k, o) in options.iter().enumerate() {
                    let sel = live && self.ask_sel == k;
                    opts = opts.child(
                        div()
                            .id(ElementId::Name(format!("ao{run}-{i}-{k}").into()))
                            .flex()
                            .cursor_pointer()
                            .text_color(rgb(if sel { ACCENT } else { FG }))
                            .hover(|d| d.text_color(rgb(ACCENT)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.answer(run, i, k as u8);
                                cx.notify();
                            }))
                            .child(div().w(px(18.)).flex_none().flex().items_center().h(px(LH)).children(sel.then(|| crate::view::icon("chevron-right", 13., ACCENT))))
                            .child(format!("{}. {}", k + 1, o)),
                    );
                }
                mono()
                    .flex()
                    .flex_col()
                    .px(px(14.))
                    .py(px(10.))
                    .border_1()
                    .rounded(px(5.))
                    .border_color(rgb(ACCENT))
                    .child(div().font_weight(FontWeight::BOLD).text_color(rgb(FG)).child(title.clone()))
                    .children((!detail.is_empty()).then(|| div().mt(px(LH * 0.5)).pl(px(16.)).text_color(rgb(FG)).child(detail.clone())))
                    .child(div().mt(px(LH * 0.5)).text_color(rgb(FG)).child("Do you want to proceed?"))
                    .child(opts)
                    .into_any_element()
            }
            Block::Plan { items } => div().flex().flex_col().child(entry("dot", GREEN, div().font_weight(FontWeight::BOLD).child("Update Todos"))).child(result(todos(items))).into_any_element(),
            Block::Notice { text, error } => result(div().text_color(rgb(if *error { RED } else { MUTED })).child(text.clone())).into_any_element(),
            Block::TurnEnd { cost_usd, duration_ms } => mono()
                .pl(px(22.))
                .text_size(px(11.5))
                .text_color(rgb(0x3a3633))
                .child(format!("done in {:.1}s · ${:.3}", *duration_ms as f32 / 1000.0, cost_usd))
                .into_any_element(),
        })
    }

    pub(crate) fn cc_run(&self, id: RunId, cx: &mut Context<Self>) -> Div {
        let info = self.runs.iter().find(|r| r.id == id);
        let blocks = self.blocks.get(&id);
        let agy = info.map_or(false, |r| r.kind == AgentKind::Agy);
        let status = info.map_or(AgentStatus::Unknown, |r| r.status);
        let pending = self.pending_ask(id).map(|(i, _)| i);
        let cwd = info.map(|r| r.cwd.replace("/home/herd", "~")).unwrap_or_default();
        let model = info.map(|r| r.model.clone()).unwrap_or_default();

        let mut flow = div().w_full().flex().flex_col().gap(px(LH * 0.6)).pt(px(14.)).pb(px(18.));
        // the welcome box Claude Code opens with
        flow = flow.child(
            mono()
                .flex()
                .flex_col()
                .px(px(14.))
                .py(px(8.))
                .mb(px(6.))
                .border_1()
                .rounded(px(5.))
                .border_color(rgb(if agy { 0xf0d9a0 } else { ORANGE }))
                .child(div().flex().gap(px(8.)).child(crate::view::icon("asterisk", 14., if agy { 0xf0d9a0 } else { ORANGE })).child(div().font_weight(FontWeight::BOLD).text_color(rgb(FG)).child(if agy { "agy" } else { "Claude Code" })).child(div().text_color(rgb(FAINT)).child(format!("· run r{id} on {}", self.host))))
                .child(div().pl(px(22.)).text_color(rgb(MUTED)).child(format!("cwd: {cwd}")))
                .children((!model.is_empty()).then(|| div().pl(px(22.)).text_color(rgb(MUTED)).child(format!("model: {model}")))),
        );
        match blocks {
            None => flow = flow.child(mono().text_color(rgb(FAINT)).child(if self.conn == Conn::Online { "opening transcript..." } else { "waiting for the server..." })),
            Some(v) => {
                for (i, b) in v.iter().enumerate() {
                    if let Some(e) = self.cc_block(id, i as u32, b, pending, cx) {
                        flow = flow.child(e);
                    }
                }
            }
        }

        // ✻ status line, the input box, and the hint row
        let working = status == AgentStatus::Working;
        let activity = info.map(|r| r.activity.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| "Working".into());
        let elapsed = info.map(|r| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            now.saturating_sub(r.started_at)
        });
        let empty = self.draft.is_empty();
        let bottom = div()
            .flex_none()
            .px(px(20.))
            .pb(px(10.))
            .pt(px(6.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(working.then(|| {
                mono()
                    .flex()
                    .gap(px(8.))
                    .child(crate::view::icon("asterisk", 14., ORANGE))
                    .child(div().text_color(rgb(ORANGE)).child(format!("{activity}...")))
                    .child(div().text_color(rgb(FAINT)).child(format!("({}s · esc to interrupt)", elapsed.unwrap_or(0))))
            }))
            .child(
                mono()
                    .flex()
                    .items_start()
                    .px(px(10.))
                    .py(px(6.))
                    .border_1()
                    .rounded(px(5.))
                    .border_color(rgb(if empty { LINE } else { MUTED }))
                    .child(div().w(px(18.)).flex_none().text_color(rgb(MUTED)).child(">"))
                    .child(div().flex_1().min_w_0().text_color(rgb(FG)).child(Textarea::new(&self.composer).appearance(false))),
            )
            .child(
                mono()
                    .flex()
                    .justify_between()
                    .px(px(4.))
                    .text_size(px(11.5))
                    .text_color(rgb(FAINT))
                    .child(match status {
                        AgentStatus::NeedsYou => "needs your answer above".to_string(),
                        AgentStatus::Working => "cmd+. or esc interrupt".to_string(),
                        _ => "enter send · shift+enter newline · esc back".to_string(),
                    })
                    .child(format!("{}{}", info.map(|r| format!("${:.2}", r.cost_usd)).unwrap_or_default(), if model.is_empty() { String::new() } else { format!(" · {model}") })),
            );

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .child(div().id("run-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).px(px(20.)).child(flow))
            .child(bottom)
    }

    /// Keys for a run when it is on screen. Returns true when consumed.
    pub(crate) fn run_key(&mut self, run: RunId, ev: &KeyDownEvent) -> bool {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        if m.platform || m.control {
            return false;
        }
        let status = self.runs.iter().find(|r| r.id == run).map(|r| r.status);
        if let Some((idx, Block::Ask { options, .. })) = self.pending_ask(run).map(|(i, b)| (i, b.clone())) {
            if self.draft.is_empty() {
                match k.key.as_str() {
                    "up" => self.ask_sel = self.ask_sel.saturating_sub(1),
                    "down" => self.ask_sel = (self.ask_sel + 1).min(options.len().saturating_sub(1)),
                    "enter" => {
                        let s = self.ask_sel.min(options.len().saturating_sub(1)) as u8;
                        self.answer(run, idx, s);
                        self.ask_sel = 0;
                    }
                    d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0" && (d.parse::<usize>().unwrap() - 1) < options.len() => {
                        self.answer(run, idx, d.parse::<u8>().unwrap() - 1);
                        self.ask_sel = 0;
                    }
                    _ => return false,
                }
                return true;
            }
        }
        if k.key == "escape" && self.draft.is_empty() && status == Some(AgentStatus::Working) {
            self.send(bramble_proto::ClientMsg::Interrupt { run });
            self.say(false, "interrupt sent".into());
            return true;
        }
        let _ = View::Board;
        false
    }
}
