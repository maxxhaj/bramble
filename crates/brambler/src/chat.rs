//! Chat view of an agent session. The agent runs in a terminal on the VM; this reads what it printed (plain
//! `tmux capture-pane`), turns it into messages, and lays them out in the window's own width, so nothing is
//! cut off at the right. Typing goes to the same agent as typing in the terminal does. The terminal stays one
//! click away for anything interactive.

use std::ops::Range;
use std::time::Instant;

use bramble_proto::*;
use gpui_kit::*;

use crate::view::{alpha, icon, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, RED, UI};
use crate::{Brambler, View};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    User,
    Agent,
    Tool,
    Note,
}

#[derive(Clone, Debug)]
pub struct Msg {
    pub kind: Kind,
    pub text: String,
}

#[derive(Default)]
pub struct Chat {
    pub msgs: Vec<Msg>,
    /// "Nucleating… (12m 2s)": what the agent is doing right now.
    pub busy: Option<String>,
    /// A menu the agent is waiting on: (key to press, label).
    pub options: Vec<(String, String)>,
    pub question: Option<String>,
    pub at: Option<Instant>,
    pub inflight: bool,
    /// What you sent that the transcript does not show yet.
    pub pending: Vec<String>,
}

fn is_sep(t: &str) -> bool {
    let t = t.trim();
    t.chars().count() >= 8 && t.chars().all(|c| c == '─' || c == '━' || c == '═')
}

fn is_spinner(t: &str) -> bool {
    let mut ch = t.chars();
    matches!(ch.next(), Some('✻' | '✶' | '✳' | '✢' | '✽' | '·' | '*' | '+' | '✦')) && t.contains('…') && t.contains('(')
}

fn option_of(t: &str) -> Option<(String, String)> {
    let t = t.trim_start_matches(|c: char| c == '❯' || c == '>' || c.is_whitespace());
    let (n, rest) = t.split_once(". ")?;
    (n.len() == 1 && n.chars().all(|c| c.is_ascii_digit())).then(|| (n.to_string(), rest.trim().to_string()))
}

fn bullet(t: &str) -> bool {
    t.starts_with("- ") || t.starts_with("* ") || t.starts_with("• ") || option_of(t).is_some()
}

fn tool_like(t: &str) -> bool {
    let name: String = t.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
    !name.is_empty() && t[name.len()..].starts_with('(') || ["Ran ", "Read ", "Searched ", "Wrote ", "Edited ", "Listed ", "Fetched ", "Background command"].iter().any(|p| t.starts_with(p))
}

/// Plain captured text -> messages, plus whatever the agent is doing or asking right now.
pub fn parse(text: &str) -> Chat {
    let mut lines: Vec<String> = text.lines().map(|l| l.trim_end().to_string()).collect();
    while lines.last().map_or(false, |l| l.is_empty()) {
        lines.pop();
    }
    // the input box and status line at the bottom are not conversation
    let seps: Vec<usize> = lines.iter().enumerate().filter(|(_, l)| is_sep(l)).map(|(i, _)| i).collect();
    let mut tail: Vec<String> = vec![];
    if let Some(&cut) = seps.len().checked_sub(2).and_then(|i| seps.get(i)).or(seps.last()) {
        tail = lines.split_off(cut);
    }
    let mut chat = Chat::default();
    // a menu the agent waits on (permission prompt, choice): numbered lines near the end
    let last: Vec<&String> = lines.iter().rev().take(14).collect();
    let opts: Vec<(String, String)> = last.iter().rev().filter_map(|l| option_of(l)).collect();
    if opts.len() >= 2 && opts[0].0 == "1" {
        chat.options = opts;
        chat.question = last.iter().rev().map(|l| l.trim()).find(|l| l.ends_with('?')).map(String::from);
    }
    if let Some(i) = lines.iter().rposition(|l| is_spinner(l.trim())) {
        if lines.len() - i <= 6 {
            chat.busy = Some(lines[i].trim().to_string());
            lines.remove(i);
        }
    }
    let _ = tail;
    let mut cur: Option<Msg> = None;
    let flush = |cur: &mut Option<Msg>, out: &mut Vec<Msg>| {
        if let Some(m) = cur.take() {
            let text = m.text.trim().to_string();
            if !text.is_empty() {
                out.push(Msg { text, ..m });
            }
        }
    };
    let mut msgs = vec![];
    for raw in &lines {
        let stripped = raw.trim().trim_matches(|c| c == '│' || c == '┃').trim_end();
        let indent = raw.len() - raw.trim_start().len();
        let t = stripped.trim_start();
        if t.is_empty() {
            if let Some(m) = cur.as_mut() {
                if m.kind == Kind::Agent && !m.text.ends_with("\n\n") {
                    m.text.push_str("\n\n");
                }
            }
            continue;
        }
        if t == "· summary" || t.starts_with('╭') || t.starts_with('╰') || is_sep(t) || (chat.options.iter().any(|o| option_of(t).map_or(false, |x| x.0 == o.0))) || Some(t) == chat.question.as_deref() {
            continue;
        }
        if let Some(rest) = t.strip_prefix('❯') {
            flush(&mut cur, &mut msgs);
            cur = Some(Msg { kind: Kind::User, text: rest.trim().to_string() });
        } else if let Some(rest) = t.strip_prefix('●').or_else(|| t.strip_prefix('⏺')) {
            flush(&mut cur, &mut msgs);
            let rest = rest.trim();
            cur = Some(Msg { kind: if tool_like(rest) { Kind::Tool } else { Kind::Agent }, text: rest.to_string() });
        } else if let Some(rest) = t.strip_prefix('⎿').or_else(|| t.strip_prefix('└')) {
            match cur.as_mut() {
                Some(m) if m.kind == Kind::Tool => {
                    m.text.push('\n');
                    m.text.push_str(rest.trim());
                }
                _ => {
                    flush(&mut cur, &mut msgs);
                    cur = Some(Msg { kind: Kind::Tool, text: rest.trim().to_string() });
                }
            }
        } else if indent >= 2 && tool_like(t) {
            flush(&mut cur, &mut msgs);
            cur = Some(Msg { kind: Kind::Tool, text: t.to_string() });
        } else if let Some(m) = cur.as_mut() {
            match m.kind {
                Kind::Agent if m.text.ends_with("\n\n") || bullet(t) || indent >= 4 => {
                    if !m.text.ends_with('\n') {
                        m.text.push('\n');
                    }
                    m.text.push_str(t);
                }
                Kind::Tool => {
                    m.text.push('\n');
                    m.text.push_str(t);
                }
                _ => {
                    m.text.push(' ');
                    m.text.push_str(t);
                }
            }
        } else {
            cur = Some(Msg { kind: Kind::Note, text: t.to_string() });
        }
    }
    flush(&mut cur, &mut msgs);
    // a line that starts at the left edge with no marker is a system note
    chat.msgs = msgs;
    chat
}

/// `code` and **bold** in one line of agent text: the text without the marks, and what to colour.
pub fn inline(s: &str) -> (String, Vec<(Range<usize>, HighlightStyle)>) {
    let mut out = String::new();
    let mut marks = vec![];
    let mut rest = s;
    while !rest.is_empty() {
        let (open, color, bold) = if rest.starts_with("**") { ("**", FG, true) } else if rest.starts_with('`') { ("`", 0x9ecbff, false) } else {
            let n = rest.find(|c| c == '`' || c == '*').unwrap_or(rest.len());
            let n = if n == 0 { rest.chars().next().map_or(1, |c| c.len_utf8()) } else { n };
            out.push_str(&rest[..n]);
            rest = &rest[n..];
            continue;
        };
        match rest[open.len()..].find(open) {
            Some(end) if end > 0 => {
                let inner = &rest[open.len()..open.len() + end];
                let a = out.len();
                out.push_str(inner);
                let style = HighlightStyle { color: Some(rgb(color).into()), font_weight: bold.then_some(FontWeight::BOLD), ..Default::default() };
                marks.push((a..out.len(), style));
                rest = &rest[open.len() * 2 + end..];
            }
            _ => {
                out.push_str(open);
                rest = &rest[open.len()..];
            }
        }
    }
    (out, marks)
}

impl Brambler {
    /// Keep the chat of the session on screen fresh: ask the VM for the pane's text every second or so.
    pub(crate) fn ask_chat(&mut self) {
        if !self.chat_mode || self.conn != crate::Conn::Online {
            return;
        }
        let Some((_, name)) = self.session_page() else { return };
        let c = self.chats.entry(name.clone()).or_default();
        let gap = if c.busy.is_some() || !c.pending.is_empty() { 900 } else { 2500 };
        if c.inflight && c.at.map_or(false, |t| t.elapsed().as_secs() < 12) || c.at.map_or(false, |t| (t.elapsed().as_millis() as u64) < gap) {
            return;
        }
        c.inflight = true;
        c.at = Some(Instant::now());
        self.ask_pane_text(name);
    }

    pub(crate) fn on_chat_text(&mut self, name: String, text: &str) {
        let old = self.chats.remove(&name).unwrap_or_default();
        let mut new = parse(text);
        new.at = old.at;
        new.pending = old.pending;
        // what you sent counts as shown once the transcript has it
        let seen: Vec<String> = new.msgs.iter().rev().filter(|m| m.kind == Kind::User).take(8).map(|m| m.text.clone()).collect();
        new.pending.retain(|p| !seen.iter().any(|s| s.starts_with(p.chars().take(40).collect::<String>().as_str())));
        self.chats.insert(name, new);
    }

    /// A real picture of the whole conversation, wrapped to the space it has.
    pub(crate) fn chat_view(&self, name: &str, w: f32, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let empty = Chat::default();
        let chat = self.chats.get(name).unwrap_or(&empty);
        let session = self.panes.first().copied().unwrap_or(0);
        let col_w = (w - 8.0).min(900.0);
        let mut flow = div().flex().flex_col().gap(px(14.)).w(px(col_w)).pb(px(10.));
        let mut i = 0;
        while i < chat.msgs.len() {
            let m = &chat.msgs[i];
            match m.kind {
                Kind::User => {
                    flow = flow.child(div().flex().justify_end().child(
                        div().max_w(px(col_w * 0.82)).px(px(16.)).py(px(10.)).rounded(px(18.)).bg(alpha(ACCENT, 0.16)).border_1().border_color(alpha(ACCENT, 0.4)).text_size(px(15.)).line_height(px(22.)).text_color(rgb(FG)).child(m.text.clone()),
                    ));
                }
                Kind::Agent => {
                    let mut col = div().flex().flex_col().gap(px(8.)).max_w(px(col_w)).text_size(px(15.5)).line_height(px(24.)).text_color(rgb(FG));
                    for para in m.text.split("\n\n").filter(|p| !p.trim().is_empty()) {
                        let code = para.lines().all(|l| l.starts_with("    ") || l.trim().is_empty()) || para.lines().filter(|l| l.trim_start().chars().next().map_or(false, |c| c.is_ascii_digit())).count() == para.lines().count() && para.lines().count() > 1 && para.contains("  ");
                        let (txt, marks) = inline(para);
                        col = col.child(if code {
                            div().p(px(10.)).rounded(px(10.)).bg(rgb(PANEL)).font_family(MONO).text_size(px(13.)).line_height(px(19.)).text_color(rgb(MUTED)).child(para.to_string())
                        } else {
                            div().child(StyledText::new(txt).with_highlights(marks))
                        });
                    }
                    flow = flow.child(col);
                }
                Kind::Tool => {
                    // a run of tool steps is one quiet line you can open
                    let mut j = i;
                    while j < chat.msgs.len() && chat.msgs[j].kind == Kind::Tool {
                        j += 1;
                    }
                    let steps = &chat.msgs[i..j];
                    let key = format!("{name}:{i}");
                    let open = self.chat_open.contains(&key);
                    let head = steps.last().map(|s| s.text.lines().next().unwrap_or("").to_string()).unwrap_or_default();
                    let label = if steps.len() == 1 { head } else { format!("{} steps  ·  {}", steps.len(), head) };
                    let mut card = div()
                        .id(ElementId::Name(format!("tl-{i}").into()))
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(12.))
                        .border_1()
                        .border_color(rgb(LINE))
                        .cursor_pointer()
                        .hover(|d| d.border_color(alpha(ACCENT, 0.6)))
                        .child(div().flex().items_center().gap(px(8.)).text_size(px(13.)).text_color(rgb(MUTED)).child(icon(if open { "chevron-down" } else { "chevron-right" }, 14., FAINT)).child(div().min_w_0().flex_1().truncate().child(label)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if !this.chat_open.remove(&key) {
                                this.chat_open.insert(key.clone());
                            }
                            cx.notify();
                        }));
                    if open {
                        for s in steps {
                            card = card.child(div().font_family(MONO).text_size(px(12.)).line_height(px(18.)).text_color(rgb(MUTED)).child(s.text.clone()));
                        }
                    }
                    flow = flow.child(card);
                    i = j;
                    continue;
                }
                Kind::Note => {
                    flow = flow.child(div().text_size(px(13.)).text_color(rgb(FAINT)).child(m.text.clone()));
                }
            }
            i += 1;
        }
        for p in &chat.pending {
            flow = flow.child(div().flex().justify_end().opacity(0.6).child(div().max_w(px(col_w * 0.82)).px(px(16.)).py(px(10.)).rounded(px(18.)).bg(alpha(ACCENT, 0.1)).border_1().border_color(alpha(ACCENT, 0.3)).text_size(px(15.)).line_height(px(22.)).text_color(rgb(FG)).child(p.clone())));
        }
        if let Some(b) = &chat.busy {
            let t = self.started.elapsed().as_secs_f32();
            let dots = ".".repeat(1 + (t * 2.0) as usize % 3);
            flow = flow.child(div().flex().items_center().gap(px(8.)).text_size(px(13.)).text_color(rgb(AMBER)).child(div().size(px(8.)).rounded_full().bg(alpha(AMBER, 0.5 + 0.5 * (t * 4.0).sin().abs()))).child(format!("{}{dots}", b.trim_start_matches(|c: char| !c.is_alphanumeric()).split(" (").next().unwrap_or("working").trim_end_matches('…'))).child(div().text_color(rgb(FAINT)).child(b.split_once('(').map_or(String::new(), |x| format!("({}", x.1)))));
        }
        if chat.msgs.is_empty() && chat.busy.is_none() && chat.pending.is_empty() {
            flow = flow.child(div().text_size(px(15.)).text_color(rgb(FAINT)).child("Nothing here yet. Say something below."));
        }

        // an interactive question gets buttons
        let mut ask = div();
        if !chat.options.is_empty() {
            let mut row = div().flex().flex_col().gap(px(8.)).p(px(14.)).rounded(px(14.)).bg(rgb(0xf1ebdd)).text_color(rgb(0x12142a));
            row = row.child(div().text_size(px(15.)).child(chat.question.clone().unwrap_or_else(|| "The agent is waiting for your choice.".into())));
            for (k, label) in &chat.options {
                let key = k.clone();
                row = row.child(
                    div()
                        .id(ElementId::Name(format!("opt{k}").into()))
                        .px(px(12.))
                        .py(px(8.))
                        .rounded(px(10.))
                        .bg(rgb(0xddd4c4))
                        .cursor_pointer()
                        .text_size(px(14.))
                        .hover(|d| d.bg(rgb(0xcfc5b2)))
                        .child(format!("{k}   {label}"))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(ClientMsg::Input { session, data: key.clone().into_bytes() });
                            this.chats.entry(this.session_page().map(|s| s.1).unwrap_or_default()).and_modify(|c| c.options.clear());
                            cx.notify();
                        })),
                );
            }
            ask = div().w(px(col_w)).child(row);
        }

        // composer
        let mut moves = div().flex().items_center().gap(px(6.)).flex_wrap();
        moves = moves.child(
            div()
                .id("chat-stop")
                .h(px(28.))
                .px(px(12.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded_full()
                .border_1()
                .border_color(alpha(RED, 0.6))
                .text_size(px(12.5))
                .text_color(rgb(RED))
                .cursor_pointer()
                .hover(|d| d.bg(alpha(RED, 0.15)))
                .child("Stop")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.send(ClientMsg::Input { session, data: vec![0x1b] });
                    cx.notify();
                })),
        );
        for (k, it) in self.ext_items().filter(|i| matches!(&i.what, crate::ext::What::Tell { to: None, .. })).take(5).enumerate() {
            let it = it.clone();
            moves = moves.child(
                div()
                    .id(ElementId::Name(format!("cm{k}").into()))
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_size(px(12.5))
                    .text_color(rgb(MUTED))
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                    .child(it.title.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.view = View::Term(session);
                        this.ext_run(&it, "", cx);
                        cx.notify();
                    })),
            );
        }
        let composer = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(moves)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .h(px(54.))
                    .px(px(18.))
                    .rounded(px(16.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(alpha(ACCENT, 0.5))
                    .text_size(px(16.))
                    .text_color(rgb(FG))
                    .child(div().flex_1().min_w_0().child(gpui_kit::component::input::Input::new(&self.steer).appearance(false)))
                    .child(div().flex_none().text_size(px(12.)).text_color(rgb(FAINT)).child("enter to send")),
            );

        let stick = {
            let o = self.chat_scroll.offset().y;
            let m = self.chat_scroll.max_offset().y;
            f32::from(o) <= -f32::from(m) + 80.0 || f32::from(m) < 1.0
        };
        if stick {
            self.chat_scroll.set_offset(point(px(0.), -self.chat_scroll.max_offset().y));
        }
        let _ = (BG, GREEN, UI);
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w(px(w))
            .h(px(h))
            .child(div().id("chat-scroll").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.chat_scroll).child(flow))
            .child(ask)
            .child(composer)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{inline, parse, Kind};

    const SAMPLE: &str = "❯ fix the build\n\n● I'll look at the error first and then change the\n  derive on Schedule.\n\n  Ran 3 shell commands\n\n● Write(src/knife.rs)\n  ⎿  Wrote 287 lines\n\n● Done. The build passes.\n\n✻ Nucleating… (3m 19s · ↓ 15.9k tokens)\n\n──────────────────────\n❯ \n──────────────────────\n  Opus 5.5 | Context 13%\n";

    #[test]
    fn a_session_becomes_messages() {
        let c = parse(SAMPLE);
        let kinds: Vec<Kind> = c.msgs.iter().map(|m| m.kind).collect();
        assert_eq!(kinds, vec![Kind::User, Kind::Agent, Kind::Tool, Kind::Tool, Kind::Agent]);
        assert_eq!(c.msgs[0].text, "fix the build");
        assert!(c.msgs[1].text.contains("change the derive"), "wrapped lines are joined: {}", c.msgs[1].text);
        assert!(c.busy.as_deref().unwrap().starts_with("✻ Nucleating"));
        assert!(!c.msgs.iter().any(|m| m.text.contains("Opus")), "the status line is not conversation");
    }

    #[test]
    fn a_tool_summary_does_not_stick_to_a_prompt() {
        let c = parse("❯ do it
  · summary

  Ran 1 shell command

● Done.
");
        assert_eq!(c.msgs[0].text, "do it");
        assert_eq!(c.msgs[1].kind, Kind::Tool);
    }

    #[test]
    fn a_menu_becomes_options() {
        let c = parse("● Bash(rm -rf x)\n\n Do you want to proceed?\n ❯ 1. Yes\n   2. No\n\n──────────────────────\n❯ \n──────────────────────\n");
        assert_eq!(c.options.len(), 2);
        assert_eq!(c.question.as_deref(), Some("Do you want to proceed?"));
    }

    #[test]
    fn marks_are_stripped() {
        let (t, m) = inline("run `cargo test` **now**");
        assert_eq!(t, "run cargo test now");
        assert_eq!(m.len(), 2);
    }
}
