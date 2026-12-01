//! Home: one clean screen. A header line, a command bar for new tasks, and
//! two columns — the agents you have (with launchers) and your projects.
//! Native GPUI only; terminal cells live in panes, never here.

use bramble_proto::{AgentKind, AgentStatus};
use gpui_kit::*;

use crate::view::{alpha, human_bytes, icon, label, pip, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, RED};
use crate::Brambler;

const ROW: f32 = 34.0;

/// A plain section: label on a rule, then content. No boxes inside boxes.
fn section(title: &str, right: impl IntoElement, body: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w_0()
        .child(div().h(px(32.)).flex().items_center().justify_between().border_b_1().border_color(rgb(LINE)).child(label(title, MUTED)).child(right))
        .child(body)
}

impl Brambler {
    fn mini_btn(&self, id: &'static str, ic: &'static str, text: &'static str, run: impl Fn(&mut Self) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(24.))
            .px(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .border_1()
            .border_color(rgb(LINE))
            .hover(|d| d.border_color(rgb(ACCENT)).bg(alpha(ACCENT, 0.08)))
            .on_click(cx.listener(move |this, _, _, cx| {
                run(this);
                cx.notify();
            }))
            .child(icon(ic, 12., MUTED))
            .child(div().text_size(px(11.)).text_color(rgb(FG)).child(text))
    }

    pub(crate) fn home(&self, cx: &mut Context<Self>) -> Div {
        // ── agents
        let mut list: Vec<_> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        list.sort_by_key(|t| (t.status != AgentStatus::NeedsYou, t.status != AgentStatus::Working, t.name.clone()));
        let need = list.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let mut agents = div().flex().flex_col();
        for (i, t) in list.iter().enumerate() {
            let (c, st) = match t.status {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "working"),
                AgentStatus::Idle => (GREEN, "idle"),
                AgentStatus::Unknown => (FAINT, "ready"),
            };
            let kind = if t.agent == Some(AgentKind::Agy) { "agy" } else { "claude" };
            let name = t.name.clone();
            agents = agents.child(
                div()
                    .id(ElementId::Name(format!("ha{i}").into()))
                    .h(px(ROW))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .border_b_1()
                    .border_color(rgb(PANEL))
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(pip(7., c))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(rgb(FG)).child(crate::side::pretty(t)))
                    .child(div().w(px(52.)).flex_none().text_size(px(11.)).text_color(rgb(FAINT)).child(kind))
                    .child(div().w(px(72.)).flex_none().text_size(px(11.)).text_color(rgb(c)).child(st)),
            );
        }
        if list.is_empty() {
            agents = agents.child(div().h(px(ROW)).px(px(4.)).flex().items_center().text_size(px(12.)).text_color(rgb(FAINT)).child("no agents running"));
        }
        let launch = div()
            .flex()
            .gap(px(6.))
            .child(self.mini_btn("hl-claude", "bot", "claude", |t| t.new_session(Some(AgentKind::Claude)), cx))
            .child(self.mini_btn("hl-agy", "sparkles", "agy", |t| t.new_session(Some(AgentKind::Agy)), cx))
            .child(self.mini_btn("hl-team", "users", "team", |t| t.new_team(), cx))
            .child(self.mini_btn("hl-shell", "terminal", "shell", |t| t.new_session(None), cx));

        // ── projects
        let mut projects = div().id("hp").flex().flex_col().overflow_y_scroll().max_h(px(420.));
        for (i, r) in self.repos.iter().enumerate() {
            let on = i == self.repo_pick;
            let live = self.tmux.iter().filter(|t| t.cwd.starts_with(&r.path)).count();
            projects = projects.child(
                div()
                    .id(ElementId::Name(format!("hr{i}").into()))
                    .h(px(ROW))
                    .px(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .cursor_pointer()
                    .border_b_1()
                    .border_color(rgb(PANEL))
                    .bg(if on { alpha(ACCENT, 0.08) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo_pick = i;
                        cx.notify();
                    }))
                    .child(div().w(px(3.)).h(px(16.)).flex_none().bg(if on { rgb(ACCENT).into() } else { alpha(BG, 0.0) }))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(rgb(if on { 0xffffff } else { FG })).child(r.name.clone()))
                    .children((live > 0).then(|| div().flex_none().text_size(px(11.)).text_color(rgb(GREEN)).child(format!("{live} live"))))
                    .child(div().w(px(96.)).flex_none().truncate().text_size(px(11.)).text_color(rgb(FAINT)).child(r.branch.clone()))
                    .child(div().w(px(34.)).flex_none().text_size(px(11.)).text_color(rgb(if r.dirty > 0 { AMBER } else { FAINT })).child(if r.dirty > 0 { format!("±{}", r.dirty) } else { String::new() })),
            );
        }

        // ── header line
        let host = if self.server.is_empty() { self.host.clone() } else { self.server.clone() };
        let vit = self.machine.as_ref().map(|m| format!("cpu {:.0}%  ram {}/{}  load {:.2}", m.cpu * 100.0, human_bytes(m.mem_used), human_bytes(m.mem_total), m.load1)).unwrap_or_default();
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).text_color(rgb(FG)).child(host))
                    .children((need > 0).then(|| div().px(px(6.)).h(px(20.)).flex().items_center().bg(rgb(RED)).text_size(px(11.)).font_weight(FontWeight::BOLD).text_color(rgb(BG)).child(format!("{need} need you")))),
            )
            .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(vit));

        // ── command bar: describe a task, enter starts it in its own worktree
        let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "claude" };
        let bar = div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(12.))
            .min_h(px(40.))
            .bg(rgb(PANEL))
            .border_1()
            .border_color(if self.draft.is_empty() { rgb(LINE) } else { rgb(ACCENT) })
            .child(div().flex_none().text_size(px(13.)).font_weight(FontWeight::BOLD).text_color(rgb(ACCENT)).child(">"))
            .child(div().flex_1().min_w_0().text_size(px(13.)).text_color(rgb(FG)).child(gpui_kit::component::input::Textarea::new(&self.composer).appearance(false)))
            .child(
                div()
                    .id("kind")
                    .flex_none()
                    .px(px(6.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .border_1()
                    .border_color(rgb(LINE))
                    .hover(|d| d.border_color(rgb(ACCENT)))
                    .text_size(px(11.))
                    .text_color(rgb(MUTED))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.new_kind = if this.new_kind == AgentKind::Agy { AgentKind::Claude } else { AgentKind::Agy };
                        cx.notify();
                    }))
                    .child(format!("{kind} in {repo}")),
            );

        div().size_full().child(
            div()
                .id("home")
                .size_full()
                .overflow_y_scroll()
                .bg(rgb(BG))
                .px(px(32.))
                .py(px(24.))
                .font_family(MONO)
                .flex()
                .flex_col()
                .gap(px(20.))
                .child(header)
                .child(bar)
                .child(
                    div()
                        .flex()
                        .gap(px(32.))
                        .child(section("agents", launch, agents).flex_1())
                        .child(section("projects", div().text_size(px(11.)).text_color(rgb(FAINT)).child(format!("{}", self.repos.len())), projects).flex_1()),
                ),
        )
    }
}
