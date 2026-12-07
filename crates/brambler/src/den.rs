//! Den: Home is a living map. Every project is a node, sized by how much is happening in it; every agent orbits its
//! project (fast while it hunts, pulsing when it needs you). Click a node for its agents and actions. Over the map:
//! how the pack is, the vitals, the night's story, and one command line that talks to the whole pack.

use std::sync::OnceLock;

use bramble_proto::*;
use gpui_kit::*;


use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, STEEL, UI};
use crate::Brambler;

/// Seconds east of UTC on this Mac, asked of `date` once.
fn tz_offset() -> i64 {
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

/// One line of the night told as prose: (text, is the agent's name).
pub fn tell(kind: &InboxKind, title: &str, body: &str) -> Vec<(String, bool)> {
    // "Claude finished · herd-vm" -> who = herd-vm
    let who = title.rsplit_once(" · ").map_or("", |x| x.1).trim();
    let tail = |s: &str| if body.trim().is_empty() { String::new() } else { format!("{s}{}", body.trim().lines().next().unwrap_or("").chars().take(120).collect::<String>()) };
    if who.is_empty() {
        return vec![(title.to_string(), false)];
    }
    let said = match kind {
        InboxKind::Done => format!(" finished.{}", tail(" ")),
        InboxKind::NeedsYou => " stopped and asked you something. It is still waiting.".to_string(),
        InboxKind::Limit => " hit its limit and waited.".to_string(),
        InboxKind::Failed => format!(" failed.{}", tail(" ")),
        InboxKind::Info => format!(" {}", title.split(" · ").next().unwrap_or("").to_lowercase()),
    };
    vec![(who.to_string(), true), (said, false)]
}

const WIDE: f32 = 880.0;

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
            (_, w) if w > 0 => (format!("{w} {} hunting.", if w == 1 { "is" } else { "are" }), AMBER),
            _ => ("The pack is resting.".to_string(), GREEN),
        };
        let wide = self.win_w >= WIDE;
        let pad = if self.win_w < 800.0 { 22.0 } else { 44.0 };

        // ── header: a greeting, one sentence of numbers
        let (turns, usd, files): (u32, f64, u32) = self.den_since.iter().fold((0, 0.0, 0), |a, s| (a.0 + s.turns, a.1 + s.usd, a.2 + s.files));
        let sub = if self.conn != crate::Conn::Online {
            self.conn_line().1
        } else if turns + files > 0 || usd > 0.0 {
            format!("In the last eight hours the pack ran {turns} turns, changed {files} files and spent ${usd:.2}.")
        } else {
            format!("{} agent{} on the VM, all quiet.", agents.len(), if agents.len() == 1 { "" } else { "s" })
        };
        let races = self.open_races();
        let head = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(div().flex().flex_wrap().gap(px(12.)).text_size(px(42.)).line_height(px(48.)).child(div().text_color(rgb(FG)).child(greeting(now))).child(div().text_color(rgb(tone)).child(line)))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(14.))
                    .child(div().text_size(px(15.)).text_color(rgb(MUTED)).child(sub))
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

        // ── the night, told: oldest first, a line down the side, a sentence each
        let mut story: Vec<(u32, i64, Vec<(String, bool)>)> = vec![];
        let mut inbox: Vec<&InboxItem> = self.act.inbox.iter().collect();
        inbox.sort_by_key(|i| std::cmp::Reverse(i.ts));
        for i in inbox.iter().take(6) {
            let color = match i.kind {
                InboxKind::NeedsYou | InboxKind::Failed => RED,
                InboxKind::Done => GREEN,
                InboxKind::Limit => AMBER,
                InboxKind::Info => STEEL,
            };
            story.push((color, i.ts, tell(&i.kind, &i.title, &i.body)));
        }
        for s in self.den_since.iter().filter(|s| s.turns > 0 || s.files > 0) {
            let who = s.tmux.clone();
            story.push((state_color(s.state), now, vec![(who, true), (format!(" {}.", crate::home::story_line(s.turns, s.files, s.usd)), false)]));
        }
        story.sort_by_key(|x| x.1);
        let skip = story.len().saturating_sub(7);
        let mut night = div().relative().flex().flex_col().gap(px(20.)).pl(px(26.));
        night = night.child(div().absolute().left(px(4.)).top(px(8.)).bottom(px(8.)).w(px(1.)).bg(rgb(LINE)));
        if story.is_empty() {
            night = night.child(div().text_size(px(17.)).text_color(rgb(MUTED)).child("Quiet so far. Tell the pack what to do and the story starts here."));
        }
        let n = story.len() as u32;
        for (k, (color, ts, parts)) in story.into_iter().skip(skip).enumerate() {
            let mut text = String::new();
            let mut marks = vec![];
            for (p, bold) in &parts {
                if *bold {
                    marks.push((text.len()..text.len() + p.len(), HighlightStyle { color: Some(rgb(FG).into()), ..Default::default() }));
                }
                text.push_str(p);
            }
            night = night.child(
                div()
                    .id(ElementId::Name(format!("den-s{k}").into()))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().absolute().left(px(-26.)).top(px(5.)).size(px(9.)).rounded_full().bg(rgb(color)))
                    .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(if ts >= now - 5 { "lately".to_string() } else { clock(ts) }))
                    .child(div().max_w(px(640.)).text_size(px(18.)).line_height(px(26.)).text_color(rgb(MUTED)).child(StyledText::new(text).with_highlights(marks)))
                    .with_animation(crate::fx::id("den-s", n * 10 + k as u32), crate::fx::ms(420 + 110 * k as u64, crate::fx::out_quint), |el, e| el.opacity(e).ml(px((1.0 - e) * 22.0))),
            );
        }
        let story_col = div().flex_1().min_w_0().flex().flex_col().gap(px(16.)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("THE NIGHT, IN ORDER")).child(night);

        // ── right: whoever is waiting on you, as paper; then the pack
        let ask = self.ask_card(cx, true);
        let mut waiting = div().flex().flex_col().gap(px(12.)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(if need > 0 { format!("WAITING ON YOU · {need}") } else { "WAITING ON YOU".to_string() }));
        waiting = match ask {
            Some(card) => waiting.child(card),
            None => waiting.child(div().text_size(px(15.)).text_color(rgb(MUTED)).child("Nothing. When an agent stops to ask, it lands here as a card.")),
        };
        let mut pack = div().flex().flex_col().gap(px(2.)).child(div().mb(px(8.)).text_size(px(11.)).text_color(rgb(FAINT)).child("THE PACK"));
        for (i, a) in agents.iter().take(12).enumerate() {
            let c = state_color(a.status);
            let name = a.name.clone();
            let what = match a.status {
                AgentStatus::NeedsYou => "needs you",
                AgentStatus::Working => "hunting",
                AgentStatus::Idle => "resting",
                AgentStatus::Unknown => "ready",
            };
            let glow = match a.status {
                AgentStatus::Working => 0.55 + 0.45 * (t * 2.4 + i as f32).sin().abs(),
                AgentStatus::NeedsYou => 0.5 + 0.5 * (t * 5.0).sin().abs(),
                _ => 1.0,
            };
            pack = pack.child(
                div()
                    .id(ElementId::Name(format!("den-a{i}").into()))
                    .h(px(38.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .bg(if a.status == AgentStatus::NeedsYou { alpha(RED, 0.1) } else { alpha(PANEL, 0.0) })
                    .hover(|d| d.bg(alpha(PANEL_HI, 1.0)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(div().size(px(9.)).flex_none().rounded_full().bg(alpha(c, glow)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).text_color(rgb(FG)).child(crate::side::pretty(a)))
                    .child(div().flex_none().text_size(px(12.)).text_color(rgb(if a.status == AgentStatus::NeedsYou { RED } else { MUTED })).child(what)),
            );
        }
        if agents.is_empty() {
            pack = pack.child(div().text_size(px(14.)).text_color(rgb(FAINT)).child("No agents yet. Tell the pack what to do below."));
        }
        let side = div().flex().flex_col().gap(px(26.)).child(waiting).child(pack);

        let console = (!self.run_out.is_empty() || self.running.is_some()).then(|| {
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
        });
        let cols = if wide { div().flex().gap(px(56.)).child(story_col).child(div().w(px(380.)).flex_none().child(side)) } else { div().flex().flex_col().gap(px(30.)).child(side).child(story_col) };
        self.den_frame(pad, head, cols, console, cx)
    }

    /// The page: header, the two columns, the console, and the command line at the bottom.
    fn den_frame(&self, pad: f32, head: Div, cols: Div, console: Option<Div>, cx: &mut Context<Self>) -> Div {
        let names: Vec<String> = self.tmux.iter().filter(|t| t.agent.is_some()).map(|t| t.name.clone()).collect();
        let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "Claude" };
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let draft = self.draft.trim();
        let hint = if draft.is_empty() {
            "task = hunt  ·  @name tells  ·  /best 3 task = race  ·  ;recipe  ·  !cmd on the VM".to_string()
        } else if draft.starts_with(';') {
            let (hits, rest) = crate::ext::by_trigger(self.ext_items(), draft);
            match hits.first() {
                Some(it) if it.needs_input() && rest.is_empty() => format!("{}: add what it is about, then enter", it.title),
                Some(it) => format!("{}: {}", it.kind(), it.title),
                None => "no recipe with that trigger. cmd+K > Your library lists them".to_string(),
            }
        } else {
            match crate::intent::parse(draft, &names) {
                Ok(crate::intent::Intent::Hunt(_)) => format!("a new {kind} hunt in {repo}, in its own worktree"),
                Ok(crate::intent::Intent::Tell { to, .. }) => format!("tell {to}; if it is busy it gets this when it goes idle"),
                Ok(crate::intent::Intent::All(_)) => format!("tell all {} agents", names.len()),
                Ok(crate::intent::Intent::Race { n, .. }) => format!("{n} {kind} hunts race this in {repo}; keep the best"),
                Ok(crate::intent::Intent::Run(_)) => "run on the VM, output shows above".to_string(),
                Err(e) => e,
            }
        };
        let bad = !draft.is_empty() && !draft.starts_with(';') && crate::intent::parse(draft, &names).is_err();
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
        let scroll = div().id("den-scroll").flex_1().min_h_0().overflow_y_scroll().flex().flex_col().gap(px(34.)).child(head).child(cols).children(console);
        div().size_full().flex().flex_col().gap(px(18.)).px(px(pad)).pt(px(34.)).pb(px(crate::home::DOCK_ROOM + 6.)).font_family(UI).child(scroll).child(bar)
    }
}

#[cfg(test)]
mod tests {
    use super::tell;
    use bramble_proto::InboxKind;

    #[test]
    fn the_night_reads_like_a_sentence() {
        let l = tell(&InboxKind::Done, "Claude finished · herd-vm", "");
        assert_eq!(l[0], ("herd-vm".to_string(), true));
        assert!(l[1].0.contains("finished"));
        assert_eq!(tell(&InboxKind::Info, "plain", "")[0].1, false);
    }
}
