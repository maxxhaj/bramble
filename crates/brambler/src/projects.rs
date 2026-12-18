//! Home: your projects, plainly. Every project is a row with its buttons always showing (Claude, Shell,
//! Worktree, Files); its worktrees and sessions sit under it. New project is one name and enter.
//! Nothing here hides behind a hover.

use std::collections::HashSet;

use bramble_proto::{AgentKind, AgentStatus, ClientMsg, TmuxSession};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;

use crate::launch::valid_name;
use crate::sys::Mode;
use crate::termview::Ask;
use crate::view::{ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, RED};
use crate::Brambler;

const OK: &str = "@@ok@@";
/// Inactive projects shown before "show all".
const SHOWN: usize = 10;

pub struct Pj {
    pub new: Entity<InputState>,
    pub adding: bool,
    pub wt: Entity<InputState>,
    /// The project whose worktree name is being typed.
    pub wt_for: Option<String>,
    /// A worktree being made; its session starts when the server says it is there.
    pub wt_wait: Option<Option<AgentKind>>,
    pub all: bool,
    pub more: bool,
    pub rail_hidden: bool,
    /// The launchd tunnel for :8421 is on (More → Tunnel).
    pub tunnel: bool,
    armed: Option<String>,
}

impl Pj {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            new: cx.new(|cx| InputState::new(window, cx).placeholder("project name, then enter")),
            adding: false,
            wt: cx.new(|cx| InputState::new(window, cx).placeholder("worktree name, then enter")),
            wt_for: None,
            wt_wait: None,
            all: false,
            more: false,
            rail_hidden: false,
            tunnel: crate::tunnel::enabled(),
            armed: None,
        }
    }
}

pub(crate) fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn ago(ts: i64, now: i64) -> String {
    let d = (now - ts).max(0);
    match d {
        0..=89 => "just now".into(),
        90..=5399 => format!("{}m ago", d / 60),
        5400..=129_599 => format!("{}h ago", d / 3600),
        _ => format!("{}d ago", d / 86400),
    }
}

/// A shell with nothing running in it.
fn idle_shell(t: &TmuxSession) -> bool {
    t.agent.is_none() && t.attached == 0 && matches!(t.command.trim_start_matches('-'), "bash" | "zsh" | "sh" | "fish")
}

impl Brambler {
    /// Start a session in `cwd`: Claude, agy or a shell, named after the folder.
    pub(crate) fn quick_start(&mut self, kind: Option<AgentKind>, cwd: String, base: String) {
        self.set_mode(Mode::Work);
        let (suffix, cmd) = match kind {
            Some(AgentKind::Claude) => ("claude", vec!["claude".to_string()]),
            Some(AgentKind::Agy) => ("agy", vec!["agy".to_string()]),
            None => ("sh", vec![]),
        };
        let name = self.free(format!("{}-{suffix}", crate::launch::slug(&base)));
        self.attach_q.push_back(name.clone());
        self.say(false, format!("starting {name}..."));
        self.send(ClientMsg::NewTmux { name, cwd, cmd });
    }

    /// New project: a folder under ~/work with git and a first commit (worktrees need one), then a Claude session in it.
    pub(crate) fn create_project(&mut self, name: &str) {
        let name = name.trim();
        if !valid_name(name) {
            self.say(true, "a project name uses letters, digits, . _ - only".into());
            return;
        }
        if let Some(r) = self.repos.iter().find(|r| r.name == name) {
            let p = r.path.clone();
            self.pj.adding = false;
            self.quick_start(Some(AgentKind::Claude), p, name.to_string());
            return;
        }
        self.pj.adding = false;
        if self.server_ver >= 37 {
            self.send(ClientMsg::ProjectNew { name: name.to_string(), git: true });
            self.say(false, format!("making {name}..."));
            return;
        }
        let d = format!("\"$HOME\"/work/{}", quote(name));
        let cmd = format!("d={d}; if [ -e \"$d\" ]; then echo exists; else mkdir -p \"$d\" && git -C \"$d\" init -q && git -C \"$d\" -c user.name=bramble -c user.email=bramble@localhost commit -q --allow-empty -m start && echo {OK}\"$d\"; fi");
        self.pj.adding = false;
        self.next_exec += 1;
        let id = self.next_exec;
        self.execs.insert(id, (Ask::NewProject(name.to_string()), Vec::new()));
        self.send(ClientMsg::Exec { id, cwd: "~".into(), cmd, timeout_s: 30 });
        self.say(false, format!("making {name}..."));
    }

    /// The server made the project (v37); work starts in it at once.
    pub(crate) fn on_project_done(&mut self, path: String) {
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or("work").to_string();
        self.scan_spaces();
        self.quick_start(Some(AgentKind::Claude), path, name);
    }

    pub(crate) fn on_project_made(&mut self, name: String, out: &str) {
        match out.rsplit_once(OK) {
            Some((_, cwd)) if !cwd.trim().is_empty() => {
                self.scan_spaces();
                self.quick_start(Some(AgentKind::Claude), cwd.trim().to_string(), name);
            }
            _ if out.contains("exists") => self.say(true, format!("~/work/{name} already exists")),
            _ => self.say(true, format!("could not make {name}: {}", out.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no output"))),
        }
    }

    /// A worktree of `repo`, then a session in it.
    pub(crate) fn create_worktree(&mut self, repo: String, name: &str) {
        let name = name.trim();
        if !valid_name(name) {
            self.say(true, "a worktree name uses letters, digits, . _ - only".into());
            return;
        }
        self.pj.wt_for = None;
        self.pj.wt_wait = Some(Some(AgentKind::Claude));
        self.say(false, format!("making worktree {name}..."));
        self.send(ClientMsg::WorktreeAdd { repo, name: name.to_string(), base: String::new() });
    }

    fn armed(&mut self, what: &str) -> bool {
        if self.pj.armed.as_deref() == Some(what) {
            self.pj.armed = None;
            true
        } else {
            self.pj.armed = Some(what.to_string());
            false
        }
    }

    pub(crate) fn projects_view(&self, cx: &mut Context<Self>) -> Div {
        let now = crate::activity::now_s();
        let filter = self.spaces.filter.read(cx).value().trim().to_lowercase();
        let armed = self.pj.armed.clone();
        // one small text button, used everywhere on Home
        let tiny = |id: String, label: String, danger: bool| {
            div()
                .id(ElementId::Name(id.into()))
                .h(px(22.))
                .px(px(8.))
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if danger { RED } else { LINE }))
                .text_size(px(11.))
                .text_color(rgb(if danger { RED } else { MUTED }))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                .child(label)
        };
        let sess_row = |t: &TmuxSession, cx: &mut Context<Self>| -> Stateful<Div> {
            let (c, st) = match t.status {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "working"),
                _ if t.agent.is_some() => (GREEN, "idle"),
                _ => (FAINT, "shell"),
            };
            let (open, kill) = (t.name.clone(), t.name.clone());
            let key = format!("kill:{}", t.name);
            let hot = armed.as_deref() == Some(key.as_str());
            let busy = t.agent.is_some() && matches!(t.status, AgentStatus::Working | AgentStatus::NeedsYou);
            div()
                .id(ElementId::Name(format!("pj-s-{}", t.name).into()))
                .h(px(28.))
                .pl(px(22.))
                .pr(px(4.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(4.))
                .cursor_pointer()
                .hover(|d| d.bg(rgb(PANEL)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.open_tmux(&open);
                    cx.notify();
                }))
                .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(c)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(FG)).child(crate::side::pretty(t)))
                .child(div().flex_none().text_size(px(11.)).text_color(rgb(c)).child(st))
                .child(tiny(format!("pj-k-{}", t.name), if hot { "close?".into() } else { "close".into() }, hot).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if !busy || this.armed(&format!("kill:{kill}")) {
                        this.pj.armed = None;
                        this.kill_session(&kill);
                    }
                    cx.notify();
                })))
        };
        let start = |id: String, kind: Option<AgentKind>, cwd: String, base: String, cx: &mut Context<Self>| {
            let label = match kind {
                Some(AgentKind::Claude) => "claude",
                Some(AgentKind::Agy) => "agy",
                None => "shell",
            };
            tiny(id, label.into(), false).on_click(cx.listener(move |this, _, _, cx| {
                this.quick_start(kind, cwd.clone(), base.clone());
                cx.notify();
            }))
        };

        // running first, then newest commit
        let mut order: Vec<usize> = (0..self.repos.len()).filter(|&i| filter.is_empty() || self.repos[i].name.to_lowercase().contains(&filter)).collect();
        let running = |this: &Self, i: usize| -> usize {
            let r = &this.repos[i];
            this.sessions_in(&r.path).len() + this.spaces.trees.get(&r.path).map_or(0, |w| w.iter().map(|x| this.sessions_in(&x.0).len()).sum())
        };
        order.sort_by_key(|&i| (running(self, i) == 0, std::cmp::Reverse(self.repos[i].last_commit_at)));
        let live = order.iter().filter(|&&i| running(self, i) > 0).count();
        let cap = if self.pj.all || !filter.is_empty() { usize::MAX } else { live.max(SHOWN) };
        let hidden = order.len().saturating_sub(cap);

        let mut list = div().flex().flex_col();
        let mut placed: HashSet<String> = HashSet::new();
        for (n, &i) in order.iter().take(cap).enumerate() {
            let r = &self.repos[i];
            let trees = self.spaces.trees.get(&r.path).cloned().unwrap_or_default();
            let main_ss = self.sessions_in(&r.path);
            let meta = {
                let mut m = vec![r.branch.clone()];
                if r.dirty > 0 {
                    m.push(format!("{} change{}", r.dirty, if r.dirty == 1 { "" } else { "s" }));
                }
                if r.last_commit_at > 0 {
                    m.push(ago(r.last_commit_at, now));
                }
                m.join("  ·  ")
            };
            let (path, name) = (r.path.clone(), r.name.clone());
            let (p_files, p_wt, p_trash, n_trash) = (path.clone(), path.clone(), path.clone(), name.clone());
            let trash_key = format!("trash:{path}");
            let hot = armed.as_deref() == Some(trash_key.as_str());
            let idle = running(self, i) == 0;
            let mut block = div().flex().flex_col().py(px(8.)).border_b_1().border_color(rgb(PANEL)).child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex().items_baseline().gap(px(12.)).flex_1().min_w(px(240.)).child(div().flex_none().text_size(px(13.)).text_color(rgb(FG)).child(name.clone())).child(div().min_w_0().truncate().text_size(px(11.)).text_color(rgb(FAINT)).child(meta)))
                    .child(start(format!("pj-c{n}"), Some(AgentKind::Claude), path.clone(), name.clone(), cx))
                    .child(start(format!("pj-h{n}"), None, path.clone(), name.clone(), cx))
                    .child(tiny(format!("pj-w{n}"), "worktree".into(), false).on_click(cx.listener(move |this, _, window, cx| {
                        this.pj.wt_for = Some(p_wt.clone());
                        this.pj.wt.update(cx, |s, cx| {
                            s.set_value("", window, cx);
                            s.focus(window, cx);
                        });
                        cx.notify();
                    })))
                    .child(tiny(format!("pj-f{n}"), "files".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                        this.open_workspace(p_files.clone(), true);
                        cx.notify();
                    })))
                    .children(idle.then(|| {
                        tiny(format!("pj-t{n}"), if hot { "trash it?".into() } else { "remove".into() }, hot).on_click(cx.listener(move |this, _, _, cx| {
                            if !this.spaces.trees.get(&p_trash).map_or(true, |w| w.is_empty()) {
                                this.say(true, format!("{n_trash}: remove its worktrees first"));
                            } else if this.armed(&format!("trash:{p_trash}")) {
                                this.pj.armed = None;
                                this.trash_project(p_trash.clone(), n_trash.clone());
                            }
                            cx.notify();
                        }))
                    })),
            );
            if self.pj.wt_for.as_deref() == Some(path.as_str()) {
                let p = path.clone();
                block = block.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .py(px(6.))
                        .pl(px(22.))
                        .child(div().flex_1().h(px(28.)).px(px(10.)).flex().items_center().rounded(px(4.)).bg(rgb(BG)).border_1().border_color(rgb(ACCENT)).text_size(px(12.)).child(Input::new(&self.pj.wt).appearance(false)))
                        .child(tiny("pj-wt-go".into(), "create".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                            let v = this.pj.wt.read(cx).value().to_string();
                            this.create_worktree(p.clone(), &v);
                            cx.notify();
                        })))
                        .child(tiny("pj-wt-x".into(), "cancel".into(), false).on_click(cx.listener(|this, _, _, cx| {
                            this.pj.wt_for = None;
                            cx.notify();
                        }))),
                );
            }
            for t in &main_ss {
                placed.insert(t.name.clone());
                block = block.child(sess_row(t, cx));
            }
            for (j, (wt, branch)) in trees.iter().enumerate() {
                let label = wt.rsplit('/').next().unwrap_or(wt).to_string();
                let ss = self.sessions_in(wt);
                let (rp, w1, w2, w3) = (path.clone(), wt.clone(), wt.clone(), wt.clone());
                let hot = armed.as_deref() == Some(format!("rmwt:{wt}").as_str());
                block = block.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .h(px(28.))
                        .pl(px(22.))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(MUTED)).child(format!("worktree {label}  ·  {branch}")))
                        .child(start(format!("pj-wc{n}-{j}"), Some(AgentKind::Claude), w1, label.clone(), cx))
                        .child(start(format!("pj-wh{n}-{j}"), None, w2, label.clone(), cx))
                        .child(tiny(format!("pj-wr{n}-{j}"), if hot { "remove it?".into() } else { "remove".into() }, hot).on_click(cx.listener(move |this, _, _, cx| {
                            if this.armed(&format!("rmwt:{w3}")) {
                                this.pj.armed = None;
                                this.remove_worktree(rp.clone(), w3.clone());
                            }
                            cx.notify();
                        }))),
                );
                for t in ss {
                    placed.insert(t.name.clone());
                    block = block.child(sess_row(t, cx));
                }
            }
            list = list.child(block);
        }
        if hidden > 0 || self.pj.all {
            list = list.child(div().id("pj-all").py(px(10.)).text_size(px(11.)).text_color(rgb(MUTED)).cursor_pointer().hover(|d| d.text_color(rgb(FG))).child(if self.pj.all { "show fewer".to_string() } else { format!("show all {} projects", order.len()) }).on_click(cx.listener(|this, _, _, cx| {
                this.pj.all = !this.pj.all;
                cx.notify();
            })));
        }
        let loose: Vec<&TmuxSession> = self.tmux.iter().filter(|t| !placed.contains(&t.name) && (filter.is_empty() || t.name.to_lowercase().contains(&filter))).collect();
        if !loose.is_empty() {
            let mut block = div().flex().flex_col().py(px(8.)).child(div().text_size(px(12.)).text_color(rgb(FAINT)).pb(px(4.)).child("other sessions"));
            for t in loose {
                block = block.child(sess_row(t, cx));
            }
            list = list.child(block);
        }
        if self.repos.is_empty() && self.tmux.is_empty() {
            list = list.child(div().py(px(30.)).text_size(px(12.5)).text_color(rgb(MUTED)).child("No projects yet. Press new project and type a name."));
        }
        list
    }

    /// The header: one line. Title and counts, then filter, clean up, new project.
    pub(crate) fn projects_head(&self, cx: &mut Context<Self>) -> Div {
        let need = self.tmux.iter().filter(|t| t.status == AgentStatus::NeedsYou).count();
        let busy = self.tmux.iter().filter(|t| t.agent.is_some() && t.status == AgentStatus::Working).count();
        let sub = match (need, busy) {
            (n, _) if n > 0 => (format!("{n} waiting for you"), RED),
            (_, b) if b > 0 => (format!("{b} working"), AMBER),
            _ => (format!("{} session{}", self.tmux.len(), if self.tmux.len() == 1 { "" } else { "s" }), FAINT),
        };
        let idle: Vec<String> = self.tmux.iter().filter(|t| idle_shell(t) && !self.tmux_att.get(&t.name).map_or(false, |id| self.panes.contains(id))).map(|t| t.name.clone()).collect();
        let n_idle = idle.len();
        let small = |id: &'static str, label: String, primary: bool, danger: bool| {
            div()
                .id(id)
                .h(px(26.))
                .px(px(10.))
                .flex()
                .flex_none()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if danger { RED } else if primary { ACCENT } else { LINE }))
                .text_size(px(11.))
                .text_color(rgb(if danger { RED } else if primary { ACCENT } else { MUTED }))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                .child(label)
        };
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .child(div().text_size(px(15.)).text_color(rgb(FG)).mr(px(6.)).child("projects"))
            .child(div().text_size(px(11.)).text_color(rgb(sub.1)).child(sub.0))
            .child(div().flex_1().min_w(px(10.)))
            .children((self.repos.len() > 6).then(|| div().w(px(140.)).h(px(26.)).px(px(8.)).flex().items_center().rounded(px(4.)).border_1().border_color(rgb(LINE)).text_size(px(11.)).child(Input::new(&self.spaces.filter).appearance(false))));
        if n_idle > 0 {
            let hot = self.pj.armed.as_deref() == Some("cleanup");
            row = row.child(small("pj-clean", if hot { format!("close {n_idle} idle?") } else { format!("clean up {n_idle}") }, false, hot).on_click(cx.listener(move |this, _, _, cx| {
                if this.armed("cleanup") {
                    this.pj.armed = None;
                    for n in &idle {
                        this.kill_session(n);
                    }
                    this.say(false, format!("closed {} idle shells", idle.len()));
                }
                cx.notify();
            })));
        }
        row.child(small("pj-new", "new project".into(), true, false).on_click(cx.listener(|this, _, window, cx| {
            this.pj.adding = !this.pj.adding;
            if this.pj.adding {
                this.pj.new.update(cx, |s, cx| {
                    s.set_value("", window, cx);
                    s.focus(window, cx);
                });
            }
            cx.notify();
        })))
    }

    /// The name field, when new project is open.
    pub(crate) fn new_project_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.pj.adding.then(|| {
            let b = |id: &'static str, t: &'static str, primary: bool| {
                div().id(id).h(px(28.)).px(px(10.)).flex().flex_none().items_center().rounded(px(4.)).border_1().border_color(rgb(if primary { ACCENT } else { LINE })).text_size(px(11.)).text_color(rgb(if primary { ACCENT } else { MUTED })).cursor_pointer().child(t)
            };
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().h(px(30.)).px(px(10.)).flex().items_center().rounded(px(4.)).bg(rgb(PANEL)).border_1().border_color(rgb(ACCENT)).text_size(px(12.)).child(Input::new(&self.pj.new).appearance(false)))
                .child(b("pj-new-go", "create", true).on_click(cx.listener(|this, _, _, cx| {
                    let v = this.pj.new.read(cx).value().to_string();
                    this.create_project(&v);
                    cx.notify();
                })))
                .child(b("pj-new-x", "cancel", false).on_click(cx.listener(|this, _, _, cx| {
                    this.pj.adding = false;
                    cx.notify();
                })))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::ago;

    #[test]
    fn ages() {
        assert_eq!(ago(100, 100), "just now");
        assert_eq!(ago(0, 600), "10m ago");
        assert_eq!(ago(0, 7200), "2h ago");
        assert_eq!(ago(0, 3 * 86400), "3d ago");
    }
}
