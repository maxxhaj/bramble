//! Den: Home is a living map. Every project is a node, sized by how much is happening in it; every agent orbits its
//! project (fast while it hunts, pulsing when it needs you). Click a node for its agents and actions. Over the map:
//! how the pack is, the vitals, the night's story, and one command line that talks to the whole pack.

use std::sync::OnceLock;

use bramble_proto::*;
use gpui_kit::*;


use crate::view::{alpha, ACCENT, BG, FAINT, FG, LINE, MONO, MUTED, PANEL, RED, UI};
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

impl Brambler {
    /// Home: your projects and what is running in them, what needs you, and one line to tell the pack something.
    pub(crate) fn den(&self, cx: &mut Context<Self>) -> Div {
        let pad = if self.win_w < 800.0 { 14.0 } else { 20.0 };
        let ask = match (self.cards_view(cx).or_else(|| self.ask_card(cx, true)), self.scheduled_view(cx)) {
            (None, None) => None,
            (a, l) => Some(div().flex().flex_col().gap(px(20.)).children(a).children(l).into_any_element()),
        };
        // a `!command` typed below prints here
        let console = (!self.run_out.is_empty() || self.running.is_some()).then(|| {
            let mut out = div().id("den-out").flex().flex_col().p(px(12.)).max_h(px(190.)).overflow_y_scroll().rounded(px(10.)).bg(rgb(PANEL)).font_family(MONO).text_size(px(11.));
            for row in self.run_out.iter().skip(self.run_out.len().saturating_sub(40)) {
                out = out.child(div().flex_none().whitespace_nowrap().text_color(rgb(MUTED)).child(row.text()));
            }
            div().flex().flex_col().gap(px(6.)).child(div().flex().justify_between().child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(if self.running.is_some() { "Running on the VM" } else { "On the VM" })).child(div().id("den-out-x").cursor_pointer().text_size(px(11.)).text_color(rgb(MUTED)).child("close").on_click(cx.listener(|this, _, _, cx| {
                this.stop_command();
                this.run_out.clear();
                cx.notify();
            })))).child(out)
        });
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
        let chipb = |id: &'static str, text: String| div().id(id).flex_none().h(px(28.)).px(px(10.)).flex().items_center().rounded(px(8.)).bg(rgb(BG)).cursor_pointer().hover(|d| d.bg(rgb(LINE))).text_size(px(11.)).text_color(rgb(MUTED)).child(text);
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
                    .rounded(px(8.))
                    .bg(alpha(PANEL, 0.96))
                    .border_1()
                    .border_color(if self.draft.is_empty() { alpha(LINE, 1.0) } else { alpha(ACCENT, 0.9) })
                    .child(div().text_color(rgb(ACCENT)).font_family(MONO).child("❯"))
                    .child(div().flex_1().min_w_0().text_size(px(14.)).text_color(rgb(FG)).child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)))
                    .child(chipb("den-kind", kind.to_string()).on_click(cx.listener(|this, _, _, cx| {
                        this.new_kind = if this.new_kind == AgentKind::Agy { AgentKind::Claude } else { AgentKind::Agy };
                        cx.notify();
                    })))
                    .child(chipb("den-repo", format!("in {repo}")).on_click(cx.listener(|this, _, _, cx| {
                        this.repo_pick = (this.repo_pick + 1) % this.repos.len().max(1);
                        cx.notify();
                    }))),
            )
            .child(div().px(px(22.)).text_size(px(11.5)).text_color(rgb(if bad { RED } else { FAINT })).child(hint));
        let scroll = div()
            .id("den-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .child(div().flex().flex_col().gap(px(20.)).w_full().pb(px(12.)).child(self.projects_head(cx)).children(self.new_project_row(cx)).children(ask).children(self.company_view(cx)).children(console).child(self.projects_view(cx)).children(self.mesh_view(cx)));
        div().size_full().flex().flex_col().gap(px(14.)).px(px(pad)).pt(px(16.)).pb(px(crate::home::DOCK_ROOM + 6.)).font_family(UI).child(scroll).child(bar)
    }
}
