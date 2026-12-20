//! An agent run, drawn like Claude Code in a terminal but native: a dot gutter, `Tool(arg)` with a result line,
//! real markdown (headings, lists, tables, code cards), `>` prompt, and a bar for what you want to see
//! (tools, thinking, text size, auto mode, copy, stop).

use bramble_proto::{AgentStatus, Block, FileDiff, PlanItem, Role, RunId, ToolState};
use gpui_kit::component::input::Textarea;
use gpui_kit::*;

use crate::doc::{self, Inline, Mark, Md};
use crate::view::{alpha, hs, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, STEEL};
use crate::{Brambler, Conn, View};

const LH: f32 = 20.0;
const SANS: &str = MONO; // terminal vibe: one mono font, like Claude Code
const COLUMN: f32 = 100_000.0; // full width: no wasted margins
const ORANGE: u32 = 0xd77757; // Claude's spinner colour
const CODE: u32 = 0xe0a878; // inline code, Caelestia tertiary
pub(crate) const ADD_BG: u32 = 0x233a1e;
pub(crate) const DEL_BG: u32 = 0x4d1a1a;

fn mono() -> Div {
    div().font_family(MONO).text_size(px(13.)).line_height(px(LH))
}

/// "  ⎿  " result line(s) under a tool.
fn result(body: impl IntoElement) -> Div {
    mono()
        .flex()
        .pl(px(22.))
        .child(div().w(px(36.)).flex_none().pl(px(4.)).child(div().mt(px(3.)).w(px(10.)).h(px(9.)).border_l_1().border_b_1().border_color(rgb(FAINT))))
        .child(div().flex_1().min_w_0().child(body))
}

/// A small bordered control. `on` marks the chosen one of a group.
fn chip(id: String, label: &str, on: bool) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.into()))
        .flex_none()
        .h(px(20.))
        .px(px(6.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .font_family(MONO)
        .text_size(px(11.5))
        .text_color(rgb(if on { ACCENT } else { FAINT }))
        .cursor_pointer()
        .hover(|d| d.text_color(rgb(FG)).bg(alpha(PANEL_HI, 1.)))
        .child(label.to_string())
}

/// The 22px gutter every entry hangs from, so dots, stars and text line up.
fn gutter(h: f32, mark: AnyElement) -> Div {
    div().w(px(22.)).h(px(h)).flex_none().flex().items_center().child(mark)
}

fn dot(color: u32) -> AnyElement {
    div().size(px(8.)).rounded_full().bg(rgb(color)).into_any_element()
}

fn inline(i: &Inline) -> StyledText {
    let hl = i.spans.iter().map(|(r, m)| {
        (
            r.clone(),
            match m {
                Mark::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), color: Some(hs(0xe6edf3)), ..Default::default() },
                Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
                Mark::Code => HighlightStyle { color: Some(hs(CODE)), background_color: Some(alpha(PANEL_HI, 1.)), ..Default::default() },
                Mark::Link => HighlightStyle { color: Some(hs(0x79c0ff)), underline: Some(UnderlineStyle { thickness: px(1.), color: Some(alpha(0x79c0ff, 0.5)), wavy: false }), ..Default::default() },
            },
        )
    });
    StyledText::new(i.text.clone()).with_highlights(hl)
}

fn copy_chip(group: String, id: String, text: String, cx: &mut Context<Brambler>) -> Stateful<Div> {
    chip(id, "copy", false).invisible().group_hover(group, |s| s.visible()).on_click(cx.listener(move |this, _, _, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        this.say(false, "copied".into());
        cx.notify();
    }))
}

/// "[from the product manager] hi" is mail the company put in this run's inbox, not something you typed.
fn mail(text: &str) -> Option<(&str, &str)> {
    let rest = text.strip_prefix('[')?;
    let end = rest.find(']').filter(|e| *e <= 80)?;
    Some((&rest[..end], rest[end + 1..].trim_start()))
}

/// Tool name and argument as Claude Code prints them: Update(src/x.rs).
fn tool_head(kind: &str, title: &str, detail: &str) -> (String, String) {
    if let Some(m) = title.strip_prefix("mcp__") {
        // "mcp__bramble__mesh_send" -> bramble.mesh_send
        return (m.replacen("__", ".", 1), detail.lines().next().unwrap_or("").to_string());
    }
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
    diff_at(f, 58.)
}

fn diff_at(f: &FileDiff, pad: f32) -> Div {
    let mut d = div().flex().flex_col().pl(px(pad)).font_family(MONO).text_size(px(11.5)).line_height(px(19.));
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

/// Commands the run composer understands itself (a headless run has no slash commands of its own).
const COMMANDS: &[(&str, &str)] = &[
    ("/auto", "allow plain permission questions for you  (/auto on | off)"),
    ("/permissions", "what is allowed right now"),
    ("/tools", "compact | open | hide  (/tools open)"),
    ("/thinking", "show or hide the agent's thinking"),
    ("/size", "text size, 11 to 20  (/size 14)"),
    ("/copy", "copy this transcript"),
    ("/stop", "interrupt the agent"),
];

impl Brambler {
    /// A slash command typed in a run. True when handled here; anything else goes to the agent as typed.
    pub(crate) fn slash(&mut self, run: RunId, line: &str, cx: &mut Context<Self>) -> bool {
        let mut it = line.split_whitespace();
        let cmd = it.next().unwrap_or("");
        let arg = it.next().unwrap_or("");
        match cmd {
            "/auto" => {
                self.cc_auto = match arg {
                    "on" => true,
                    "off" => false,
                    _ => !self.cc_auto,
                };
                crate::tools::set_auto(self.cc_auto);
                self.say(false, if self.cc_auto { "auto mode on: plain permission questions are allowed for you".into() } else { "auto mode off: you answer every permission question".into() });
                self.auto_answer();
            }
            "/permissions" => {
                let s = if self.cc_auto { "auto mode is ON: every plain Allow question is allowed for you; real questions still come to you. /auto off to stop." } else { "auto mode is OFF: every permission question waits for you (1 allow, 2 allow always, 3 deny). /auto on, or shift+tab." };
                self.say(false, s.into());
            }
            "/tools" => {
                self.cc_tools = match arg {
                    "open" | "full" => 1,
                    "hide" | "hidden" => 2,
                    "compact" => 0,
                    _ => (self.cc_tools + 1) % 3,
                };
                self.expanded.clear();
                self.say(false, format!("tools: {}", ["compact", "open", "hidden"][self.cc_tools.min(2) as usize]));
            }
            "/thinking" => {
                self.cc_think = !self.cc_think;
                self.expanded.clear();
                self.say(false, if self.cc_think { "thinking shown".into() } else { "thinking folded".into() });
            }
            "/size" => match arg.parse::<f32>() {
                Ok(n) => self.cc_size = n.clamp(11., 20.),
                Err(_) => self.say(true, "usage: /size 14".into()),
            },
            "/copy" => {
                let t = self.transcript_text(run);
                cx.write_to_clipboard(ClipboardItem::new_string(t));
                self.say(false, "transcript copied".into());
            }
            "/stop" => {
                self.send(bramble_proto::ClientMsg::Interrupt { run });
                self.say(false, "interrupt sent".into());
            }
            _ => return false,
        }
        true
    }

    /// Markdown as a page: sized headings, lists, check boxes, tables, code cards with a copy button.
    fn md(&self, src: &str, key: &str, size: f32, cx: &mut Context<Self>) -> Div {
        let lh = size * 1.6;
        let mut col = div().w_full().min_w_0().flex().flex_col().font_family(SANS).text_size(px(size)).line_height(px(lh)).text_color(rgb(FG));
        for (n, m) in doc::parse(src).into_iter().enumerate() {
            let gap = if n == 0 { 0. } else { size * 0.7 };
            col = col.child(match m {
                Md::Heading(l, t) => {
                    let sz = match l {
                        1 => size * 1.25,
                        2 => size * 1.12,
                        _ => size,
                    };
                    div().mt(px(if n == 0 { 0. } else { gap + 6. })).text_size(px(sz)).line_height(px(sz * 1.4)).font_weight(FontWeight::BOLD).text_color(rgb(0xe6edf3)).child(inline(&t))
                }
                Md::Para(t) => div().mt(px(gap)).child(inline(&t)),
                Md::Item(d, num, t) => div()
                    .pl(px(d as f32 * 18.))
                    .mt(px(3.))
                    .flex()
                    .child(div().w(px(22.)).h(px(lh)).flex_none().flex().items_center().text_color(rgb(MUTED)).child(match num {
                        Some(n) => div().child(format!("{n}.")),
                        None => div().size(px(5.)).rounded_full().bg(rgb(MUTED)),
                    }))
                    .child(div().flex_1().min_w_0().child(inline(&t))),
                Md::Task(d, done, t) => div()
                    .pl(px(d as f32 * 18.))
                    .mt(px(3.))
                    .flex()
                    .child(
                        div().w(px(22.)).h(px(lh)).flex_none().flex().items_center().child(
                            div().size(px(13.)).flex().items_center().justify_center().rounded(px(3.)).border_1().border_color(rgb(if done { ACCENT } else { FAINT })).children(done.then(|| crate::view::icon("check", 10., ACCENT))),
                        ),
                    )
                    .child(div().flex_1().min_w_0().text_color(rgb(if done { MUTED } else { FG })).child(inline(&t))),
                Md::Quote(t) => div().mt(px(gap)).pl(px(12.)).border_l_2().border_color(alpha(ACCENT, 0.5)).text_color(rgb(MUTED)).child(inline(&t)),
                Md::Code(lang, src) => {
                    let mut body = div().flex().flex_col().p(px(10.)).font_family(MONO).text_size(px(12.5)).line_height(px(19.)).text_color(rgb(0xd4dae1));
                    for l in src.lines() {
                        body = body.child(div().whitespace_nowrap().child(if l.is_empty() { " ".to_string() } else { l.replace('\t', "    ") }));
                    }
                    let copy = src.clone();
                    div()
                        .mt(px(gap))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .bg(rgb(PANEL))
                        .overflow_hidden()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .h(px(28.))
                                .pl(px(10.))
                                .pr(px(4.))
                                .border_b_1()
                                .border_color(rgb(LINE))
                                .font_family(MONO)
                                .text_size(px(11.))
                                .text_color(rgb(FAINT))
                                .child(if lang.is_empty() { "code".to_string() } else { lang })
                                .child(chip(format!("cp-{key}-{n}"), "copy", false).border_color(alpha(LINE, 0.)).on_click(cx.listener(move |this, _, _, cx| {
                                    cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
                                    this.say(false, "copied".into());
                                    cx.notify();
                                }))),
                        )
                        .child(div().id(ElementId::Name(format!("cs-{key}-{n}").into())).overflow_x_scroll().child(body))
                }
                Md::Table(h, rows) => {
                    let cell = |t: &Inline| div().flex_1().min_w_0().px(px(10.)).py(px(6.)).child(inline(t));
                    let mut tb = div().mt(px(gap)).flex().flex_col().rounded(px(8.)).border_1().border_color(rgb(LINE)).overflow_hidden().text_size(px(size - 1.));
                    tb = tb.child(div().flex().bg(rgb(PANEL_HI)).font_weight(FontWeight::BOLD).children(h.iter().map(cell)));
                    for r in &rows {
                        tb = tb.child(div().flex().border_t_1().border_color(rgb(LINE)).children(r.iter().map(cell)));
                    }
                    tb
                }
                Md::Rule => div().mt(px(gap)).h(px(1.)).bg(rgb(LINE)),
            });
        }
        col
    }

    fn cc_block(&self, run: RunId, i: u32, b: &Block, pending: Option<u32>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let key = |p: &str| ElementId::Name(format!("{p}{run}-{i}").into());
        let size = self.cc_size;
        Some(match b {
            Block::User { text } => match mail(text) {
                Some((from, body)) => {
                    let open = self.expanded.contains(&(run, i));
                    let all: Vec<&str> = body.lines().collect();
                    let shown = if open { all.len() } else { all.len().min(3) };
                    let mut col = div().flex_1().min_w_0().child(div().child(format!("mail · {from}")));
                    for l in &all[..shown] {
                        col = col.child(div().text_color(rgb(MUTED)).child(if l.is_empty() { " ".to_string() } else { l.to_string() }));
                    }
                    if all.len() > shown {
                        col = col.child(div().child(format!("... +{} lines (click to expand)", all.len() - shown)));
                    } else if open && all.len() > 3 {
                        col = col.child(div().child("(click to collapse)"));
                    }
                    div()
                        .id(key("ml"))
                        .cursor_pointer()
                        .flex()
                        .text_color(rgb(FAINT))
                        .font_family(MONO)
                        .text_size(px(size - 1.))
                        .line_height(px((size - 1.) * 1.5))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle(run, i);
                            cx.notify();
                        }))
                        .child(gutter((size - 1.) * 1.5, crate::view::icon("mail", 12., FAINT).into_any_element()))
                        .child(col)
                        .into_any_element()
                }
                None => div()
                    .flex()
                    .px(px(6.))
                    .py(px(4.))
                    .bg(rgb(PANEL))
                    .font_family(MONO)
                    .text_size(px(size))
                    .line_height(px(size * 1.55))
                    .text_color(rgb(MUTED))
                    .child(div().w(px(16.)).flex_none().child(">"))
                    .child(div().flex_1().min_w_0().text_color(rgb(FG)).child(text.clone()))
                    .into_any_element(),
            },
            Block::Text { text } => {
                let g = format!("tx{run}-{i}");
                div()
                    .group(g.clone())
                    .relative()
                    .flex()
                    .child(gutter(size * 1.6, dot(FG)))
                    .child(div().flex_1().min_w_0().child(self.md(text, &format!("{run}-{i}"), size, cx)))
                    .child(div().absolute().top(px(-4.)).right(px(0.)).child(copy_chip(g, format!("tc{run}-{i}"), text.clone(), cx)))
                    .into_any_element()
            }
            Block::Thinking { text } => {
                let open = self.cc_think != self.expanded.contains(&(run, i));
                let mut d = div().id(key("th")).cursor_pointer().flex().flex_col().font_family(MONO).text_size(px(size - 1.)).on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle(run, i);
                    cx.notify();
                }));
                d = d.child(div().flex().child(gutter(LH, crate::view::icon("asterisk", 13., FAINT).into_any_element())).child(div().h(px(LH)).flex().items_center().italic().text_color(rgb(FAINT)).child(if open { "Thinking..." } else { "Thinking... (click to expand)" })));
                if open {
                    d = d.child(div().pl(px(22.)).line_height(px((size - 1.) * 1.55)).italic().text_color(rgb(FAINT)).child(text.clone()));
                }
                d.into_any_element()
            }
            Block::Tool { kind, title, detail, state, output, diff: df, .. } => {
                if self.cc_tools == 2 && *state != ToolState::Failed {
                    return None;
                }
                let (name, arg) = tool_head(kind, title, detail);
                let dc = match state {
                    ToolState::Running => AMBER,
                    ToolState::Done => GREEN,
                    ToolState::Failed => RED,
                };
                let open = (self.cc_tools == 1) != self.expanded.contains(&(run, i));
                let lines: Vec<&str> = output.lines().collect();
                let fail = *state == ToolState::Failed;
                let can_open = df.is_some() || lines.len() > 1 || arg.contains('\n');
                let first_arg = arg.lines().next().unwrap_or("").to_string();
                let mut head = div()
                    .id(key("tl"))
                    .flex()
                    .items_center()
                    .child(gutter(LH, dot(dc)))
                    .child(div().flex_none().font_weight(FontWeight::BOLD).text_color(rgb(0xe6edf3)).child(name))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(MUTED)).child(if first_arg.is_empty() { String::new() } else { format!("({first_arg})") }));
                if can_open {
                    head = head.cursor_pointer().hover(|d| d.bg(alpha(PANEL_HI, 0.6))).child(div().flex_none().pl(px(8.)).text_size(px(11.5)).text_color(rgb(FAINT)).child(if open { "hide" } else { "open" })).on_click(cx.listener(move |this, _, _, cx| {
                        this.toggle(run, i);
                        cx.notify();
                    }));
                }
                let mut d = mono().text_size(px(size - 0.5)).flex().flex_col().child(head);
                // the one line a terminal shows under a call
                let one = if let Some(f) = df {
                    Some(format!("Updated {} · +{} -{}", f.path, f.added, f.removed))
                } else if *state == ToolState::Running {
                    Some("Running...".to_string())
                } else if kind == "read" && !lines.is_empty() {
                    Some(format!("Read {} lines", lines.len()))
                } else {
                    lines.iter().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_string())
                };
                if !open {
                    if let Some(t) = one {
                        let more = if lines.len() > 1 && df.is_none() && kind != "read" { format!("  (+{} lines)", lines.len() - 1) } else { String::new() };
                        d = d.child(result(div().truncate().text_color(rgb(if fail { 0xff8a80 } else { FAINT })).child(format!("{t}{more}"))));
                    }
                } else {
                    if arg.contains('\n') {
                        d = d.child(result(div().flex().flex_col().text_color(rgb(MUTED)).children(arg.lines().take(40).map(|l| div().child(if l.is_empty() { " ".to_string() } else { l.to_string() })))));
                    }
                    if let Some(f) = df {
                        d = d.child(div().mt(px(4.)).child(diff_at(f, 22.)));
                    } else if !lines.is_empty() {
                        let mut o = div().flex().flex_col().text_color(rgb(if fail { 0xff8a80 } else { MUTED }));
                        for l in lines.iter().take(200) {
                            o = o.child(div().child(if l.is_empty() { " ".to_string() } else { l.replace('\t', "    ") }));
                        }
                        if lines.len() > 200 {
                            o = o.child(div().text_color(rgb(FAINT)).child(format!("... {} more lines", lines.len() - 200)));
                        }
                        d = d.child(result(o));
                    }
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
                    .rounded(px(8.))
                    .border_color(rgb(ACCENT))
                    .bg(alpha(ACCENT, 0.05))
                    .child(div().font_weight(FontWeight::BOLD).text_color(rgb(FG)).child(title.clone()))
                    .children((!detail.is_empty()).then(|| div().mt(px(LH * 0.5)).pl(px(16.)).text_color(rgb(FG)).child(detail.clone())))
                    .child(div().mt(px(LH * 0.5)).text_color(rgb(FG)).child("Do you want to proceed?"))
                    .child(opts)
                    .into_any_element()
            }
            Block::Plan { items } => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(LINE))
                .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child("plan"))
                .child(div().font_family(SANS).text_size(px(size - 1.)).child(todos(items)))
                .into_any_element(),
            Block::Notice { text, error } => result(div().text_color(rgb(if *error { RED } else { MUTED })).child(text.clone())).into_any_element(),
            Block::TurnEnd { cost_usd, duration_ms } => div()
                .flex()
                .items_center()
                .gap(px(10.))
                .font_family(MONO)
                .text_size(px(11.))
                .text_color(rgb(FAINT))
                .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
                .child(format!("{:.1}s · ${:.3}", *duration_ms as f32 / 1000.0, cost_usd))
                .child(div().flex_1().h(px(1.)).bg(rgb(LINE)))
                .into_any_element(),
        })
    }

    /// The whole transcript as text, for the copy button.
    fn transcript_text(&self, id: RunId) -> String {
        let mut o = String::new();
        for b in self.blocks.get(&id).into_iter().flatten() {
            match b {
                Block::User { text } => o.push_str(&format!("> {text}\n\n")),
                Block::Text { text } => o.push_str(&format!("{text}\n\n")),
                Block::Tool { title, .. } => o.push_str(&format!("[{title}]\n")),
                _ => {}
            }
        }
        o
    }

    /// Title, who it is, what it is doing, and the controls.
    fn run_head(&self, id: RunId, cx: &mut Context<Self>) -> Div {
        let info = self.runs.iter().find(|r| r.id == id);
        let status = info.map_or(AgentStatus::Unknown, |r| r.status);
        let (dot, word) = match status {
            AgentStatus::NeedsYou => (RED, "needs you"),
            AgentStatus::Working => (AMBER, "working"),
            AgentStatus::Idle => (GREEN, "idle"),
            _ => (FAINT, ""),
        };
        let title = info
            .and_then(|r| r.task.and_then(|t| self.tasks.iter().find(|x| x.id == t)).map(|t| t.title.clone()).or_else(|| Some(r.title.clone())))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("run {id}"));
        let role = match info.map(|r| r.role) {
            Some(Role::Lead) => "lead",
            Some(Role::Worker) => "worker",
            _ => "",
        };
        let doing = info.map(|r| r.activity.clone()).unwrap_or_default();
        let cost = info.filter(|r| r.cost_usd > 0.).map(|r| format!("${:.2}", r.cost_usd)).unwrap_or_default();
        let text = self.transcript_text(id);
        let tools = self.cc_tools;
        let size = self.cc_size;
        let lbl = |t: &str| div().flex_none().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(t.to_string());
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(8.))
            .px(px(10.))
            .h(px(30.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(div().size(px(8.)).flex_none().rounded_full().bg(rgb(dot)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_baseline()
                    .gap(px(10.))
                    .child(div().min_w_0().truncate().font_family(SANS).text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(0xe6edf3)).child(title))
                    .children((!role.is_empty()).then(|| lbl(role)))
                    .child(div().min_w_0().truncate().font_family(MONO).text_size(px(11.5)).text_color(rgb(if status == AgentStatus::NeedsYou { RED } else { FAINT })).child([word.to_string(), doing, cost].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · "))),
            )
    }

    /// What you can change, as plain text links under the prompt (like Claude Code's footer).
    fn run_controls(&self, id: RunId, cx: &mut Context<Self>) -> Div {
        let status = self.runs.iter().find(|r| r.id == id).map_or(AgentStatus::Unknown, |r| r.status);
        let text = self.transcript_text(id);
        let tools = self.cc_tools;
        let size = self.cc_size;
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.))
            .child(chip("ck-auto".into(), if self.cc_auto { "auto: on" } else { "auto: off" }, self.cc_auto).on_click(cx.listener(|this, _, _, cx| {
                this.cc_auto = !this.cc_auto;
                crate::tools::set_auto(this.cc_auto);
                this.say(false, if this.cc_auto { "auto mode on: permission questions are allowed for you".into() } else { "auto mode off".into() });
                this.auto_answer();
                cx.notify();
            })))
            .child(chip("ck-tools".into(), ["tools: compact", "tools: open", "tools: hidden"][tools.min(2) as usize], tools != 0).on_click(cx.listener(move |this, _, _, cx| {
                this.cc_tools = (this.cc_tools + 1) % 3;
                this.expanded.clear();
                cx.notify();
            })))
            .child(chip("ck-think".into(), "thinking", self.cc_think).on_click(cx.listener(|this, _, _, cx| {
                this.cc_think = !this.cc_think;
                this.expanded.clear();
                cx.notify();
            })))
            .child(chip("ck-sm".into(), "A-", false).on_click(cx.listener(move |this, _, _, cx| {
                this.cc_size = (size - 1.).max(11.);
                cx.notify();
            })))
            .child(chip("ck-lg".into(), "A+", false).on_click(cx.listener(move |this, _, _, cx| {
                this.cc_size = (size + 1.).min(20.);
                cx.notify();
            })))
            .child(chip("ck-copy".into(), "copy", false).on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                this.say(false, "transcript copied".into());
                cx.notify();
            })))
            .children((status == AgentStatus::Working).then(|| {
                chip("ck-stop".into(), "stop", false).text_color(rgb(RED)).on_click(cx.listener(move |this, _, _, cx| {
                    this.send(bramble_proto::ClientMsg::Interrupt { run: id });
                    this.say(false, "interrupt sent".into());
                    cx.notify();
                }))
            }))
    }

    pub(crate) fn cc_run(&self, id: RunId, cx: &mut Context<Self>) -> Div {
        let info = self.runs.iter().find(|r| r.id == id);
        let blocks = self.blocks.get(&id);
        let status = info.map_or(AgentStatus::Unknown, |r| r.status);
        let pending = self.pending_ask(id).map(|(i, _)| i);
        let model = info.map(|r| r.model.clone()).unwrap_or_default();

        let mut flow = div().w_full().max_w(px(COLUMN)).flex().flex_col().gap(px(8.)).pt(px(18.)).pb(px(24.));
        match blocks {
            None => flow = flow.child(div().font_family(SANS).text_color(rgb(FAINT)).child(if self.conn == Conn::Online { "opening transcript..." } else { "waiting for the server..." })),
            Some(v) => {
                if v.is_empty() {
                    flow = flow.child(div().font_family(SANS).text_color(rgb(FAINT)).child("nothing has been said in this run yet"));
                }
                for (i, b) in v.iter().enumerate() {
                    if let Some(e) = self.cc_block(id, i as u32, b, pending, cx) {
                        flow = flow.child(e);
                    }
                }
            }
        }

        let working = status == AgentStatus::Working;
        let activity = info.map(|r| r.activity.clone()).filter(|a| !a.is_empty()).unwrap_or_else(|| "Working".into());
        let elapsed = info.map(|r| {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
            now.saturating_sub(r.started_at)
        });
        let empty = self.draft.is_empty();
        let bottom = div().flex_none().px(px(10.)).pb(px(6.)).pt(px(4.)).flex().justify_center().child(
            div()
                .w_full()
                .max_w(px(COLUMN))
                .flex()
                .flex_col()
                .gap(px(6.))
                .children(working.then(|| {
                    mono()
                        .flex()
                        .gap(px(8.))
                        .child(crate::view::icon("asterisk", 14., ORANGE))
                        .child(div().text_color(rgb(ORANGE)).child(format!("{activity}...")))
                        .child(div().text_color(rgb(FAINT)).child(format!("({}s · esc to interrupt)", elapsed.unwrap_or(0))))
                }))
                .children(self.draft.starts_with('/').then(|| {
                    let typed = self.draft.split_whitespace().next().unwrap_or("/").to_string();
                    let mut c = mono().flex().flex_col().px(px(10.)).py(px(6.)).rounded(px(5.)).bg(rgb(PANEL)).border_1().border_color(rgb(LINE)).text_size(px(12.));
                    for (name, what) in COMMANDS.iter().filter(|(n, _)| n.starts_with(typed.as_str())) {
                        c = c.child(div().flex().gap(px(12.)).child(div().w(px(110.)).flex_none().text_color(rgb(ACCENT)).child(name.to_string())).child(div().text_color(rgb(MUTED)).child(what.to_string())));
                    }
                    c
                }))
                .child(
                    mono()
                        .flex()
                        .items_start()
                        .px(px(10.))
                        .py(px(6.))
                        .border_1()
                        .rounded(px(5.))
                        .border_color(alpha(if empty { LINE } else { MUTED }, 1.))
                        .child(div().w(px(18.)).flex_none().text_color(rgb(MUTED)).child(">"))
                        .child(div().flex_1().min_w_0().text_color(rgb(FG)).child(Textarea::new(&self.composer).appearance(false))),
                )
                .child(
                    mono()
                        .flex()
                        .justify_between()
                        .items_center()
                        .text_size(px(11.5))
                        .text_color(rgb(FAINT))
                        .child(self.run_controls(id, cx))
                        .child(match status {
                            AgentStatus::NeedsYou => format!("needs you · {model}"),
                            AgentStatus::Working => format!("esc interrupts · {model}"),
                            _ => model,
                        }),
                ),
        );

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .child(self.run_head(id, cx))
            .child(div().id("run-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.scroll).px(px(10.)).child(flow))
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
        if k.key == "tab" && m.shift {
            self.cc_auto = !self.cc_auto;
            crate::tools::set_auto(self.cc_auto);
            self.say(false, if self.cc_auto { "auto mode on".into() } else { "auto mode off".into() });
            self.auto_answer();
            return true;
        }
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
