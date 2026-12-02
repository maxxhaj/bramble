//! Review queue: read a diff, click a line, write what is wrong, and send all comments to the agent
//! working in that project as one prompt. The loop humans spend most of their time in.

use bramble_proto::{ClientMsg, FileDiff};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;

use crate::cc::{ADD_BG, DEL_BG};
use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL_HI};
use crate::Brambler;

#[derive(Clone, PartialEq, Debug)]
pub struct Comment {
    pub path: String,
    pub line: u32,
    /// '+' added, '-' removed, ' ' unchanged
    pub tag: char,
    pub code: String,
    pub text: String,
}

pub struct Review {
    pub comments: Vec<Comment>,
    /// The line being commented on: (path, line, tag).
    pub sel: Option<(String, u32, char)>,
    pub input: Entity<InputState>,
    /// tmux session that gets the prompt (defaults to the first agent in the project).
    pub target: Option<String>,
}

impl Review {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self { comments: vec![], sel: None, input: cx.new(|cx| InputState::new(window, cx).placeholder("what should change? enter adds")), target: None }
    }
}

/// The prompt the agent receives.
pub fn format_review(cs: &[Comment]) -> String {
    let mut out = format!("Review comments on your changes ({}). Address each one, then tell me when done.\n", cs.len());
    for (i, c) in cs.iter().enumerate() {
        let side = match c.tag {
            '+' => "added",
            '-' => "removed",
            _ => "unchanged",
        };
        let code: String = c.code.trim().chars().take(100).collect();
        out.push_str(&format!("{}. {}:{} ({side}) `{}`: {}\n", i + 1, c.path, c.line, code, c.text.trim()));
    }
    out
}

impl Brambler {
    pub(crate) fn review_subscribe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.review.input.clone();
        cx.subscribe_in(&input, window, |this: &mut Self, _, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                this.review_add(window, cx);
            }
        })
        .detach();
    }

    fn review_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.review.input.read(cx).value().to_string();
        let Some((path, line, tag)) = self.review.sel.clone() else { return };
        if text.trim().is_empty() {
            return;
        }
        let code = self.review_code(&path, line, tag).unwrap_or_default();
        self.review.comments.push(Comment { path, line, tag, code, text });
        self.review.sel = None;
        self.review.input.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn review_code(&self, path: &str, line: u32, tag: char) -> Option<String> {
        let files: Vec<&FileDiff> = match (&self.git.file, &self.git.task) {
            (Some((_, _, Some(d))), _) => vec![d],
            (_, Some((_, ds))) => ds.iter().collect(),
            _ => vec![],
        };
        let d = files.into_iter().find(|d| d.path == path)?;
        for h in &d.hunks {
            for (n, (t, text)) in numbered(&h.header, &h.lines) {
                if n == line && t == tag {
                    return Some(text.clone());
                }
            }
        }
        None
    }

    /// Agents working in the open project: where review comments can go.
    fn review_targets(&self) -> Vec<String> {
        let Some(root) = self.repos.get(self.repo_pick).map(|r| r.path.clone()) else { return vec![] };
        self.tmux.iter().filter(|t| t.agent.is_some() && (t.cwd == root || t.cwd.starts_with(&format!("{root}/")))).map(|t| t.name.clone()).collect()
    }

    fn review_send(&mut self) {
        let targets = self.review_targets();
        let Some(name) = self.review.target.clone().filter(|t| targets.contains(t)).or_else(|| targets.first().cloned()) else {
            self.say(true, "no agent is running in this project to receive the comments".into());
            return;
        };
        let text = format_review(&self.review.comments);
        self.send(ClientMsg::TmuxPrompt { name: name.clone(), text, from: None });
        self.review.comments.clear();
        self.say(false, format!("sent the review to {}", crate::side::pretty_name(&name)));
    }

    /// The bar above a diff: pending comments, who gets them, send.
    pub(crate) fn review_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let n = self.review.comments.len();
        if n == 0 {
            return None;
        }
        let targets = self.review_targets();
        let cur = self.review.target.clone().filter(|t| targets.contains(t)).or_else(|| targets.first().cloned());
        let mut bar = div().flex().flex_wrap().items_center().gap(px(6.)).p(px(8.)).rounded(px(8.)).bg(rgb(PANEL_HI)).border_1().border_color(rgb(ACCENT)).child(
            div().text_size(px(11.5)).text_color(rgb(FG)).child(format!("{n} comment{} ready", if n == 1 { "" } else { "s" })),
        );
        for t in targets.iter().take(4) {
            let (on, name) = (cur.as_deref() == Some(t.as_str()), t.clone());
            bar = bar.child(
                div()
                    .id(ElementId::Name(format!("rv-t-{t}").into()))
                    .h(px(22.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .border_1()
                    .border_color(rgb(if on { ACCENT } else { LINE }))
                    .text_size(px(10.5))
                    .text_color(rgb(if on { FG } else { MUTED }))
                    .cursor_pointer()
                    .child(format!("to {}", crate::side::pretty_name(t)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.review.target = Some(name.clone());
                        cx.notify();
                    })),
            );
        }
        let can = cur.is_some();
        bar = bar
            .child(
                div()
                    .id("rv-send")
                    .h(px(24.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .bg(alpha(ACCENT, if can { 0.35 } else { 0.1 }))
                    .text_size(px(11.))
                    .text_color(rgb(if can { FG } else { FAINT }))
                    .cursor_pointer()
                    .child(if can { "send to agent" } else { "no agent here" })
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review_send();
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .id("rv-clear")
                    .text_size(px(10.5))
                    .text_color(rgb(FAINT))
                    .cursor_pointer()
                    .hover(|d| d.text_color(rgb(FG)))
                    .child("clear")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.review.comments.clear();
                        cx.notify();
                    })),
            );
        Some(bar)
    }

    /// A diff whose lines can be clicked to comment on.
    pub(crate) fn review_diff(&self, f: &FileDiff, cx: &mut Context<Self>) -> Div {
        let mut d = div().flex().flex_col().font_family(MONO).text_size(px(12.5)).line_height(px(19.));
        d = d.child(div().text_size(px(11.)).text_color(rgb(MUTED)).pb(px(4.)).child(format!("{}   +{} -{}   click a line to comment", f.path, f.added, f.removed)));
        for (hi, h) in f.hunks.iter().enumerate() {
            for (li, (n, (tag, text))) in numbered(&h.header, &h.lines).into_iter().enumerate() {
                let (bg, mark) = match tag {
                    '+' => (Some(ADD_BG), "+"),
                    '-' => (Some(DEL_BG), "-"),
                    _ => (None, " "),
                };
                let sel = self.review.sel.as_ref().map_or(false, |s| s.0 == f.path && s.1 == n && s.2 == tag);
                let done: Vec<&Comment> = self.review.comments.iter().filter(|c| c.path == f.path && c.line == n && c.tag == tag).collect();
                let (path, code) = (f.path.clone(), text.clone());
                let mut row = div()
                    .id(ElementId::Name(format!("rv-{hi}-{li}-{}", f.path).into()))
                    .flex()
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .text_color(rgb(if bg.is_some() { FG } else { MUTED }))
                    .hover(|d| d.bg(alpha(ACCENT, 0.12)))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let _ = &code;
                        this.review.sel = Some((path.clone(), n, tag));
                        window.focus(&this.review.input.focus_handle(cx), cx);
                        cx.notify();
                    }))
                    .child(div().w(px(44.)).flex_none().pr(px(8.)).flex().justify_end().text_color(rgb(FAINT)).child(n.to_string()))
                    .child(div().w(px(16.)).flex_none().child(mark))
                    .child(if text.is_empty() { " ".to_string() } else { text.replace('\t', "    ") });
                if sel {
                    row = row.border_l_2().border_color(rgb(ACCENT));
                }
                if let Some(b) = bg {
                    row = row.bg(rgb(b));
                }
                let mut block = div().flex().flex_col().child(row);
                for c in done {
                    block = block.child(div().ml(px(60.)).my(px(2.)).px(px(8.)).py(px(3.)).rounded(px(5.)).bg(alpha(AMBER, 0.14)).border_l_2().border_color(rgb(AMBER)).text_size(px(11.5)).text_color(rgb(FG)).child(c.text.clone()));
                }
                if sel {
                    block = block.child(
                        div()
                            .ml(px(60.))
                            .my(px(3.))
                            .px(px(8.))
                            .py(px(4.))
                            .rounded(px(6.))
                            .bg(rgb(BG))
                            .border_1()
                            .border_color(rgb(ACCENT))
                            .text_size(px(11.5))
                            .child(Input::new(&self.review.input).appearance(false)),
                    );
                }
                d = d.child(block);
            }
        }
        let _ = GREEN;
        d
    }
}

/// Each line of a hunk with its line number (new numbering for added and unchanged lines, old for removed).
pub fn numbered<'a>(header: &str, lines: &'a [(char, String)]) -> Vec<(u32, (char, &'a String))> {
    let nums: Vec<u32> = header.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).filter_map(|s| s.parse().ok()).collect();
    let (mut old, mut new) = (nums.first().copied().unwrap_or(1), nums.get(2).copied().unwrap_or(1));
    lines
        .iter()
        .map(|(tag, text)| match tag {
            '+' => {
                new += 1;
                (new - 1, ('+', text))
            }
            '-' => {
                old += 1;
                (old - 1, ('-', text))
            }
            _ => {
                old += 1;
                new += 1;
                (new - 1, (' ', text))
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{format_review, numbered, Comment};

    #[test]
    fn line_numbers_follow_the_hunk() {
        let lines = vec![(' ', "a".to_string()), ('-', "b".to_string()), ('+', "B".to_string()), (' ', "c".to_string())];
        let n: Vec<(u32, char)> = numbered("@@ -10,3 +20,3 @@", &lines).into_iter().map(|(n, (t, _))| (n, t)).collect();
        assert_eq!(n, vec![(20, ' '), (11, '-'), (21, '+'), (22, ' ')]);
    }

    #[test]
    fn prompt_lists_every_comment() {
        let cs = vec![Comment { path: "src/a.rs".into(), line: 12, tag: '+', code: "  let x = 1;".into(), text: "name it count".into() }];
        let p = format_review(&cs);
        assert!(p.contains("1. src/a.rs:12 (added) `let x = 1;`: name it count"), "{p}");
    }
}
