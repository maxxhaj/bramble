//! Home: our own screen, terminal-styled but fully native — HUD panels for
//! what's running, one-press launchers, projects, the machine, and a task box.
//! No terminal cells here; those are only for Claude Code, agy and shells.

use bramble_proto::{AgentKind, AgentStatus};
use gpui_kit::*;

use crate::view::{alpha, human_bytes, icon, pip, uptime, ACCENT, AMBER, BG, DISPLAY, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, RED};
use crate::{sys::Mode, Brambler};

/// A HUD panel: numbered title strip, neon corner, hard edges.
fn panel(n: &str, title: &str, note: String, body: impl IntoElement) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .bg(rgb(0x120f10))
        .border_1()
        .border_color(rgb(LINE))
        .child(div().absolute().top(px(-1.)).left(px(-1.)).w(px(18.)).h(px(2.)).bg(rgb(ACCENT)))
        .child(div().absolute().top(px(-1.)).left(px(-1.)).w(px(2.)).h(px(18.)).bg(rgb(ACCENT)))
        .child(
            div()
                .flex_none()
                .h(px(32.))
                .px(px(14.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(rgb(LINE))
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.))
                        .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(ACCENT)).child(n.to_string()))
                        .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(17.)).text_color(rgb(FG)).child(title.to_uppercase())),
                )
                .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(note)),
        )
        .child(div().flex_1().min_h_0().child(body))
}

impl Brambler {
    fn launch_tile(&self, id: &'static str, ic: &'static str, title: &'static str, sub: &'static str, key: &'static str, hot: bool, run: impl Fn(&mut Self) + 'static, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id(id)
            .relative()
            .flex_1()
            .min_w(px(150.))
            .h(px(92.))
            .p(px(12.))
            .flex()
            .flex_col()
            .justify_between()
            .cursor_pointer()
            .bg(if hot { alpha(ACCENT, 0.10) } else { hs_panel() })
            .border_1()
            .border_color(if hot { alpha(ACCENT, 0.7) } else { rgb(LINE).into() })
            .hover(|d| d.bg(alpha(ACCENT, 0.16)).border_color(rgb(ACCENT)))
            .on_click(cx.listener(move |this, _, _, cx| {
                run(this);
                cx.notify();
            }))
            .child(div().flex().justify_between().child(icon(ic, 22., if hot { ACCENT } else { FG })).child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(FAINT)).child(key)))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(19.)).text_color(rgb(if hot { ACCENT } else { FG })).child(title))
                    .child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(MUTED)).child(sub)),
            )
    }

    pub(crate) fn home(&self, cx: &mut Context<Self>) -> Div {
        // ── 01 agents
        let mut agents = div().flex().flex_col().py(px(6.));
        let mut list: Vec<_> = self.tmux.iter().filter(|t| t.agent.is_some()).collect();
        list.sort_by_key(|t| (t.status != AgentStatus::NeedsYou, t.status != AgentStatus::Working, t.name.clone()));
        for (i, t) in list.iter().enumerate() {
            let (c, st) = match t.status {
                AgentStatus::NeedsYou => (RED, "NEEDS YOU"),
                AgentStatus::Working => (AMBER, "WORKING"),
                AgentStatus::Idle => (GREEN, "IDLE"),
                AgentStatus::Unknown => (FAINT, "READY"),
            };
            let kind = if t.agent == Some(AgentKind::Agy) { "agy" } else { "claude" };
            let name = t.name.clone();
            agents = agents.child(
                div()
                    .id(ElementId::Name(format!("ha{i}").into()))
                    .px(px(14.))
                    .py(px(7.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(pip(8., c))
                    .child(div().w(px(84.)).flex_none().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(14.)).text_color(rgb(c)).child(st))
                    .child(div().flex_1().min_w_0().truncate().font_family(MONO).text_size(px(12.5)).text_color(rgb(FG)).child(format!("{} / {kind}", crate::side::pretty(t))))
                    .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).truncate().child(t.cwd.replace("/home/herd", "~"))),
            );
        }
        if list.is_empty() {
            agents = agents.child(div().px(px(14.)).py(px(10.)).font_family(MONO).text_size(px(12.)).text_color(rgb(FAINT)).child("$ no agents running. launch one ->"));
        }
        let need = list.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();

        // ── 02 launch
        let launch = div()
            .p(px(12.))
            .flex()
            .flex_wrap()
            .gap(px(10.))
            .child(self.launch_tile("hl-claude", "bot", "NEW CLAUDE", "claude code, live", "cmd+T", true, |t| t.new_session(Some(AgentKind::Claude)), cx))
            .child(self.launch_tile("hl-agy", "sparkles", "NEW AGY", "antigravity, live", "", false, |t| t.new_session(Some(AgentKind::Agy)), cx))
            .child(self.launch_tile("hl-team", "users", "NEW TEAM", "lead + worker + shell", "", false, |t| t.new_team(), cx))
            .child(self.launch_tile("hl-shell", "square-terminal", "NEW SHELL", "bash in the project", "", false, |t| t.new_session(None), cx));

        // ── 03 projects
        let mut projects = div().id("hp").flex().flex_col().py(px(6.)).max_h(px(300.)).overflow_y_scroll();
        for (i, r) in self.repos.iter().enumerate() {
            let on = i == self.repo_pick;
            let live = self.tmux.iter().filter(|t| t.cwd.starts_with(&r.path)).count();
            projects = projects.child(
                div()
                    .id(ElementId::Name(format!("hr{i}").into()))
                    .relative()
                    .px(px(14.))
                    .py(px(5.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.08) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo_pick = i;
                        cx.notify();
                    }))
                    .children(on.then(|| div().absolute().left_0().top_0().bottom_0().w(px(3.)).bg(rgb(ACCENT))))
                    .child(icon("git-branch", 13., if on { ACCENT } else { FAINT }))
                    .child(div().w(px(150.)).flex_none().truncate().font_family(MONO).text_size(px(12.5)).text_color(rgb(if on { 0xffffff } else { FG })).child(r.name.clone()))
                    .child(div().w(px(90.)).flex_none().truncate().font_family(MONO).text_size(px(11.)).text_color(rgb(MUTED)).child(r.branch.clone()))
                    .child(div().w(px(40.)).flex_none().font_family(MONO).text_size(px(11.)).text_color(rgb(if r.dirty > 0 { AMBER } else { FAINT })).child(if r.dirty > 0 { format!("±{}", r.dirty) } else { "clean".into() }))
                    .children((live > 0).then(|| div().px(px(4.)).border_1().border_color(rgb(GREEN)).font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(11.)).text_color(rgb(GREEN)).child(format!("{live} LIVE"))))
                    .child(div().flex_1().min_w_0().truncate().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(r.last_commit.clone())),
            );
        }

        // ── 04 system
        let stat = |label: &str, big: String, sub: String, frac: f32| -> Div {
            let f = frac.clamp(0.0, 1.0);
            let c = if f > 0.9 { RED } else if f > 0.75 { AMBER } else { ACCENT };
            div()
                .flex_1()
                .p(px(12.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(13.)).text_color(rgb(FAINT)).child(label.to_string()))
                .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(34.)).text_color(rgb(c)).child(big))
                .child(div().h(px(4.)).bg(rgb(LINE)).child(div().h_full().w(relative(f)).bg(rgb(c))))
                .child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(MUTED)).child(sub))
        };
        let system = match &self.machine {
            Some(m) => {
                let mem = m.mem_used as f32 / m.mem_total.max(1) as f32;
                let dsk = m.disk_used as f32 / m.disk_total.max(1) as f32;
                div()
                    .id("hs")
                    .flex()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.set_mode(Mode::Procs);
                        cx.notify();
                    }))
                    .child(stat("CPU", format!("{:.0}%", m.cpu * 100.0), format!("{} cores · load {:.2}", m.cores, m.load1), m.cpu))
                    .child(stat("RAM", format!("{:.0}%", mem * 100.0), format!("{} / {}", human_bytes(m.mem_used), human_bytes(m.mem_total)), mem))
                    .child(stat("DISK", format!("{:.0}%", dsk * 100.0), format!("{} / {}", human_bytes(m.disk_used), human_bytes(m.disk_total)), dsk))
                    .child(stat("UPTIME", uptime(m.uptime_s).to_uppercase(), format!("{} ports listening", self.ports.len()), 0.0))
            }
            None => div().id("hs").p(px(14.)).font_family(MONO).text_size(px(12.)).text_color(rgb(FAINT)).child("$ waiting for vitals..."),
        };

        // ── 05 task
        let kind = self.new_kind;
        let chip = |id: &'static str, label: &'static str, k: AgentKind, cx: &mut Context<Self>| {
            let on = kind == k;
            div()
                .id(id)
                .px(px(8.))
                .py(px(2.))
                .cursor_pointer()
                .border_1()
                .border_color(if on { rgb(ACCENT) } else { rgb(LINE) })
                .bg(if on { alpha(ACCENT, 0.12) } else { alpha(BG, 0.0) })
                .font_family(DISPLAY)
                .font_weight(FontWeight::BOLD)
                .text_size(px(13.))
                .text_color(rgb(if on { ACCENT } else { MUTED }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.new_kind = k;
                    this.want_focus = Some(true);
                    cx.notify();
                }))
                .child(label)
        };
        let repo = self.repos.get(self.repo_pick).map(|r| r.name.clone()).unwrap_or_else(|| "~".into());
        let task = div()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().flex().items_center().gap(px(8.)).child(chip("hk-c", "CLAUDE", AgentKind::Claude, cx)).child(chip("hk-a", "AGY", AgentKind::Agy, cx)).child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(format!("in {repo} · own worktree · enter to start"))))
            .child(self.composer("", "", false));

        let host = if self.server.is_empty() { self.host.clone() } else { self.server.clone() };
        div().size_full().child(div()
            .id("home")
            .size_full()
            .overflow_y_scroll()
            .bg(rgb(BG))
            .p(px(22.))
            .flex()
            .flex_col()
            .gap(px(16.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().font_family(MONO).text_size(px(12.)).text_color(rgb(FAINT)).child(format!("herd@{host}:~$ bramble --home")))
                            .child(div().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(44.)).text_color(rgb(FG)).child(format!("{} // CONTROL", host.to_uppercase()))),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .children((need > 0).then(|| div().px(px(10.)).py(px(4.)).bg(rgb(RED)).font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(16.)).text_color(rgb(0x0d0b0c)).child(format!("{need} NEED YOU"))))
                            .child(div().px(px(10.)).py(px(4.)).border_1().border_color(rgb(ACCENT)).font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(16.)).text_color(rgb(ACCENT)).child(format!("{} AGENTS · {} SESSIONS", list.len(), self.tmux.len()))),
                    ),
            )
            .child(div().flex().gap(px(16.)).child(panel("01", "Agents", format!("{} live", list.len()), agents).flex_1()).child(panel("02", "Launch", "in ".to_string() + &repo, launch).flex_1()))
            .child(panel("03", "System", "click for processes".into(), system))
            .child(div().flex().gap(px(16.)).child(panel("04", "Projects", format!("{} repos", self.repos.len()), projects).flex_1()).child(panel("05", "New task", "structured run".into(), task).flex_1())))
    }
}

fn hs_panel() -> Hsla {
    rgb(PANEL).into()
}
