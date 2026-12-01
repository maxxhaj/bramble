//! Workspaces, the way Orca models them: projects hold worktrees, worktrees
//! hold sessions, and each worktree keeps its own set of panes. Everything has
//! its create, open, rename and remove right where it is listed.
//! Removing asks for a second click; a project goes to ~/work/.trash, never rm.

use std::collections::{HashMap, HashSet};

use bramble_proto::{AgentStatus, ClientMsg, TmuxSession};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;

use crate::launch::{valid_name, Place, Who};
use crate::termview::Ask;
use crate::view::{STEEL, alpha, icon, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::{Brambler, View};

pub const SIDE: f32 = 300.0;
const OK: &str = "@@ok@@";
const REPO: &str = "@@repo@@";

pub struct Spaces {
    /// repo path -> its other worktrees (path, branch)
    pub trees: HashMap<String, Vec<(String, String)>>,
    /// Projects flipped from their default (open when something runs there).
    pub open: HashSet<String>,
    pub filter: Entity<InputState>,
    pub rename: Entity<InputState>,
    pub renaming: Option<String>,
    pub pinned: bool,
    /// The worktree whose panes are on screen, and the panes each one had.
    pub current: Option<String>,
    layouts: HashMap<String, Vec<String>>,
    /// An action clicked once; the second click runs it.
    armed: Option<String>,
    pub listed: Vec<String>,
}

impl Spaces {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            trees: HashMap::new(),
            open: HashSet::new(),
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("filter")),
            rename: cx.new(|cx| InputState::new(window, cx).placeholder("new name, enter")),
            renaming: None,
            pinned: true,
            current: None,
            layouts: HashMap::new(),
            armed: None,
            listed: Vec::new(),
        }
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// Output of the worktree scan: "@@repo@@<path>" then that repo's porcelain list.
pub fn parse_trees(text: &str) -> HashMap<String, Vec<(String, String)>> {
    let mut out = HashMap::new();
    for part in text.split(REPO).skip(1) {
        let (repo, rest) = part.split_once('\n').unwrap_or((part, ""));
        let wts = crate::launch::parse_worktrees(rest).into_iter().filter(|w| w.0 != repo).collect();
        out.insert(repo.trim().to_string(), wts);
    }
    out
}

/// The deepest of `roots` that holds `cwd`.
pub fn home_of<'a>(cwd: &str, roots: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    roots.filter(|r| cwd == *r || cwd.starts_with(&format!("{r}/"))).max_by_key(|r| r.len())
}

impl Brambler {
    /// Wide windows keep the list docked beside everything; narrow ones slide it over.
    pub(crate) fn toggle_spaces(&mut self) {
        if self.win_w > 900.0 {
            self.spaces.pinned = !self.spaces.pinned;
            self.drawer_open = false;
        } else {
            self.drawer_open = !self.drawer_open;
        }
    }

    pub(crate) fn side_w(&self) -> f32 {
        if self.spaces.pinned && self.win_w > 900.0 {
            SIDE
        } else {
            0.0
        }
    }

    fn act(&mut self, ask: Ask, cmd: String) {
        self.next_exec += 1;
        let id = self.next_exec;
        self.execs.insert(id, (ask, Vec::new()));
        self.send(ClientMsg::Exec { id, cwd: "~".into(), cmd, timeout_s: 120 });
    }

    /// Ask the VM for every project's worktrees.
    pub(crate) fn scan_spaces(&mut self) {
        let repos: Vec<String> = self.repos.iter().map(|r| r.path.clone()).collect();
        if repos.is_empty() {
            return;
        }
        self.spaces.listed = repos.clone();
        let list: Vec<String> = repos.iter().map(|r| quote(r)).collect();
        self.act(Ask::Spaces, format!("for r in {}; do printf '{REPO}%s\\n' \"$r\"; git -C \"$r\" worktree list --porcelain 2>/dev/null; done", list.join(" ")));
    }

    pub(crate) fn on_spaces(&mut self, text: &str) {
        self.spaces.trees = parse_trees(text);
    }

    /// A finished action: say how it went and look again.
    pub(crate) fn on_acted(&mut self, what: String, out: &str) {
        if out.contains(OK) {
            self.say(false, what);
        } else {
            let why: Vec<&str> = out.lines().filter(|l| !l.trim().is_empty()).collect();
            self.say(true, format!("{what} failed: {}", why.iter().rev().take(2).rev().cloned().collect::<Vec<_>>().join("  ")));
        }
        self.scan_spaces();
    }

    /// The repo and worktree a session runs in.
    fn place_of(&self, t: &TmuxSession) -> Option<(String, String)> {
        let mut roots: Vec<&str> = self.repos.iter().map(|r| r.path.as_str()).collect();
        roots.extend(self.spaces.trees.values().flatten().map(|w| w.0.as_str()));
        let wt = home_of(&t.cwd, roots.into_iter())?.to_string();
        let repo = self.repos.iter().find(|r| r.path == wt).map(|r| r.path.clone()).or_else(|| self.spaces.trees.iter().find(|(_, ws)| ws.iter().any(|w| w.0 == wt)).map(|(r, _)| r.clone()))?;
        Some((repo, wt))
    }

    fn sessions_in(&self, wt: &str) -> Vec<&TmuxSession> {
        self.tmux.iter().filter(|t| self.place_of(t).map_or(false, |(_, w)| w == wt)).collect()
    }

    /// Show a worktree: its own panes, as it left them, or all its sessions.
    pub(crate) fn switch_space(&mut self, wt: String) {
        if let Some(cur) = self.spaces.current.clone() {
            let names: Vec<String> = self.panes.iter().filter_map(|id| self.tmux_name(*id)).collect();
            self.spaces.layouts.insert(cur, names);
        }
        let mut want: Vec<String> = self.spaces.layouts.get(&wt).cloned().unwrap_or_default();
        want.retain(|n| self.tmux.iter().any(|t| &t.name == n));
        if want.is_empty() {
            want = self.sessions_in(&wt).iter().map(|t| t.name.clone()).collect();
        }
        self.spaces.current = Some(wt.clone());
        if want.is_empty() {
            let repo = self.repos.iter().position(|r| r.path == wt || self.spaces.trees.get(&r.path).map_or(false, |ws| ws.iter().any(|w| w.0 == wt)));
            if let Some(i) = repo {
                self.repo_pick = i;
            }
            self.open_launcher(Who::Solo(Some(bramble_proto::AgentKind::Claude)), None);
            self.launch_at(repo, &wt);
            return;
        }
        for id in self.panes.clone() {
            if !self.tmux_name(id).map_or(false, |n| want.contains(&n)) {
                self.close_pane(id);
            }
        }
        for n in &want {
            self.open_tmux(n);
        }
        self.drawer_open = self.spaces.pinned && self.drawer_open;
    }

    fn kill_session(&mut self, name: &str) {
        if let Some(id) = self.tmux_att.get(name).copied() {
            if self.panes.contains(&id) {
                self.close_pane(id);
            }
        }
        self.act(Ask::Acted(format!("closed {name}")), format!("tmux kill-session -t {} && echo {OK}", quote(&format!("={name}"))));
    }

    pub(crate) fn rename_session(&mut self, old: String, new: String) {
        if !valid_name(&new) {
            self.say(true, "names use letters, digits, . _ - only".into());
            return;
        }
        if let Some(id) = self.tmux_att.remove(&old) {
            self.tmux_att.insert(new.clone(), id);
        }
        self.act(Ask::Acted(format!("renamed to {new}")), format!("tmux rename-session -t {} {} && echo {OK}", quote(&format!("={old}")), quote(&new)));
    }

    fn remove_worktree(&mut self, repo: String, wt: String, branch: String) {
        let names: Vec<String> = self.sessions_in(&wt).iter().map(|t| t.name.clone()).collect();
        for n in &names {
            self.kill_session(n);
        }
        // -d refuses a branch with unmerged work, which then stays
        let cmd = format!(
            "git -C {r} worktree remove {w} && (git -C {r} branch -d {b} >/dev/null 2>&1 || echo 'kept branch {bb}: it has unmerged commits') && echo {OK}",
            r = quote(&repo),
            w = quote(&wt),
            b = quote(&branch),
            bb = branch.replace('\'', "")
        );
        self.act(Ask::Acted(format!("removed worktree {}", wt.rsplit('/').next().unwrap_or(&wt))), cmd);
        if self.spaces.current.as_deref() == Some(wt.as_str()) {
            self.spaces.current = None;
        }
    }

    fn trash_project(&mut self, path: String, name: String) {
        let cmd = format!("mkdir -p \"$HOME\"/work/.trash && mv {} \"$HOME\"/work/.trash/{}-$(date +%Y%m%d-%H%M%S) && echo {OK}", quote(&path), quote(&name));
        self.act(Ask::Acted(format!("moved {name} to ~/work/.trash")), cmd);
    }

    /// True on the second click of the same action.
    fn space_armed(&mut self, what: &str) -> bool {
        if self.spaces.armed.as_deref() == Some(what) {
            self.spaces.armed = None;
            true
        } else {
            self.spaces.armed = Some(what.to_string());
            false
        }
    }

    pub(crate) fn sidebar(&self, cx: &mut Context<Self>) -> Div {
        let s = &self.spaces;
        let filter = s.filter.read(cx).value().trim().to_lowercase();
        let focus_name = match self.view {
            View::Term(id) => self.tmux_name(id),
            _ => None,
        };
        let armed = s.armed.clone();
        // row actions show when the pointer is on the row (or when armed)
        let tool = |id: String, ic: &'static str, hot: bool, group: String| {
            let d = div()
                .id(ElementId::Name(id.into()))
                .size(px(20.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .cursor_pointer()
                .bg(if hot { alpha(RED, 0.25) } else { alpha(BG, 0.0) })
                .hover(|d| d.bg(rgb(LINE)))
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(icon(ic, 11., if hot { RED } else { MUTED }));
            if hot || group.is_empty() { d } else { d.invisible().group_hover(group, |s| s.visible()) }
        };
        let dot = |c: u32| div().size(px(6.)).flex_none().rounded_full().bg(rgb(c));

        let session_row = |t: &TmuxSession, indent: f32, cx: &mut Context<Self>| -> Div {
            let (c, st) = match t.status {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "working"),
                _ if t.agent.is_some() => (GREEN, "idle"),
                _ => (FAINT, "shell"),
            };
            let name = t.name.clone();
            let on = focus_name.as_deref() == Some(name.as_str());
            if s.renaming.as_deref() == Some(name.as_str()) {
                return div().pl(px(indent)).pr(px(8.)).py(px(3.)).child(div().h(px(24.)).px(px(6.)).flex().items_center().rounded(px(5.)).bg(rgb(BG)).border_1().border_color(rgb(ACCENT)).text_size(px(11.)).child(Input::new(&s.rename).appearance(false)));
            }
            let kill_key = format!("kill:{name}");
            let hot = armed.as_deref() == Some(kill_key.as_str());
            let (n1, n2, n3, n4) = (name.clone(), name.clone(), name.clone(), name.clone());
            let busy = t.agent.is_some() && matches!(t.status, AgentStatus::Working | AgentStatus::NeedsYou);
            div().child(
                div()
                    .id(ElementId::Name(format!("sp-s-{name}").into()))
                    .group(format!("g-{name}"))
                    .h(px(26.))
                    .pl(px(indent))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(7.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.12) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&n1);
                        cx.notify();
                    }))
                    .child(dot(c))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(rgb(if on { FG } else { MUTED })).child(crate::side::pretty(t)))
                    .child(div().flex_none().text_size(px(9.5)).text_color(rgb(c)).child(if hot { "close?".to_string() } else { st.to_string() }))
                    .child(tool(format!("sp-b-{name}"), "columns-2", false, format!("g-{name}")).on_click(cx.listener(move |this, _, _, cx| {
                        if let View::Term(f) = this.view {
                            this.split_after = Some((f, 1));
                        }
                        this.open_tmux(&n2);
                        cx.notify();
                    })))
                    .child(tool(format!("sp-r-{name}"), "pencil", false, format!("g-{name}")).on_click(cx.listener(move |this, _, window, cx| {
                        this.spaces.renaming = Some(n3.clone());
                        this.spaces.rename.update(cx, |s, cx| {
                            s.set_value(n3.clone(), window, cx);
                            s.focus(window, cx);
                        });
                        cx.notify();
                    })))
                    .child(tool(format!("sp-k-{name}"), "x", hot, format!("g-{name}")).on_click(cx.listener(move |this, _, _, cx| {
                        // a running agent needs a second click; a quiet one closes at once
                        if !busy || this.space_armed(&format!("kill:{n4}")) {
                            this.spaces.armed = None;
                            this.kill_session(&n4);
                        }
                        cx.notify();
                    }))),
            )
        };

        let mut list = div().flex().flex_col();
        // needs you, first
        for t in self.tmux.iter().filter(|t| t.status == AgentStatus::NeedsYou) {
            list = list.child(div().mx(px(8.)).mb(px(4.)).rounded(px(6.)).bg(alpha(RED, 0.10)).child(session_row(t, 8., cx)));
        }
        let mut placed: HashSet<&str> = HashSet::new();
        for (i, r) in self.repos.iter().enumerate() {
            let wts = s.trees.get(&r.path).cloned().unwrap_or_default();
            let mut spaces: Vec<(String, String, bool)> = vec![(r.path.clone(), r.branch.clone(), true)];
            spaces.extend(wts.into_iter().map(|(p, b)| (p, b, false)));
            let per: Vec<(String, String, bool, Vec<&TmuxSession>)> = spaces.into_iter().map(|(p, b, m)| {
                let ss = self.sessions_in(&p);
                (p, b, m, ss)
            }).collect();
            let running: usize = per.iter().map(|x| x.3.len()).sum();
            let matches = filter.is_empty() || r.name.to_lowercase().contains(&filter) || per.iter().any(|x| x.0.to_lowercase().contains(&filter) || x.3.iter().any(|t| t.name.to_lowercase().contains(&filter)));
            if !matches {
                continue;
            }
            for x in &per {
                for t in &x.3 {
                    placed.insert(t.name.as_str());
                }
            }
            // projects with something running start open; a click flips that
            let expanded = ((running > 0) != s.open.contains(&r.path)) || !filter.is_empty();
            let path = r.path.clone();
            let (p1, p2, p3, p4) = (path.clone(), path.clone(), path.clone(), path.clone());
            let name = r.name.clone();
            let trash_key = format!("trash:{path}");
            let hot = armed.as_deref() == Some(trash_key.as_str());
            list = list.child(
                div()
                    .id(ElementId::Name(format!("sp-p{i}").into()))
                    .group(format!("gp{i}"))
                    .h(px(30.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if !this.spaces.open.remove(&p1) {
                            this.spaces.open.insert(p1.clone());
                        }
                        cx.notify();
                    }))
                    .child(icon(if expanded { "chevron-down" } else { "chevron-right" }, 11., FAINT))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(FG)).child(r.name.clone()))
                    .children((running > 0).then(|| div().flex_none().text_size(px(9.5)).text_color(rgb(STEEL)).child(running.to_string())))
                    .children((r.dirty > 0).then(|| div().flex_none().text_size(px(9.5)).text_color(rgb(AMBER)).child(format!("±{}", r.dirty))))
                    .child(tool(format!("sp-pw{i}"), "plus", false, format!("gp{i}")).on_click(cx.listener(move |this, _, _, cx| {
                        let i = this.repos.iter().position(|r| r.path == p2);
                        this.open_launcher(Who::Solo(Some(bramble_proto::AgentKind::Claude)), None);
                        this.launch_new_worktree(i);
                        cx.notify();
                    })))
                    .child(tool(format!("sp-pg{i}"), "git-branch", false, format!("gp{i}")).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(i) = this.repos.iter().position(|r| r.path == p3) {
                            this.repo_pick = i;
                        }
                        this.set_mode(crate::sys::Mode::Git);
                        cx.notify();
                    })))
                    .child(tool(format!("sp-pt{i}"), "trash", hot, format!("gp{i}")).on_click(cx.listener(move |this, _, _, cx| {
                        let busy = this.tmux.iter().any(|t| this.place_of(t).map_or(false, |(r, _)| r == p4));
                        let wts = this.spaces.trees.get(&p4).map_or(0, |w| w.len());
                        if busy || wts > 0 {
                            this.say(true, format!("{name}: close its sessions and remove its worktrees first"));
                        } else if this.space_armed(&format!("trash:{p4}")) {
                            this.trash_project(p4.clone(), name.clone());
                        } else {
                            this.say(true, format!("click the bin again to move {name} to ~/work/.trash"));
                        }
                        cx.notify();
                    }))),
            );
            if !expanded {
                continue;
            }
            for (j, (wt, branch, main, ss)) in per.into_iter().enumerate() {
                let on = s.current.as_deref() == Some(wt.as_str());
                let label = if main { format!("main · {branch}") } else { format!("{} · {branch}", wt.rsplit('/').next().unwrap_or(&wt)) };
                let (w1, w2, w3, b3, rp) = (wt.clone(), wt.clone(), wt.clone(), branch.clone(), path.clone());
                let rm_key = format!("rmwt:{wt}");
                let hot = armed.as_deref() == Some(rm_key.as_str());
                let n = ss.len();
                list = list.child(
                    div()
                        .id(ElementId::Name(format!("sp-w{i}-{j}").into()))
                        .group(format!("gw{i}-{j}"))
                        .h(px(26.))
                        .pl(px(24.))
                        .pr(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(7.))
                        .cursor_pointer()
                        .bg(if on { alpha(ACCENT, 0.10) } else { alpha(BG, 0.0) })
                        .hover(|d| d.bg(rgb(PANEL)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.switch_space(w1.clone());
                            cx.notify();
                        }))
                        .child(icon(if main { "folder" } else { "git-branch" }, 11., if on { ACCENT } else { FAINT }))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(rgb(if on { FG } else { MUTED })).child(if hot { format!("remove {label}? click again") } else { label }))
                        .children((n > 0).then(|| div().flex_none().text_size(px(9.5)).text_color(rgb(FAINT)).child(n.to_string())))
                        .child(tool(format!("sp-wa{i}-{j}"), "plus", false, format!("gw{i}-{j}")).on_click(cx.listener(move |this, _, _, cx| {
                            let i = this.repos.iter().position(|r| r.path == rp);
                            this.open_launcher(Who::Solo(Some(bramble_proto::AgentKind::Claude)), None);
                            this.launch_at(i, &w2);
                            cx.notify();
                        })))
                        .children((!main).then(|| {
                            let repo = path.clone();
                            tool(format!("sp-wr{i}-{j}"), "trash", hot, format!("gw{i}-{j}")).on_click(cx.listener(move |this, _, _, cx| {
                                if this.space_armed(&format!("rmwt:{w3}")) {
                                    this.remove_worktree(repo.clone(), w3.clone(), b3.clone());
                                }
                                cx.notify();
                            }))
                        })),
                );
                for t in ss {
                    list = list.child(session_row(t, 42., cx));
                }
            }
        }
        // sessions outside every project
        let loose: Vec<&TmuxSession> = self.tmux.iter().filter(|t| !placed.contains(t.name.as_str()) && t.status != AgentStatus::NeedsYou && (filter.is_empty() || t.name.to_lowercase().contains(&filter))).collect();
        if !loose.is_empty() {
            list = list.child(div().px(px(10.)).pt(px(12.)).pb(px(4.)).text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(FAINT)).child("ELSEWHERE"));
            for t in loose {
                list = list.child(session_row(t, 14., cx));
            }
        }

        let head = div()
            .flex_none()
            .p(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(div().flex_1().h(px(26.)).px(px(6.)).flex().items_center().rounded(px(5.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.)).child(Input::new(&s.filter).appearance(false)))
            .child(tool("sp-new".into(), "plus", false, String::new()).on_click(cx.listener(|this, _, _, cx| {
                this.open_launcher(Who::Solo(Some(bramble_proto::AgentKind::Claude)), None);
                cx.notify();
            })))
            .child(tool("sp-scan".into(), "rotate-cw", false, String::new()).on_click(cx.listener(|this, _, _, cx| {
                this.scan_spaces();
                cx.notify();
            })))
            .child(tool("sp-pin".into(), "panel-left", false, String::new()).on_click(cx.listener(|this, _, _, cx| {
                this.toggle_spaces();
                cx.notify();
            })));
        div()
            .w(px(SIDE))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .font_family(UI)
            .bg(alpha(PANEL, 0.98))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(head)
            .child(div().id("sp-scroll").flex_1().min_h_0().overflow_y_scroll().pt(px(6.)).pb(px(12.)).child(list))
    }
}

impl Brambler {
    /// The launcher, set to start in this worktree.
    pub(crate) fn launch_at(&mut self, repo: Option<usize>, wt: &str) {
        self.launch_set(repo, if repo.and_then(|i| self.repos.get(i)).map_or(false, |r| r.path == wt) { Place::Main } else { Place::At(wt.to_string()) });
    }

    /// The launcher, set to make a new worktree of this project.
    pub(crate) fn launch_new_worktree(&mut self, repo: Option<usize>) {
        self.launch_set(repo, Place::NewWorktree);
    }
}

#[cfg(test)]
mod tests {
    use super::{home_of, parse_trees};

    #[test]
    fn trees_and_homes() {
        let t = "@@repo@@/w/a\nworktree /w/a\nbranch refs/heads/main\n\nworktree /w/.wt/a/x\nbranch refs/heads/bramble/x\n\n@@repo@@/w/b\nworktree /w/b\nbranch refs/heads/main\n";
        let m = parse_trees(t);
        assert_eq!(m["/w/a"], vec![("/w/.wt/a/x".to_string(), "bramble/x".to_string())]);
        assert!(m["/w/b"].is_empty());
        let roots = ["/w/a", "/w/.wt/a/x", "/w/ab"];
        assert_eq!(home_of("/w/.wt/a/x/src", roots.iter().copied()), Some("/w/.wt/a/x"));
        assert_eq!(home_of("/w/ab", roots.iter().copied()), Some("/w/ab"));
        assert_eq!(home_of("/w/abc", roots.iter().copied()), None);
    }
}
