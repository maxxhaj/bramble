//! The session page: when one agent fills the Agents screen, it is not a bare terminal. A title and one line about
//! it, the terminal in a card, the moment you are looking at as a paper card (what was asked, what changed,
//! rewind to it), and one scrubber of every checkpoint under it.

use std::time::Instant;

use bramble_proto::*;
use gpui_kit::*;

use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, RED, UI};
use crate::{Brambler, View};

pub const TITLE_H: f32 = 84.0;
pub const SCRUB_H: f32 = 150.0;
pub const PAD: f32 = 26.0;
pub const PANEL_W: f32 = 372.0;
const INK: u32 = 0x12142a;
const PAPER: u32 = 0xf1ebdd;

/// Where tick `ts` sits on a bar from `t0` to `t1`, 0..1.
pub fn frac(ts: i64, t0: i64, t1: i64) -> f32 {
    if t1 <= t0 {
        return 1.0;
    }
    ((ts - t0) as f32 / (t1 - t0) as f32).clamp(0.0, 1.0)
}

/// A prompt as a person would say it: tags stripped (monitor events arrive as XML), one short line.
pub fn plain(prompt: &str) -> String {
    let mut out = String::new();
    let mut depth = false;
    for ch in prompt.chars() {
        match ch {
            '<' => depth = true,
            '>' if depth => {
                depth = false;
                out.push(' ');
            }
            c if !depth => out.push(c),
            _ => {}
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn hhmm(ts: i64) -> String {
    // local time via the same offset Den uses
    crate::den::clock(ts)
}

/// Standing rules you can set once per agent. Each is a sentence the agent will hear.
pub const RAILS: [&str; 5] = [
    "Only touch the files this task is about.",
    "Add no new dependencies.",
    "Keep the public API unchanged.",
    "Ask me before deleting anything.",
    "Work in small commits and say what each one does.",
];

impl Brambler {
    /// Say something to the agent on the session page.
    pub(crate) fn steer_say(&mut self, text: String) -> bool {
        let Some((_, name)) = self.session_page() else {
            self.say(true, "Open an agent first.".into());
            return false;
        };
        self.chats.entry(name.clone()).or_default().pending.push(text.clone());
        if let Some(c) = self.chats.get_mut(&name) {
            c.at = None;
        }
        self.send(ClientMsg::TmuxPrompt { name: name.clone(), text, from: None });
        self.say(false, format!("told {name}"));
        true
    }

    /// Set or clear a standing rule; the server keeps them and says them again after /clear or a new session.
    pub(crate) fn steer_rail(&mut self, name: &str, i: usize) {
        self.set_rail(name, RAILS[i]);
    }

    /// Hand the work to another agent, with what this one was last asked and where it works.
    pub(crate) fn steer_handoff(&mut self, from: &str, to: &str) {
        let last = self.act.cps.get(from).and_then(|v| v.iter().rev().map(|c| plain(&c.prompt)).find(|p| !p.is_empty())).unwrap_or_default();
        let cwd = self.tmux.iter().find(|t| t.name == from).map(|t| t.cwd.clone()).unwrap_or_default();
        let text = format!("Take over from {from}. They work in {cwd}.{} Read their worktree and git log, then continue where they stopped.", if last.is_empty() { String::new() } else { format!(" They were last asked: \"{}\".", last.chars().take(200).collect::<String>()) });
        self.send(ClientMsg::TmuxPrompt { name: to.to_string(), text, from: None });
        self.say(false, format!("handed {from}'s work to {to}"));
    }

    /// The one agent session this page is about: a single pane, or the zoomed one.
    pub(crate) fn session_page(&self) -> Option<(SessionId, String)> {
        if !self.session_ui || self.win_w < 560.0 {
            return None;
        }
        let id = match (self.panes.len(), self.view) {
            (1, _) => self.panes[0],
            (_, View::Term(f)) if self.zoom && self.panes.contains(&f) => f,
            _ => return None,
        };
        let name = self.tmux_name(id)?;
        self.tmux.iter().find(|t| t.name == name && t.agent.is_some())?;
        Some((id, name))
    }

    pub(crate) fn has_moment_panel(&self) -> bool {
        self.win_w >= 960.0 || std::env::var("BRAMBLE_PANEL").is_ok()
    }

    /// Ask for the checkpoints of the page's session now and then (they are what the scrubber is made of).
    pub(crate) fn ask_checkpoints(&mut self) {
        let Some((_, name)) = self.session_page() else { return };
        if self.cp_asked.get(&name).map_or(true, |t| t.elapsed().as_secs() >= 15) {
            self.cp_asked.insert(name.clone(), Instant::now());
            self.send(ClientMsg::ListCheckpoints { tmux: name });
        }
    }

    fn mode_toggle(&self, cx: &mut Context<Self>) -> AnyElement {
        let seg = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .h(px(28.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded_full()
                .cursor_pointer()
                .text_size(px(12.))
                .bg(alpha(ACCENT, if on { 0.2 } else { 0.0 }))
                .text_color(rgb(if on { FG } else { MUTED }))
                .child(label)
        };
        div()
            .flex()
            .p(px(2.))
            .rounded_full()
            .border_1()
            .border_color(rgb(LINE))
            .child(seg("mt-chat", "Chat", self.chat_mode).on_click(cx.listener(|this, _, _, cx| {
                this.chat_mode = true;
                this.chat_for = None;
                cx.notify();
            })))
            .child(seg("mt-term", "Terminal", !self.chat_mode).on_click(cx.listener(|this, _, window, cx| {
                this.chat_mode = false;
                if let Some((id, _)) = this.session_page() {
                    this.view = View::Term(id);
                }
                window.focus(&this.focus, cx);
                cx.notify();
            })))
            .into_any_element()
    }

    fn panel_tabs(&self, _h: f32, cx: &mut Context<Self>) -> AnyElement {
        let tab = |id: &'static str, label: &'static str, on: bool| {
            div()
                .id(id)
                .h(px(32.))
                .px(px(16.))
                .flex()
                .items_center()
                .rounded_full()
                .cursor_pointer()
                .text_size(px(12.5))
                .bg(alpha(ACCENT, if on { 0.16 } else { 0.0 }))
                .text_color(rgb(if on { FG } else { MUTED }))
                .hover(|d| d.bg(alpha(ACCENT, 0.12)))
                .child(label)
        };
        div()
            .absolute()
            .right(px(PAD))
            .top(px(TITLE_H))
            .w(px(PANEL_W))
            .flex()
            .gap(px(6.))
            .child(tab("pt-moment", "Moment", !self.steer_tab).on_click(cx.listener(|this, _, _, cx| {
                this.steer_tab = false;
                cx.notify();
            })))
            .child(tab("pt-steer", "Steer", self.steer_tab).on_click(cx.listener(|this, _, _, cx| {
                this.steer_tab = true;
                cx.notify();
            })))
            .into_any_element()
    }

    /// Steer: not a chat box. Say it, one-tap moves, standing rails, and hand-off to another agent.
    fn steer_panel(&self, name: &str, h: f32, cx: &mut Context<Self>) -> AnyElement {
        let label = |t: &'static str| div().text_size(px(11.)).text_color(rgb(FAINT)).child(t);
        let chip = |id: String, text: String, on: bool| {
            div()
                .id(ElementId::Name(id.into()))
                .min_h(px(30.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .border_color(alpha(if on { ACCENT } else { LINE }, 1.0))
                .bg(alpha(ACCENT, if on { 0.14 } else { 0.0 }))
                .text_size(px(12.))
                .text_color(rgb(if on { FG } else { MUTED }))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                .child(text)
        };
        let mut moves = div().flex().flex_wrap().gap(px(7.));
        for (k, it) in self.ext_items().filter(|i| matches!(&i.what, crate::ext::What::Tell { to: None, .. })).enumerate() {
            let it = it.clone();
            let id = self.panes.first().copied().unwrap_or(0);
            moves = moves.child(chip(format!("st-m{k}"), it.title.clone(), false).on_click(cx.listener(move |this, _, _, cx| {
                this.view = View::Term(id);
                this.ext_run(&it, "", cx);
                cx.notify();
            })));
        }
        let have = self.kn.rails.get(name).cloned().unwrap_or_default();
        let on: Vec<bool> = RAILS.iter().map(|r| have.iter().any(|h| h == r)).collect();
        let mut rails = div().flex().flex_col().gap(px(7.));
        for (i, r) in RAILS.iter().enumerate() {
            let nm = name.to_string();
            rails = rails.child(
                chip(format!("st-r{i}"), r.to_string(), on[i]).on_click(cx.listener(move |this, _, _, cx| {
                    this.steer_rail(&nm, i);
                    cx.notify();
                })),
            );
        }
        let mut hand = div().flex().flex_wrap().gap(px(7.));
        for (k, other) in self.tmux.iter().filter(|t| t.agent.is_some() && t.name != name).enumerate() {
            let (from, to) = (name.to_string(), other.name.clone());
            hand = hand.child(chip(format!("st-h{k}"), crate::side::pretty(other), false).on_click(cx.listener(move |this, _, _, cx| {
                this.steer_handoff(&from, &to);
                cx.notify();
            })));
        }
        div()
            .id("steer")
            .absolute()
            .right(px(PAD))
            .top(px(TITLE_H + 44.0))
            .w(px(PANEL_W))
            .h(px(h - TITLE_H - 44.0 - SCRUB_H - 14.0))
            .p(px(20.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .overflow_y_scroll()
            .rounded(px(18.))
            .bg(alpha(PANEL, 0.97))
            .border_1()
            .border_color(rgb(LINE))
            .font_family(UI)
            .child(div().text_size(px(12.)).line_height(px(18.)).text_color(rgb(MUTED)).child("Faster than typing: tap a move, set a rule once, or hand the work to another agent."))
            .child(label("MOVES, ONE TAP (YOUR LIBRARY)"))
            .child(moves)
            .child(label("RAILS: SET ONCE, THE AGENT KEEPS THEM"))
            .child(rails)
            .children((!self.tmux.iter().all(|t| t.agent.is_none() || t.name == name)).then(|| label("HAND OFF TO")))
            .child(hand)
            .into_any_element()
    }

    /// Title row, the moment card and the scrubber, absolute inside the panes root (origin = body top-left).
    pub(crate) fn session_chrome(&self, name: &str, w: f32, h: f32, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(t) = self.tmux.iter().find(|t| t.name == name) else { return vec![] };
        let cps = self.act.cps.get(name).cloned().unwrap_or_default();
        let now = crate::activity::now_s();
        let sel = self.cp_sel.and_then(|id| cps.iter().find(|c| c.id == id)).or_else(|| cps.last());
        let (dot, state) = match t.status {
            AgentStatus::NeedsYou => (RED, "needs you"),
            AgentStatus::Working => (AMBER, "working"),
            _ => (GREEN, "idle"),
        };
        let kind = match t.agent {
            Some(AgentKind::Agy) => "agy",
            _ => "claude",
        };
        let short = {
            let parts: Vec<&str> = t.cwd.trim_end_matches('/').rsplit('/').take(2).collect();
            parts.into_iter().rev().collect::<Vec<_>>().join(" / ")
        };
        let right = if self.has_moment_panel() { PANEL_W + PAD } else { 0.0 };

        // ── title row
        let mut nudges = div().flex().items_center().gap(px(6.));
        for (k, it) in self.ext_items().filter(|i| matches!(&i.what, crate::ext::What::Tell { to: None, .. })).take(if w > 1100.0 { 4 } else { 0 }).enumerate() {
            let it = it.clone();
            let id = self.panes.first().copied().unwrap_or(0);
            nudges = nudges.child(
                div()
                    .id(ElementId::Name(format!("sp-n{k}").into()))
                    .h(px(26.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                    .child(it.title.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.view = View::Term(id);
                        this.ext_run(&it, "", cx);
                        cx.notify();
                    })),
            );
        }
        let title = div()
            .absolute()
            .left(px(PAD))
            .top(px(12.))
            .w(px(w - PAD * 2.0))
            .h(px(TITLE_H - 14.0))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(16.))
            .font_family(UI)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .min_w_0()
                    .child(div().truncate().text_size(px(32.)).line_height(px(38.)).text_color(rgb(FG)).child(crate::side::pretty(t)))
                    .child(div().truncate().text_size(px(12.)).text_color(rgb(MUTED)).child(format!("{short}  ·  {kind}  ·  {} turn{}{}", cps.len(), if cps.len() == 1 { "" } else { "s" }, self.kn.heard.get(name).map_or(String::new(), |t| format!("  ·  heard you at {}", hhmm(*t as i64)))))),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(nudges)
                    .child(self.mode_toggle(cx))
                    .child(div().flex().items_center().gap(px(7.)).text_size(px(12.)).text_color(rgb(dot)).child(div().size(px(8.)).rounded_full().bg(rgb(dot))).child(state)),
            )
            .into_any_element();

        let mut out = vec![title];
        if self.chat_mode {
            let right = if self.has_moment_panel() { PANEL_W + PAD * 2.0 } else { PAD };
            let (cw, ch) = (w - PAD - right, h - TITLE_H - SCRUB_H - 14.0);
            out.push(div().absolute().left(px(PAD)).top(px(TITLE_H)).child(self.chat_view(name, cw, ch, cx)).into_any_element());
        }
        // ── the right column: the moment (paper) or Steer
        if self.has_moment_panel() {
            out.push(self.panel_tabs(h, cx));
        }
        if self.has_moment_panel() && self.steer_tab {
            out.push(self.steer_panel(name, h, cx));
        } else if self.has_moment_panel() {
            let mut card = div()
                .id("moment")
                .absolute()
                .right(px(PAD))
                .top(px(TITLE_H + 44.0))
                .w(px(PANEL_W))
                .h(px(h - TITLE_H - 44.0 - SCRUB_H - 14.0))
                .p(px(22.))
                .flex()
                .flex_col()
                .gap(px(14.))
                .rounded(px(18.))
                .bg(rgb(PAPER))
                .text_color(rgb(INK))
                .font_family(UI);
            match sel {
                Some(c) => {
                    let id = c.id;
                    let key = format!("rewind{id}");
                    let hot = self.act.armed.as_deref() == Some(key.as_str());
                    let chat = c.chat;
                    card = card
                        .child(div().text_size(px(11.)).text_color(rgb(0x5b5448)).child(format!("AT {}, TURN {}", hhmm(c.ts), cps.iter().position(|x| x.id == id).map_or(0, |p| p + 1))))
                        .child(div().text_size(px(22.)).line_height(px(28.)).child(if plain(&c.prompt).is_empty() { "A prompt with no text.".to_string() } else { plain(&c.prompt).chars().take(150).collect::<String>() }))
                        .child(
                            div()
                                .p(px(12.))
                                .rounded(px(10.))
                                .bg(rgb(0xddd4c4))
                                .font_family(MONO)
                                .text_size(px(11.))
                                .line_height(px(19.))
                                .child(if c.files == 0 { "no tracked files changed before this".to_string() } else { format!("{} tracked file{} had changed since the turn before", c.files, if c.files == 1 { "" } else { "s" }) }),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .id("moment-rewind")
                                        .flex_1()
                                        .h(px(44.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(12.))
                                        .bg(rgb(INK))
                                        .text_color(rgb(PAPER))
                                        .text_size(px(12.5))
                                        .cursor_pointer()
                                        .child(if hot { "Click again to rewind" } else { "Rewind to here" })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if this.armed_act(key.clone()) {
                                                this.send(ClientMsg::RestoreCheckpoint { id, code: true, chat });
                                                this.say(false, "rewinding...".into());
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    div()
                                        .id("moment-branch")
                                        .flex_1()
                                        .h(px(44.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(12.))
                                        .border_1()
                                        .border_color(rgb(INK))
                                        .text_size(px(12.5))
                                        .cursor_pointer()
                                        .hover(|d| d.bg(rgb(0xddd4c4)))
                                        .child("Branch from here")
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.send(ClientMsg::CheckpointBranch { id, name: format!("checkpoint-{id}") });
                                            this.say(false, format!("making branch checkpoint-{id}..."));
                                            cx.notify();
                                        })),
                                ),
                        )
                        .child(div().text_size(px(11.)).line_height(px(17.)).text_color(rgb(0x5b5448)).child(if chat { "Rewind restores the files and the conversation to before this turn. Branch keeps your work as-is and starts a git branch at this moment." } else { "Rewind restores the files to before this turn (the conversation cannot be rewound here)." }));
                }
                None => {
                    card = card.child(div().text_size(px(11.)).text_color(rgb(0x5b5448)).child("NO MOMENTS YET")).child(div().text_size(px(22.)).line_height(px(28.)).child("Every prompt you send leaves a checkpoint. They line up on the scrubber below."));
                }
            }
            out.push(card.into_any_element());
        }

        // ── the scrubber
        let bar_w = w - PAD * 2.0 - 44.0;
        let t0 = cps.first().map_or(now - 3600, |c| c.ts - 120);
        let mut bar = div().relative().h(px(70.)).mt(px(14.)).w(px(bar_w));
        bar = bar.child(div().absolute().left_0().right_0().top(px(34.)).h(px(4.)).rounded_full().bg(rgb(LINE)));
        let mut ticks = vec![];
        for (k, c) in cps.iter().enumerate() {
            let x = frac(c.ts, t0, now) * (bar_w - 4.0);
            let on = sel.map_or(false, |s| s.id == c.id);
            let id = c.id;
            ticks.push(
                div()
                    .id(ElementId::Name(format!("tick{k}").into()))
                    .absolute()
                    .left(px(x - 8.))
                    .top(px(14.))
                    .w(px(18.))
                    .h(px(44.))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.cp_sel = Some(id);
                        cx.notify();
                    }))
                    .child(div().absolute().left(px(8.)).top(px(if c.files > 0 { 6. } else { 12. })).w(px(3.)).h(px(if c.files > 0 { 32. } else { 20. })).rounded_full().bg(if on { rgb(RED) } else if c.files > 0 { rgb(AMBER) } else { rgb(FAINT) })),
            );
        }
        for t in ticks {
            bar = bar.child(t);
        }
        if let Some(c) = sel {
            let x = frac(c.ts, t0, now) * (bar_w - 4.0);
            bar = bar.child(div().absolute().left(px(x - 22.)).top(px(-6.)).px(px(6.)).py(px(1.)).rounded(px(4.)).bg(rgb(BG)).font_family(MONO).text_size(px(11.)).text_color(rgb(RED)).child(hhmm(c.ts)));
        }
        let scrub = div()
            .absolute()
            .left(px(PAD))
            .bottom(px(14.))
            .w(px(w - PAD * 2.0))
            .h(px(SCRUB_H - 18.0))
            .px(px(22.))
            .py(px(14.))
            .flex()
            .flex_col()
            .rounded(px(16.))
            .bg(alpha(PANEL, 0.95))
            .border_1()
            .border_color(rgb(LINE))
            .font_family(UI)
            .child(div().flex().justify_between().text_size(px(11.)).text_color(rgb(FAINT)).child("THE SESSION, SCRUBBABLE").child(div().font_family(MONO).child("click a mark to look at that moment")))
            .child(bar)
            .child(div().flex().gap(px(22.)).text_size(px(11.)).text_color(rgb(FAINT)).child(div().flex().items_center().gap(px(6.)).child(div().w(px(3.)).h(px(10.)).rounded_full().bg(rgb(AMBER))).child("turn that changed files")).child(div().flex().items_center().gap(px(6.)).child(div().w(px(3.)).h(px(10.)).rounded_full().bg(rgb(FAINT))).child("turn, no file changes")))
            .into_any_element();
        out.push(scrub);
        let _ = right;
        out
    }
}

#[cfg(test)]
mod tests {
    use super::frac;

    #[test]
    fn prompts_lose_their_tags() {
        assert_eq!(super::plain("<task-id>a1</task-id> <summary>Monitor event</summary>"), "a1 Monitor event");
        assert_eq!(super::plain("fix it"), "fix it");
    }

    #[test]
    fn the_scrubber_maps_time_to_position() {
        assert_eq!(frac(50, 0, 100), 0.5);
        assert_eq!(frac(-5, 0, 100), 0.0);
        assert_eq!(frac(500, 0, 100), 1.0);
        assert_eq!(frac(1, 5, 5), 1.0);
    }
}
