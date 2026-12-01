//! The sidebar, the way bramble always looked: what is running, what needs
//! you, and three ways to start something. tmux sessions (claude, agy,
//! shells) are first-class: they persist, and clicking one attaches.

use bramble_proto::{AgentKind, AgentStatus, ClientMsg, SessionId, TmuxSession};
use gpui_kit::*;

use crate::sys::Mode;
use crate::view::{alpha, small_caps, ACCENT, AMBER, BG, DISPLAY, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RAIL, RED};
use crate::{Brambler, View};

pub const SIDE: f32 = 272.0;

fn status_of(s: AgentStatus, agent: bool) -> (u32, &'static str) {
    match (s, agent) {
        (AgentStatus::NeedsYou, _) => (RED, "needs you"),
        (AgentStatus::Working, _) => (AMBER, "working"),
        (AgentStatus::Idle, true) => (GREEN, "idle"),
        (_, true) => (GREEN, "ready"),
        _ => (0x806d72, "shell"),
    }
}

/// "agentdeck_herd-vm-claude_f90bbed7" → "herd-vm"; "home2" → "home2".
pub fn pretty(t: &TmuxSession) -> String {
    let n = t.name.strip_prefix("agentdeck_").unwrap_or(&t.name);
    let n = match n.rsplit_once('_') {
        Some((a, b)) if b.len() >= 6 && b.chars().all(|c| c.is_ascii_hexdigit()) => a,
        _ => n,
    };
    let n = n.strip_suffix("-claude").or_else(|| n.strip_suffix("-agy")).unwrap_or(n);
    n.to_string()
}

impl Brambler {
    /// Far-left icon rail (Opera GX style): one square per surface, neon when active.
    pub(crate) fn rail(&self, cx: &mut Context<Self>) -> Div {
        let need = self.tmux.iter().filter(|t| t.status == AgentStatus::NeedsYou).count() + self.runs.iter().filter(|r| r.status == AgentStatus::NeedsYou).count();
        let mut col = div().w(px(RAIL)).flex_none().h_full().flex().flex_col().items_center().pt(px(6.)).gap(px(2.)).bg(rgb(0x090708)).border_r_1().border_color(rgb(LINE));
        let home_on = self.mode == Mode::Work && self.view == View::Board;
        col = col.child(
            div()
                .id("rail-home")
                .relative()
                .w(px(RAIL))
                .h(px(58.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(4.))
                .cursor_pointer()
                .bg(if home_on { alpha(ACCENT, 0.08) } else { alpha(BG, 0.0) })
                .hover(|d| d.bg(alpha(ACCENT, 0.12)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set_mode(Mode::Work);
                    this.view = View::Board;
                    this.want_focus = Some(false);
                    cx.notify();
                }))
                .children(home_on.then(|| div().absolute().left_0().top(px(10.)).w(px(3.)).h(px(38.)).bg(rgb(ACCENT))))
                .child(svg().path("icons/layout-grid.svg").size(px(21.)).text_color(rgb(if home_on { ACCENT } else { 0x8a777c })))
                .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(10.5)).text_color(rgb(if home_on { ACCENT } else { 0x8a777c })).child("HOME")),
        );
        for (m, icon, label, _key) in [
            (Mode::Work, "icons/square-terminal.svg", "SESSIONS", "J"),
            (Mode::Procs, "icons/cpu.svg", "PROCS", "P"),
            (Mode::Units, "icons/server-cog.svg", "SERVICES", "U"),
            (Mode::Files, "icons/folder-open.svg", "FILES", "O"),
        ] {
            let on = self.mode == m && !(m == Mode::Work && self.view == View::Board);
            let c = if on { ACCENT } else { 0x8a777c };
            col = col.child(
                div()
                    .id(label)
                    .relative()
                    .w(px(RAIL))
                    .h(px(58.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(4.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.08) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(alpha(ACCENT, 0.12)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_mode(m);
                        if m == Mode::Work {
                            if let Some(p) = this.panes.first().copied() {
                                this.view = View::Term(p);
                            }
                        }
                        cx.notify();
                    }))
                    .children(on.then(|| div().absolute().left_0().top(px(10.)).w(px(3.)).h(px(38.)).bg(rgb(ACCENT))))
                    .child(svg().path(icon).size(px(21.)).text_color(rgb(c)))
                    .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(10.5)).text_color(rgb(c)).child(label))
                    .children((m == Mode::Work && need > 0).then(|| {
                        div().absolute().top(px(6.)).right(px(8.)).min_w(px(16.)).h(px(16.)).px(px(3.)).flex().items_center().justify_center().bg(rgb(RED)).font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(11.)).text_color(rgb(0x0d0b0c)).child(need.to_string())
                    })),
            );
        }
        col
    }

    /// Sidebar order, also used by ⌘1…9 and ⌘↑↓.
    pub(crate) fn side_items(&self) -> Vec<(String, Option<SessionId>)> {
        let mut v: Vec<&TmuxSession> = self.tmux.iter().collect();
        v.sort_by_key(|t| (t.status != AgentStatus::NeedsYou, t.agent.is_none(), t.status != AgentStatus::Working, t.name.clone()));
        let mut out: Vec<(String, Option<SessionId>)> = v.iter().map(|t| (t.name.clone(), None)).collect();
        // plain PTY sessions that are not tmux attachments
        let att: Vec<SessionId> = self.tmux_att.values().copied().collect();
        for s in self.sessions.iter().filter(|s| s.alive && !att.contains(&s.id) && !s.name.starts_with("tmux:")) {
            out.push((String::new(), Some(s.id)));
        }
        out
    }

    pub(crate) fn open_tmux(&mut self, name: &str) {
        if let Some(id) = self.tmux_att.get(name).copied() {
            if self.sessions.iter().any(|s| s.id == id && s.alive) {
                self.go(View::Term(id));
                return;
            }
        }
        self.attach_q.push_back(name.to_string());
        self.send(ClientMsg::AttachTmux { name: name.to_string() });
        self.say(false, format!("attaching {name}..."));
    }

    /// + shell / + claude / + agy: a persistent tmux session in the chosen project.
    pub(crate) fn new_session(&mut self, kind: Option<AgentKind>) {
        self.set_mode(crate::sys::Mode::Work);
        let repo = self.repos.get(self.repo_pick);
        let cwd = repo.map(|r| r.path.clone()).unwrap_or_else(|| "~".into());
        let base = repo.map(|r| r.name.clone()).unwrap_or_else(|| "home".into());
        let (suffix, cmd) = match kind {
            Some(AgentKind::Claude) => ("claude", vec!["claude".to_string()]),
            Some(AgentKind::Agy) => ("agy", vec!["agy".to_string()]),
            None => ("sh", vec![]),
        };
        let name = format!("{base}-{suffix}");
        self.attach_q.push_back(name.clone());
        self.send(ClientMsg::NewTmux { name: name.clone(), cwd, cmd });
        self.say(false, format!("starting {name}..."));
    }

    /// + team: a lead Claude, a worker Claude and a shell in the chosen project, tiled live.
    pub(crate) fn new_team(&mut self) {
        self.set_mode(crate::sys::Mode::Work);
        let repo = self.repos.get(self.repo_pick);
        let cwd = repo.map(|r| r.path.clone()).unwrap_or_else(|| "~".into());
        let name = repo.map(|r| r.name.clone()).unwrap_or_else(|| "home".into());
        self.send(ClientMsg::NewTeam { name: name.clone(), cwd, lead: Some(AgentKind::Claude), workers: vec![Some(AgentKind::Claude), None] });
        self.say(false, format!("starting team {name}..."));
    }

    #[allow(clippy::too_many_arguments)]
    fn side_row(&self, key: usize, name: String, sub: String, color: u32, sel: bool, live: bool, _glyph: &'static str, on_click: impl Fn(&mut Self, &mut Context<Self>) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(ElementId::Name(format!("side{key}").into()))
            .relative()
            .px(px(14.))
            .py(px(8.))
            .flex()
            .items_center()
            .gap(px(10.))
            .cursor_pointer()
            .bg(if sel { alpha(ACCENT, 0.09) } else { alpha(BG, 0.0) })
            .children(sel.then(|| div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(rgb(ACCENT))))
            .hover(|d| d.bg(rgb(PANEL)))
            .on_click(cx.listener(move |this, _, _, cx| {
                on_click(this, cx);
                cx.notify();
            }))
            .child(div().w(px(8.)).h(px(8.)).flex_none().bg(rgb(color)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(if sel { 0xffffff } else { FG })).child(name))
                    .child(div().truncate().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).child(sub)),
            )
            .children(live.then(|| div().flex_none().px(px(4.)).border_1().border_color(rgb(GREEN)).font_family(DISPLAY).text_size(px(11.)).text_color(rgb(GREEN)).child("LIVE")))
    }

    pub(crate) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let mut list = div().flex().flex_col().gap(px(2.));
        let cur = match self.view {
            View::Term(id) => Some(id),
            _ => None,
        };
        let items = self.side_items();
        for (i, (name, pty)) in items.iter().enumerate() {
            if let Some(id) = pty {
                let Some(s) = self.sessions.iter().find(|s| s.id == *id) else { continue };
                let id = *id;
                let title = self.screens.get(&id).map(|sc| sc.title.clone()).filter(|t| !t.is_empty()).unwrap_or_else(|| s.cwd.replace("/home/herd", "~"));
                list = list.child(self.side_row(i, s.name.clone(), format!("terminal · {title}"), 0x806d72, cur == Some(id), self.panes.contains(&id), "▪", move |this, _| this.go(View::Term(id)), cx));
                continue;
            }
            let Some(t) = self.tmux.iter().find(|t| &t.name == name) else { continue };
            let (c, st) = status_of(t.status, t.agent.is_some());
            let kind = match t.agent {
                Some(AgentKind::Claude) => "claude",
                Some(AgentKind::Agy) => "agy",
                None => "",
            };
            let label = if kind.is_empty() { pretty(t) } else { format!("{} · {kind}", pretty(t)) };
            let att = self.tmux_att.get(&t.name).copied();
            let sel = cur.is_some() && att == cur;
            let live = att.map_or(false, |a| self.panes.contains(&a));
            let n = t.name.clone();
            let glyph = "";
            list = list.child(self.side_row(i, label, format!("{st} · {}", t.cwd.replace("/home/herd", "~")), c, sel, live, glyph, move |this, _| this.open_tmux(&n), cx));
        }
        if items.is_empty() {
            list = list.child(div().px(px(18.)).py(px(6.)).text_size(px(12.5)).text_color(rgb(FAINT)).child("Nothing running yet. Start a shell or an agent below."));
        }

        // structured agent runs (tasks), if any
        let mut runs = div().flex().flex_col().gap(px(2.));
        let has_runs = !self.runs.is_empty();
        for (j, r) in self.runs.iter().enumerate() {
            let id = r.id;
            let (c, st) = status_of(r.status, true);
            let sel = self.view == View::Run(id);
            let sub = if r.activity.is_empty() { format!("{st} · ${:.2}", r.cost_usd) } else { r.activity.clone() };
            runs = runs.child(self.side_row(100 + j, r.title.clone(), sub, c, sel, false, "", move |this, _| this.go(View::Run(id)), cx));
        }

        // needs-you banner
        let mut need: Vec<(String, Option<String>, Option<u32>)> = self.tmux.iter().filter(|t| t.status == AgentStatus::NeedsYou).map(|t| (pretty(t), Some(t.name.clone()), None)).collect();
        need.extend(self.runs.iter().filter(|r| r.status == AgentStatus::NeedsYou).map(|r| (r.title.clone(), None, Some(r.id))));
        let mut banner = div().flex().flex_col();
        for (k, (label, tm, run)) in need.into_iter().enumerate() {
            banner = banner.child(
                div()
                    .id(ElementId::Name(format!("need{k}").into()))
                    .mx(px(10.))
                    .mb(px(8.))
                    .px(px(10.))
                    .py(px(8.))
                    .bg(alpha(RED, 0.12))
                    .border_1()
                    .border_color(alpha(RED, 0.45))
                    .cursor_pointer()
                    .hover(|d| d.bg(alpha(RED, 0.2)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match (&tm, run) {
                            (Some(n), _) => this.open_tmux(&n.clone()),
                            (_, Some(r)) => this.go(View::Run(r)),
                            _ => {}
                        }
                        cx.notify();
                    }))
                    .flex()
                    .flex_col()
                    .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(13.)).text_color(rgb(RED)).child("NEEDS YOU"))
                    .child(div().truncate().text_size(px(13.)).text_color(rgb(FG)).child(label)),
            );
        }

        // bottom: where, and what to start
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let btn = |id: &'static str, label: &'static str, kind: Option<AgentKind>, cx: &mut Context<Self>| {
            div()
                .id(id)
                .flex_1()
                .py(px(8.))
                .flex()
                .justify_center()
                .border_1()
                .border_color(rgb(LINE))
                .font_family(DISPLAY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(14.))
                .text_color(rgb(FG))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(PANEL_HI)).border_color(rgb(ACCENT)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.new_session(kind);
                    cx.notify();
                }))
                .child(label)
        };
        let mut picker = div().flex().flex_col();
        if self.repo_open {
            let mut l = div().id("repo-list").max_h(px(260.)).overflow_y_scroll().flex().flex_col().py(px(4.)).border_t_1().border_color(rgb(LINE));
            for (i, r) in self.repos.iter().enumerate() {
                let on = i == self.repo_pick;
                l = l.child(
                    div()
                        .id(ElementId::Name(format!("rp{i}").into()))
                        .px(px(18.))
                        .py(px(4.))
                        .flex()
                        .justify_between()
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(PANEL)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.repo_pick = i;
                            this.repo_open = false;
                            cx.notify();
                        }))
                        .child(div().text_size(px(12.5)).text_color(rgb(if on { ACCENT } else { FG })).child(r.name.clone()))
                        .child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(if r.dirty > 0 { AMBER } else { FAINT })).child(if r.dirty > 0 { format!("{} ±{}", r.branch, r.dirty) } else { r.branch.clone() })),
                );
            }
            picker = picker.child(l);
        }
        picker = picker.child(
            div()
                .id("repo-pick")
                .px(px(18.))
                .py(px(8.))
                .flex()
                .items_center()
                .justify_between()
                .cursor_pointer()
                .hover(|d| d.bg(rgb(PANEL)))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.repo_open = !this.repo_open;
                    cx.notify();
                }))
                .child(div().flex().gap(px(8.)).items_baseline().child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("in")).child(div().text_size(px(13.)).text_color(rgb(FG)).child(repo)))
                .child(crate::view::icon(if self.repo_open { "chevron-down" } else { "chevron-right" }, 13., MUTED)),
        );

        div()
            .w(px(SIDE))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(rgb(0x0f0c0d))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(div().pt(px(12.)).child(banner))
            .child(div().px(px(18.)).pt(px(6.)).pb(px(6.)).child(small_caps("Sessions", FAINT)))
            .child(
                div()
                    .id("side-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(list)
                    .children(has_runs.then(|| div().px(px(18.)).pt(px(14.)).pb(px(6.)).child(small_caps("Agent runs", FAINT))))
                    .child(runs),
            )
            .child(
                div()
                    .flex_none()
                    .border_t_1()
                    .border_color(rgb(LINE))
                    .child(picker)
                    .child(div().px(px(12.)).pb(px(12.)).flex().gap(px(6.)).child(btn("b-shell", "+ SHELL", None, cx)).child(btn("b-claude", "+ CLAUDE", Some(AgentKind::Claude), cx)).child(btn("b-agy", "+ AGY", Some(AgentKind::Agy), cx)))
                    .child(
                        div().px(px(12.)).pb(px(12.)).child(
                            div()
                                .id("b-team")
                                .py(px(9.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .gap(px(10.))
                                .bg(rgb(ACCENT))
                                .font_family(DISPLAY)
                                .font_weight(FontWeight::BOLD)
                                .text_size(px(16.))
                                .text_color(rgb(0x1a0610))
                                .cursor_pointer()
                                .hover(|d| d.bg(rgb(0xff7aa8)))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.new_team();
                                    cx.notify();
                                }))
                                .child("+ TEAM")
                                .child(div().text_size(px(12.)).text_color(rgb(0x5c0f2e)).child("LEAD · WORKER · SHELL")),
                        ),
                    ),
            )
    }
}
