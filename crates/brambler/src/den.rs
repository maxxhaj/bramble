//! Den: Home is a living map. Every project is a node, sized by how much is happening in it; every agent orbits its
//! project (fast while it hunts, pulsing when it needs you). Click a node for its agents and actions. Over the map:
//! how the pack is, the vitals, the night's story, and one command line that talks to the whole pack.

use std::sync::OnceLock;

use bramble_proto::*;
use gpui_kit::*;


use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, STEEL, UI};
use crate::Brambler;

/// Seconds east of UTC on this Mac, asked of `date` once.
pub(crate) fn tz_offset() -> i64 {
    static TZ: OnceLock<i64> = OnceLock::new();
    *TZ.get_or_init(|| {
        let out = std::process::Command::new("date").arg("+%z").output().ok().and_then(|o| String::from_utf8(o.stdout).ok()).unwrap_or_default();
        let s = out.trim();
        if s.len() != 5 {
            return 0;
        }
        let sign = if s.starts_with('-') { -1 } else { 1 };
        let (h, m): (i64, i64) = (s[1..3].parse().unwrap_or(0), s[3..5].parse().unwrap_or(0));
        sign * (h * 3600 + m * 60)
    })
}

pub(crate) fn clock(ts: i64) -> String {
    let t = (ts + tz_offset()).rem_euclid(86400);
    format!("{:02}:{:02}", t / 3600, t % 3600 / 60)
}

pub(crate) fn greeting(now: i64) -> &'static str {
    match (now + tz_offset()).rem_euclid(86400) / 3600 {
        5..=11 => "Good morning.",
        12..=16 => "Good afternoon.",
        17..=21 => "Good evening.",
        _ => "Late night.",
    }
}

fn state_color(s: AgentStatus) -> u32 {
    match s {
        AgentStatus::NeedsYou => RED,
        AgentStatus::Working => AMBER,
        AgentStatus::Idle => GREEN,
        AgentStatus::Unknown => FAINT,
    }
}

/// Needs-you first, then hunting, then the rest by name.
fn rank(s: AgentStatus) -> u8 {
    match s {
        AgentStatus::NeedsYou => 0,
        AgentStatus::Working => 1,
        AgentStatus::Idle => 2,
        AgentStatus::Unknown => 3,
    }
}

/// How many cards fit in a row of `avail` pixels, and how wide each one is.
pub fn columns(avail: f32, gap: f32, want: f32) -> (usize, f32) {
    let cols = (((avail + gap) / (want + gap)).floor() as usize).max(1);
    (cols, (avail - gap * (cols as f32 - 1.0)) / cols as f32)
}

const MAX_CARDS: usize = 12;

impl Brambler {
    pub(crate) fn den(&self, cx: &mut Context<Self>) -> Div {
        let now = crate::activity::now_s();
        let t = self.started.elapsed().as_secs_f32();
        let mut agents: Vec<&TmuxSession> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        agents.sort_by(|a, b| rank(a.status).cmp(&rank(b.status)).then(a.name.cmp(&b.name)));
        let need = agents.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let working = agents.iter().filter(|t| t.status == AgentStatus::Working).count();
        let (line, tone) = match (need, working) {
            (n, _) if n > 0 => (format!("{n} need{} you.", if n == 1 { "s" } else { "" }), RED),
            (_, w) if w > 0 => (format!("{w} {} working.", if w == 1 { "is" } else { "are" }), AMBER),
            _ => ("All agents are idle.".to_string(), GREEN),
        };
        let pad = if self.win_w < 800.0 { 22.0 } else { 44.0 };
        let avail = (self.win_w - self.side_w() - pad * 2.0).max(260.0);

        // ── header
        let sub = if self.conn != crate::Conn::Online {
            self.conn_line().1
        } else {
            let m = self.machine.as_ref();
            match m {
                Some(m) => format!("{} agent{} on the VM, load {:.2} of {} cores", agents.len(), if agents.len() == 1 { "" } else { "s" }, m.load1, m.cores),
                None => format!("{} agent{}", agents.len(), if agents.len() == 1 { "" } else { "s" }),
            }
        };
        let races = self.open_races();
        let head = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().flex_wrap().gap(px(12.)).text_size(px(if self.win_w < 800.0 { 30. } else { 40. })).line_height(px(if self.win_w < 800.0 { 36. } else { 46. })).child(div().text_color(rgb(FG)).child(greeting(now))).child(div().text_color(rgb(tone)).child(line)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(div().font_family(MONO).text_size(px(12.5)).text_color(rgb(MUTED)).child(sub))
                    .children((races > 0).then(|| {
                        div()
                            .id("den-race")
                            .h(px(26.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded_full()
                            .border_1()
                            .border_color(alpha(GREEN, 0.7))
                            .text_size(px(12.))
                            .text_color(rgb(GREEN))
                            .cursor_pointer()
                            .hover(|d| d.bg(alpha(GREEN, 0.12)))
                            .child(format!("{races} race{} to judge", if races == 1 { "" } else { "s" }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.race_open = true;
                                cx.notify();
                            }))
                    })),
            );

        // ── whoever needs you, as a paper card
        let ask = {
            let (a, l) = (self.cards_view(cx).or_else(|| self.ask_card(cx, true)), self.scheduled_view(cx));
            match (a, l) {
                (None, None) => None,
                (a, l) => Some(div().flex().flex_col().gap(px(26.)).children(a).children(l).into_any_element()),
            }
        };

        // ── the pack: one card each
        let since = Some(&self.den_since);
        let (cols, cw) = columns(avail, 14.0, 300.0);
        let mut pack = div().flex().flex_wrap().gap(px(14.));
        for (i, a) in agents.iter().take(MAX_CARDS).enumerate() {
            let c = state_color(a.status);
            let name = a.name.clone();
            let what = match a.status {
                AgentStatus::NeedsYou => "needs you",
                AgentStatus::Working => "working",
                AgentStatus::Idle => "idle",
                AgentStatus::Unknown => "ready",
            };
            let item = since.and_then(|v| v.iter().find(|s| s.tmux == a.name));
            // a hunting agent shows what it just printed; the rest show what you last asked of them
            let live_line = item.filter(|_| a.status == AgentStatus::Working).and_then(|s| s.last_lines.lines().rev().map(str::trim).find(|l| l.chars().any(|c| c.is_alphanumeric())).map(|l| l.chars().take(140).collect::<String>()));
            let note = live_line.clone().or_else(|| item.map(|s| s.last_prompt.trim().to_string()).filter(|p| !p.is_empty())).unwrap_or_else(|| crate::tools::short_path(&a.cwd));
            let stats = item.map(|s| crate::home::story_line(s.turns, s.files, s.usd)).filter(|s| !s.is_empty());
            // a hunting agent breathes, one that needs you pulses faster
            let glow = match a.status {
                AgentStatus::Working => 0.55 + 0.45 * (t * 2.4 + i as f32).sin().abs(),
                AgentStatus::NeedsYou => 0.5 + 0.5 * (t * 5.0).sin().abs(),
                _ => 1.0,
            };
            let mut note_el = div().flex_1().min_h_0().overflow_hidden().text_size(px(13.)).line_height(px(18.)).text_color(rgb(MUTED));
            if live_line.is_some() {
                note_el = note_el.font_family(MONO).text_size(px(12.)).text_color(rgb(STEEL));
            }
            let note_el = note_el.child(note);
            pack = pack.child(
                div()
                    .id(ElementId::Name(format!("den-a{i}").into()))
                    .w(px(cw))
                    .h(px(if cols == 1 { 104. } else { 132. }))
                    .p(px(16.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .rounded(px(16.))
                    .bg(alpha(PANEL, 0.92))
                    .border_1()
                    .border_color(if a.status == AgentStatus::NeedsYou { alpha(RED, 0.7) } else { alpha(LINE, 1.0) })
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL_HI)).border_color(rgb(ACCENT)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().size(px(10.)).flex_none().rounded_full().bg(alpha(c, glow)))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(18.)).text_color(rgb(FG)).child(crate::side::pretty(a)))
                            .child(div().flex_none().text_size(px(12.)).text_color(rgb(c)).child(what)),
                    )
                    .child(note_el)
                    .child(
                        div().flex_none().h(px(2.)).relative().rounded_full().bg(alpha(c, if a.status == AgentStatus::Working { 0.12 } else { 0.0 })).overflow_hidden().children((a.status == AgentStatus::Working).then(|| {
                            let x = (t * 0.45 + i as f32 * 0.21) % 1.3 - 0.3;
                            div().absolute().top_0().h_full().left(relative(x)).w(relative(0.3)).rounded_full().bg(alpha(c, 0.9))
                        })),
                    )
                    .children(stats.map(|s| div().flex_none().truncate().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(s)))
                    .with_animation(crate::fx::id("den-a", i as u32), crate::fx::ms(380 + 60 * i as u64, crate::fx::out_quint), |el, e| el.opacity(e).mt(px((1.0 - e) * 14.0))),
            );
        }
        if agents.len() > MAX_CARDS {
            pack = pack.child(
                div()
                    .id("den-more")
                    .w(px(cw))
                    .h(px(if cols == 1 { 104. } else { 132. }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(16.))
                    .border_1()
                    .border_color(rgb(LINE))
                    .text_size(px(14.))
                    .text_color(rgb(MUTED))
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(ACCENT)))
                    .child(format!("+{} more", agents.len() - MAX_CARDS))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.drawer_open = true;
                        cx.notify();
                    })),
            );
        }
        let pack_section = if agents.is_empty() {
            div().text_size(px(16.)).text_color(rgb(FAINT)).child("No agents yet. Tell an agent what to do below and the first one starts.")
        } else {
            pack
        };

        // ── the night, or the console when a `!command` ran
        let night = if !self.run_out.is_empty() || self.running.is_some() {
            let mut out = div().id("den-out").flex().flex_col().p(px(12.)).max_h(px(190.)).overflow_y_scroll().rounded(px(12.)).bg(alpha(0x000000, 0.45)).border_1().border_color(rgb(LINE)).font_family(MONO).text_size(px(11.));
            let skip = self.run_out.len().saturating_sub(40);
            for row in self.run_out.iter().skip(skip) {
                out = out.child(div().flex_none().whitespace_nowrap().text_color(rgb(MUTED)).child(row.text()));
            }
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(div().flex().justify_between().child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(if self.running.is_some() { "RUNNING ON THE VM" } else { "ON THE VM" })).child(
                    div().id("den-out-x").cursor_pointer().text_size(px(11.)).text_color(rgb(MUTED)).child("close").on_click(cx.listener(|this, _, _, cx| {
                        this.stop_command();
                        this.run_out.clear();
                        cx.notify();
                    })),
                ))
                .child(out)
        } else if let Some(d) = self.digest_view(cx) {
            d
        } else {
            let mut story: Vec<(u32, String, String)> = vec![];
            let mut inbox: Vec<_> = self.act.inbox.iter().collect();
            inbox.sort_by_key(|i| std::cmp::Reverse(i.ts));
            for i in inbox.iter().take(3) {
                let color = match i.kind {
                    InboxKind::NeedsYou | InboxKind::Failed => RED,
                    InboxKind::Done => GREEN,
                    InboxKind::Limit => AMBER,
                    InboxKind::Info => STEEL,
                };
                story.push((color, clock(i.ts), i.title.clone()));
            }
            if story.is_empty() {
                if let Some((ts, items)) = &self.act.since {
                    for it in items.iter().filter(|i| i.turns > 0 || i.files > 0).take(3) {
                        story.push((state_color(it.state), clock(*ts), format!("{} {}", it.tmux, crate::home::story_line(it.turns, it.files, it.usd))));
                    }
                }
            }
            let mut col = div().flex().flex_col().gap(px(8.));
            if story.is_empty() {
                return self.den_frame(pad, head, ask, pack_section, None, cx);
            }
            col = col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("THE NIGHT, IN ORDER"));
            for (k, (color, at_, text)) in story.into_iter().enumerate() {
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(color)))
                        .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(at_))
                        .child(div().min_w_0().truncate().text_size(px(15.)).text_color(rgb(FG)).child(text)),
                );
                let _ = k;
            }
            col
        };
        self.den_frame(pad, head, ask, pack_section, Some(night), cx)
    }

    /// The page: header, the card that needs you, the pack, the night, and the command line at the bottom.
    fn den_frame(&self, pad: f32, head: Div, ask: Option<AnyElement>, pack: Div, night: Option<Div>, cx: &mut Context<Self>) -> Div {
        let names: Vec<String> = self.tmux.iter().filter(|t| t.agent.is_some()).map(|t| t.name.clone()).collect();
        let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "Claude" };
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let draft = self.draft.trim();
        let hint = if draft.is_empty() {
            "task  ·  @name  ·  /best 3 task  ·  at 07:30 task  ·  !cmd".to_string()
        } else if draft.starts_with(';') {
            let (hits, rest) = crate::ext::by_trigger(self.ext_items(), draft);
            match hits.first() {
                Some(it) if it.needs_input() && rest.is_empty() => format!("{}: add what it is about, then enter", it.title),
                Some(it) => format!("{}: {}", it.kind(), it.title),
                None => "no recipe with that trigger. cmd+K > Your library lists them".to_string(),
            }
        } else {
            match bramble_logic::intent::parse(draft, &names) {
                Ok(bramble_logic::intent::Intent::Hunt(_)) => format!("a new {kind} hunt in {repo}, in its own worktree"),
                Ok(bramble_logic::intent::Intent::Tell { to, .. }) => format!("tell {to}; if it is busy it gets this when it goes idle"),
                Ok(bramble_logic::intent::Intent::All(_)) => format!("tell all {} agents", names.len()),
                Ok(bramble_logic::intent::Intent::Race { n, .. }) => format!("{n} {kind} hunts race this in {repo}; keep the best"),
                Ok(bramble_logic::intent::Intent::Run(_)) => "run on the VM, output shows above".to_string(),
                Ok(bramble_logic::intent::Intent::Later { h, m, .. }) => format!("starts at {h:02}:{m:02} on the VM, even if your Mac is asleep"),
                Err(e) => e,
            }
        };
        let bad = !draft.is_empty() && !draft.starts_with(';') && bramble_logic::intent::parse(draft, &names).is_err();
        let chipb = |id: &'static str, text: String| div().id(id).flex_none().h(px(28.)).px(px(10.)).flex().items_center().rounded(px(8.)).bg(rgb(BG)).cursor_pointer().hover(|d| d.bg(rgb(LINE))).text_size(px(12.)).text_color(rgb(MUTED)).child(text);
        let bar = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .px(px(20.))
                    .min_h(px(58.))
                    .rounded(px(18.))
                    .bg(alpha(PANEL, 0.96))
                    .border_1()
                    .border_color(if self.draft.is_empty() { alpha(LINE, 1.0) } else { alpha(ACCENT, 0.9) })
                    .child(div().text_color(rgb(ACCENT)).font_family(MONO).child("❯"))
                    .child(div().flex_1().min_w_0().text_size(px(16.)).text_color(rgb(FG)).child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)))
                    .child(chipb("den-kind", kind.to_string()).on_click(cx.listener(|this, _, _, cx| {
                        this.new_kind = if this.new_kind == AgentKind::Agy { AgentKind::Claude } else { AgentKind::Agy };
                        cx.notify();
                    })))
                    .child(chipb("den-repo", format!("in {repo}")).on_click(cx.listener(|this, _, _, cx| {
                        this.repo_pick = (this.repo_pick + 1) % this.repos.len().max(1);
                        cx.notify();
                    }))),
            )
            .child(div().px(px(22.)).text_size(px(12.5)).text_color(rgb(if bad { RED } else { FAINT })).child(hint));
        let mut scroll = div().id("den-scroll").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(26.)).child(head).children(ask).children(night).children(self.mesh_view(cx)).children(self.recent_view(cx));
        scroll = scroll.child(div().flex().flex_col().gap(px(12.)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("AGENTS")).child(pack));
        div().size_full().flex().flex_col().gap(px(18.)).px(px(pad)).pt(px(34.)).pb(px(crate::home::DOCK_ROOM + 6.)).font_family(UI).child(scroll).child(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::columns;

    #[test]
    fn cards_fill_the_row() {
        let (n, w) = columns(1000.0, 14.0, 300.0);
        assert_eq!(n, 3);
        assert!((w * 3.0 + 28.0 - 1000.0).abs() < 0.01);
        assert_eq!(columns(100.0, 14.0, 300.0).0, 1);
    }
}
