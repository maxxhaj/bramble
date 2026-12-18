//! Git: a project's changes (stage, diff, commit, pull, push) and the agent
//! tasks waiting for review (diff, then commit, PR, merge or discard).
//! Anything that leaves the machine or throws work away needs a second click.

use bramble_proto::{ClientMsg, FileDiff, GitInfo, GitOp, TaskAction, TaskId, TaskState};
use gpui_kit::*;

use crate::view::{STEEL, alpha, icon, keycap, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::Brambler;

#[derive(Default)]
pub struct Git {
    pub info: Option<GitInfo>,
    /// What the right side shows.
    pub file: Option<(String, bool, Option<FileDiff>)>,
    pub task: Option<(TaskId, Vec<FileDiff>)>,
    /// A dangerous action clicked once; the second click runs it.
    pub armed: Option<String>,
}

impl Brambler {
    fn git_path(&self) -> Option<String> {
        self.repos.get(self.repo_pick).map(|r| r.path.clone())
    }

    pub(crate) fn git_refresh(&mut self) {
        if let Some(repo) = self.git_path() {
            if self.git.info.as_ref().map_or(false, |i| i.repo != repo) {
                self.git.info = None;
                self.git.file = None;
            }
            self.send(ClientMsg::GitStatus { repo });
        }
    }

    fn git_do(&mut self, op: GitOp) {
        if let Some(repo) = self.git_path() {
            self.git.armed = None;
            self.send(ClientMsg::GitAct { repo, op });
        }
    }

    pub(crate) fn git_commit(&mut self, message: String) -> bool {
        let staged = self.git.info.as_ref().map_or(0, |i| i.files.iter().filter(|f| f.staged != ' ' && f.staged != '?').count());
        if staged == 0 {
            self.say(true, "nothing is staged. stage files first.".into());
            return false;
        }
        self.git_do(GitOp::Commit { message });
        true
    }

    fn git_open(&mut self, path: String, staged: bool) {
        if let Some(repo) = self.git_path() {
            self.git.task = None;
            self.git.file = Some((path.clone(), staged, None));
            self.send(ClientMsg::GitDiff { repo, path, staged });
        }
    }

    /// True on the second click of the same action.
    pub(crate) fn confirmed(&mut self, what: &str) -> bool {
        if self.git.armed.as_deref() == Some(what) {
            self.git.armed = None;
            true
        } else {
            self.git.armed = Some(what.to_string());
            false
        }
    }

    pub(crate) fn git_view(&self, cx: &mut Context<Self>) -> Div {
        let narrow = self.win_w < 900.0;
        let info = self.git.info.as_ref();
        let armed = self.git.armed.clone();
        let label = |text: &'static str| div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(FAINT)).child(text);

        // ── projects, changed ones first
        let mut repos: Vec<(usize, &bramble_proto::Repo)> = self.repos.iter().enumerate().collect();
        repos.sort_by_key(|(_, r)| r.dirty == 0);
        let mut chips = div().id("g-repos").flex().flex_wrap().gap(px(5.)).max_h(px(92.)).overflow_y_scroll();
        for (i, r) in repos {
            let on = i == self.repo_pick;
            chips = chips.child(
                div()
                    .id(ElementId::Name(format!("g-r{i}").into()))
                    .px(px(8.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.22) } else { alpha(PANEL_HI, 0.9) })
                    .text_size(px(10.5))
                    .text_color(rgb(if on { FG } else { MUTED }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.repo_pick = i;
                        this.git_refresh();
                        cx.notify();
                    }))
                    .child(r.name.clone())
                    .children((r.dirty > 0).then(|| div().text_color(rgb(AMBER)).child(r.dirty.to_string()))),
            );
        }

        // ── branch and actions
        let branch = info.map_or("loading...".to_string(), |i| {
            let up = if i.upstream.is_empty() { "no upstream".to_string() } else { format!("↑{} ↓{}", i.ahead, i.behind) };
            format!("{}   {up}", i.branch)
        });
        let push_armed = armed.as_deref() == Some("push");
        let actions = div()
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .child(keycap("g-stage", "stage all".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                this.git_do(GitOp::StageAll);
                cx.notify();
            })))
            .child(keycap("g-pull", "pull".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                this.git_do(GitOp::Pull);
                cx.notify();
            })))
            .child(keycap("g-push", if push_armed { "click again to push".into() } else { "push".into() }, None, push_armed, true).on_click(cx.listener(|this, _, _, cx| {
                if this.confirmed("push") {
                    this.git_do(GitOp::Push);
                }
                cx.notify();
            })))
            .child(keycap("g-prs", "pull requests".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                this.open_prs();
                cx.notify();
            })))
            .child(keycap("g-refresh", "refresh".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                this.git_refresh();
                cx.notify();
            })));

        // ── changed files
        let mut files = div().flex().flex_col();
        for (n, f) in info.map(|i| i.files.as_slice()).unwrap_or_default().iter().enumerate() {
            let staged = f.staged != ' ' && f.staged != '?';
            let unstaged = f.unstaged != ' ';
            let sel = self.git.task.is_none() && self.git.file.as_ref().map_or(false, |x| x.0 == f.path);
            let (open, toggle) = (f.path.clone(), f.path.clone());
            let show_staged = staged && !unstaged;
            files = files.child(
                div()
                    .id(ElementId::Name(format!("g-f{n}").into()))
                    .h(px(26.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if sel { alpha(ACCENT, 0.14) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.git_open(open.clone(), show_staged);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .id(ElementId::Name(format!("g-s{n}").into()))
                            .size(px(14.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(rgb(if staged { GREEN } else { FAINT }))
                            .children((staged && !unstaged).then(|| icon("check", 10., GREEN)))
                            .children((staged && unstaged).then(|| div().w(px(8.)).h(px(2.)).bg(rgb(GREEN))))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                let paths = vec![toggle.clone()];
                                this.git_do(if staged && !unstaged { GitOp::Unstage(paths) } else { GitOp::Stage(paths) });
                                cx.notify();
                            })),
                    )
                    .child(div().w(px(18.)).flex_none().font_family(MONO).text_size(px(10.5)).text_color(rgb(AMBER)).child(format!("{}{}", f.staged, f.unstaged)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(rgb(FG)).child(f.path.clone()))
                    .child(div().flex_none().text_size(px(10.)).text_color(rgb(GREEN)).child(format!("+{}", f.added)))
                    .child(div().flex_none().text_size(px(10.)).text_color(rgb(RED)).child(format!("-{}", f.removed))),
            );
        }
        if info.map_or(false, |i| i.files.is_empty()) {
            files = files.child(div().p(px(6.)).text_size(px(11.)).text_color(rgb(FAINT)).child("working tree clean"));
        }
        let commit = div()
            .px(px(8.))
            .py(px(5.))
            .rounded(px(8.))
            .bg(rgb(BG))
            .border_1()
            .border_color(rgb(LINE))
            .text_size(px(11.))
            .child(gpui_kit::component::input::Input::new(&self.commit_input).appearance(false));

        // ── agent tasks awaiting review
        let mut tasks = div().flex().flex_col();
        for t in self.tasks.iter().filter(|t| !matches!(t.state, TaskState::Merged | TaskState::Discarded)) {
            let id = t.id;
            let sel = self.git.task.as_ref().map_or(false, |x| x.0 == id);
            let (c, st) = match t.state {
                TaskState::NeedsYou => (RED, "needs you"),
                TaskState::Working => (AMBER, "working"),
                _ => (STEEL, "review"),
            };
            tasks = tasks.child(
                div()
                    .id(ElementId::Name(format!("g-t{id}").into()))
                    .h(px(30.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if sel { alpha(ACCENT, 0.14) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.git.file = None;
                        this.git.task = Some((id, Vec::new()));
                        this.send(ClientMsg::GetDiff { task: id });
                        cx.notify();
                    }))
                    .child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(c)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(rgb(FG)).child(t.title.clone()))
                    .child(div().flex_none().text_size(px(10.)).text_color(rgb(FAINT)).child(self.crew_label(t)))
                    .child(div().flex_none().text_size(px(10.)).text_color(rgb(c)).child(st))
                    .child(div().flex_none().text_size(px(10.)).text_color(rgb(FAINT)).child(format!("+{} -{}", t.added, t.removed))),
            );
        }
        let has_tasks = self.tasks.iter().any(|t| !matches!(t.state, TaskState::Merged | TaskState::Discarded));

        let left = div()
            .id("g-left")
            .flex_none()
            .w(px(if narrow { self.win_w * 0.46 } else { 400.0 }))
            .h_full()
            .overflow_y_scroll()
            .p(px(14.))
            .pb(px(90.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .bg(alpha(PANEL, 0.6))
            .border_r_1()
            .border_color(rgb(LINE))
            .child(chips)
            .child(div().flex().items_center().gap(px(8.)).child(icon("git-branch", 14., STEEL)).child(div().text_size(px(12.)).text_color(rgb(FG)).child(branch)))
            .child(actions)
            .child(label("CHANGES"))
            .child(files)
            .child(commit)
            .child(div().text_size(px(9.5)).text_color(rgb(FAINT)).child("enter commits the staged files"))
            .children(has_tasks.then(|| label("AGENT TASKS")))
            .child(tasks);

        // ── the diff
        let mut right = div().id("g-diff").flex_1().min_w_0().h_full().overflow_y_scroll().p(px(14.)).pb(px(90.)).flex().flex_col().gap(px(12.));
        if let Some((id, diffs)) = &self.git.task {
            let id = *id;
            let mut bar = div().flex().flex_wrap().gap(px(6.));
            for (name, action, danger) in [("commit", TaskAction::Commit, false), ("open PR", TaskAction::PullRequest, true), ("merge", TaskAction::Merge, true), ("discard", TaskAction::Discard, true)] {
                let key = format!("task{id}{name}");
                let hot = armed.as_deref() == Some(key.as_str());
                bar = bar.child(keycap(ElementId::Name(key.clone().into()), if hot { format!("click again to {name}") } else { name.to_string() }, None, hot, danger).on_click(cx.listener(move |this, _, _, cx| {
                    if !danger || this.confirmed(&key) {
                        this.send(ClientMsg::TaskAction { task: id, action });
                        this.say(false, format!("{name}..."));
                    }
                    cx.notify();
                })));
            }
            right = right.child(bar).children(self.mail_view(id)).children(self.review_bar(cx));
            if diffs.is_empty() {
                right = right.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("loading the diff, or there is nothing to show"));
            }
            for d in diffs {
                right = right.child(div().flex_none().child(self.review_diff(d, cx)));
            }
        } else {
            right = match &self.git.file {
                Some((_, _, Some(d))) => right.children(self.review_bar(cx)).child(div().flex_none().child(self.review_diff(d, cx))),
                Some((path, _, None)) => right.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(format!("no text diff for {path} (new, binary, or still loading)"))),
                None => right.child(div().text_size(px(11.5)).text_color(rgb(FAINT)).child("pick a changed file or a task to read its diff")),
            };
        }
        div().size_full().flex().font_family(UI).text_color(rgb(MUTED)).child(left).child(right)
    }
}
