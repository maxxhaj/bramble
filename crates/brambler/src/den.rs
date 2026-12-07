//! Den: Home as a story. A greeting that says how the pack is, the night in order, what is waiting on you
//! as a paper card, the pack, and one command line. The old vitals (rings, ports, console) live behind "vitals".

use std::sync::OnceLock;

use bramble_proto::*;
use gpui_kit::*;

use crate::view::{alpha, keycap, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, PANEL_HI, RED, STEEL, MONO, UI};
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

fn clock(ts: i64) -> String {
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

fn kicker(text: &'static str) -> Div {
    div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(FAINT)).child(text)
}

impl Brambler {
    pub(crate) fn den(&self, cx: &mut Context<Self>) -> Div {
        let now = crate::activity::now_s();
        let mut agents: Vec<_> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        agents.sort_by_key(|t| (t.status != AgentStatus::NeedsYou, t.status != AgentStatus::Working, t.name.clone()));
        let need = agents.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let working = agents.iter().filter(|t| t.status == AgentStatus::Working).count();
        let (line, tone) = match (need, working) {
            (n, _) if n > 0 => (format!("{n} of them need{} you.", if n == 1 { "s" } else { "" }), RED),
            (_, w) if w > 0 => (format!("{w} {} hunting.", if w == 1 { "is" } else { "are" }), AMBER),
            _ => ("The pack is resting.".to_string(), GREEN),
        };
        let week: f64 = self.act.usage.as_ref().map_or(0.0, |u| u.accounts.iter().map(|a| a.usd_7d).sum());
        let sub = if self.conn != crate::Conn::Online {
            self.conn_line().1
        } else {
            let mut s = format!("{} agent{} on {}", agents.len(), if agents.len() == 1 { "" } else { "s" }, if self.server.is_empty() { &self.host } else { &self.server });
            if let Some(m) = &self.machine {
                s += &format!(", load {:.2} on {} cores", m.load1, m.cores);
            }
            if week >= 1.0 {
                s += &format!(", ${week:.0} this week");
            }
            s + "."
        };
        let wide = self.win_w - self.side_w() >= 1000.0;
        let pad = if wide { 56.0 } else { 28.0 };

        // ── header
        let head = div()
            .flex()
            .flex_none()
            .items_start()
            .justify_between()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap(px(14.))
                            .text_size(px(if wide { 46. } else { 34. }))
                            .line_height(px(if wide { 54. } else { 40. }))
                            .child(div().text_color(rgb(FG)).child(greeting(now)))
                            .child(div().text_color(rgb(tone)).child(line)),
                    )
                    .child(div().max_w(px(680.)).text_size(px(15.)).line_height(px(22.)).text_color(rgb(MUTED)).child(sub)),
            )
            .child(keycap("den-vitals", "vitals".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                this.home_vitals = true;
                cx.notify();
            })));

        // ── the night, in order: inbox events with real times, else what each agent did while you were away
        let mut story: Vec<(u32, String, String, String)> = vec![]; // colour, clock, sentence, detail
        let mut inbox: Vec<_> = self.act.inbox.iter().collect();
        inbox.sort_by_key(|i| std::cmp::Reverse(i.ts));
        for i in inbox.iter().take(6) {
            let color = match i.kind {
                InboxKind::NeedsYou | InboxKind::Failed => RED,
                InboxKind::Done => GREEN,
                InboxKind::Limit => AMBER,
                InboxKind::Info => STEEL,
            };
            let detail = i.body.lines().rev().find(|l| l.trim().len() > 6).unwrap_or("").trim().chars().take(96).collect::<String>();
            story.push((color, clock(i.ts), i.title.clone(), detail));
        }
        if story.is_empty() {
            if let Some((ts, items)) = &self.act.since {
                for it in items.iter().filter(|i| i.turns > 0 || i.files > 0).take(5) {
                    let color = if it.state == AgentStatus::NeedsYou { RED } else if it.state == AgentStatus::Working { AMBER } else { GREEN };
                    story.push((color, clock(*ts), format!("{} {}", it.tmux, crate::home::story_line(it.turns, it.files, it.usd)), it.last_prompt.chars().take(80).collect()));
                }
            }
        }
        let mut night = div().relative().flex_1().min_w_0().pl(px(26.)).flex().flex_col().gap(px(20.));
        night = night.child(div().absolute().left(px(5.)).top(px(30.)).bottom(px(6.)).w(px(1.)).bg(alpha(LINE, 1.0))).child(kicker("THE NIGHT, IN ORDER"));
        if story.is_empty() {
            night = night.child(div().text_size(px(20.)).text_color(rgb(MUTED)).child("Nothing has happened yet. Tell the pack what to do below."));
        }
        let n = story.len() as u32;
        for (k, (color, at, text, detail)) in story.into_iter().enumerate() {
            night = night.child(
                div()
                    .id(ElementId::Name(format!("den-s{k}").into()))
                    .relative()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(div().absolute().left(px(-26.)).top(px(7.)).size(px(11.)).rounded_full().bg(rgb(color)))
                    .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(at))
                    .child(div().text_size(px(21.)).line_height(px(27.)).text_color(rgb(FG)).child(text))
                    .children((!detail.is_empty()).then(|| div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).truncate().child(detail)))
                    .with_animation(crate::fx::id("den-s", n * 10 + k as u32), crate::fx::ms(420 + 120 * k as u64, crate::fx::out_quint), |el, e| el.opacity(e).ml(px((1.0 - e) * 22.0))),
            );
        }

        // ── right: what waits on you, then the pack
        let ask = self.ask_card(cx, true).unwrap_or_else(|| {
            div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(20.))
                .rounded(px(18.))
                .border_1()
                .border_color(rgb(LINE))
                .child(div().text_size(px(22.)).text_color(rgb(FG)).child("Nothing needs you."))
                .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child("When an agent stops to ask, it lands here as a card you can answer in one tap."))
                .into_any_element()
        });
        let mut pack = div().flex().flex_col().gap(px(2.));
        for (i, ag) in agents.iter().take(8).enumerate() {
            let (c, word) = match ag.status {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "hunting"),
                AgentStatus::Idle => (GREEN, "resting"),
                AgentStatus::Unknown => (FAINT, "ready"),
            };
            let glow = if ag.status == AgentStatus::Working { 0.45 + 0.55 * (0.5 + 0.5 * (self.started.elapsed().as_secs_f32() * 3.0 + i as f32).sin()) } else { 1.0 };
            let name = ag.name.clone();
            pack = pack.child(
                div()
                    .id(ElementId::Name(format!("den-a{i}").into()))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .px(px(12.))
                    .h(px(40.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .bg(if ag.status == AgentStatus::NeedsYou { alpha(RED, 0.1) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(div().size(px(8.)).flex_none().rounded_full().bg(alpha(c, glow)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(15.)).text_color(rgb(FG)).child(crate::side::pretty(ag)))
                    .child(div().text_size(px(12.)).text_color(rgb(if ag.status == AgentStatus::NeedsYou { RED } else { MUTED })).child(word)),
            );
        }
        if agents.is_empty() {
            pack = pack.child(div().px(px(12.)).text_size(px(13.)).text_color(rgb(FAINT)).child("No agents yet."));
        }
        let right = div().w(px(if wide { 430. } else { 360. })).flex_none().flex().flex_col().gap(px(14.)).child(kicker("WAITING ON YOU")).child(ask).child(div().mt(px(8.)).child(kicker("THE PACK"))).child(pack);

        // ── one command line
        let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "Claude" };
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let chip = |id: &'static str, text: String| div().id(id).flex_none().h(px(28.)).px(px(10.)).flex().items_center().rounded(px(8.)).bg(rgb(BG)).cursor_pointer().hover(|d| d.bg(rgb(LINE))).text_size(px(12.)).text_color(rgb(MUTED)).child(text);
        let bar = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(14.))
            .px(px(20.))
            .min_h(px(58.))
            .rounded(px(16.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(if self.draft.is_empty() { alpha(LINE, 1.0) } else { alpha(ACCENT, 0.9) })
            .child(div().text_color(rgb(ACCENT)).font_family(MONO).child("❯"))
            .child(div().flex_1().min_w_0().text_size(px(16.)).text_color(rgb(FG)).child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)))
            .child(chip("den-kind", kind.to_string()).on_click(cx.listener(|this, _, _, cx| {
                this.new_kind = if this.new_kind == AgentKind::Agy { AgentKind::Claude } else { AgentKind::Agy };
                cx.notify();
            })))
            .child(chip("den-repo", format!("in {repo}")).on_click(cx.listener(|this, _, _, cx| {
                this.repo_pick = (this.repo_pick + 1) % this.repos.len().max(1);
                cx.notify();
            })));

        // what the line will do, read live as you type
        let names: Vec<String> = agents.iter().map(|t| t.name.clone()).collect();
        let hint = if self.draft.trim().is_empty() {
            "a task starts a hunt   ·   @name tells one agent   ·   @all tells everyone   ·   /best 3 task races three   ·   ! runs on the VM".to_string()
        } else {
            match crate::intent::parse(&self.draft, &names) {
                Ok(crate::intent::Intent::Hunt(_)) => format!("a new {} hunt in {repo}, in its own worktree", kind),
                Ok(crate::intent::Intent::Tell { to, .. }) => format!("tell {to}; if it is busy it gets this when it goes idle"),
                Ok(crate::intent::Intent::All(_)) => format!("tell all {} agents", names.len()),
                Ok(crate::intent::Intent::Race { n, .. }) => format!("{n} {kind} hunts race this in {repo}; keep the best"),
                Ok(crate::intent::Intent::Run(_)) => "run on the VM (output in vitals)".to_string(),
                Err(e) => e,
            }
        };
        let hint_bad = !self.draft.trim().is_empty() && crate::intent::parse(&self.draft, &names).is_err();
        let hint = div().flex_none().px(px(22.)).text_size(px(12.5)).text_color(rgb(if hint_bad { RED } else { FAINT })).child(hint);
        let body = if wide { div().flex().flex_1().min_h_0().gap(px(48.)).child(div().id("den-night").flex_1().min_w_0().overflow_y_scroll().child(night)).child(right).into_any_element() } else { div().id("den-body").flex().flex_col().flex_1().min_h_0().overflow_y_scroll().gap(px(28.)).child(right).child(night).into_any_element() };
        div().size_full().flex().flex_col().gap(px(30.)).px(px(pad)).pt(px(34.)).pb(px(crate::home::DOCK_ROOM)).font_family(UI).child(head).child(body).child(div().flex_none().flex().flex_col().gap(px(8.)).child(bar).child(hint))
    }
}
