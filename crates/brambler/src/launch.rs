//! The launcher: what to start, where, and who.
//! project (or a new one) -> main folder, a new worktree or an existing one ->
//! one agent (with a model) or a lead with workers -> an optional first message.
//! Opened from a pane's split button it also offers what is already running,
//! and whatever starts lands beside that pane.

use bramble_proto::{AgentKind, ClientMsg, SessionId};
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::*;

use crate::termview::Ask;
use crate::view::{STEEL, alpha, icon, keycap, ACCENT, BG, FAINT, FG, LINE, MUTED, PANEL, PANEL_HI, RED, TOPBAR, UI};
use crate::Brambler;

const MODELS: [&str; 4] = ["default", "opus", "sonnet", "haiku"];
const MARK: &str = "@@ready@@";

#[derive(Clone, PartialEq)]
pub enum Place {
    Main,
    NewWorktree,
    At(String),
}

#[derive(Clone)]
pub enum Who {
    /// One agent, or a shell (None).
    Solo(Option<AgentKind>),
    Team(AgentKind, Vec<Option<AgentKind>>),
}

/// What to start once the folder is ready.
pub struct Plan {
    who: Who,
    base: String,
    model: usize,
    prompt: String,
    split: Option<SessionId>,
    /// A new worktree to make in the folder first (its name).
    wt: Option<String>,
    /// Team: every worker gets its own worktree, so they never edit the same files.
    isolate: bool,
}

/// A team waiting for its workers' worktrees before it can start.
struct TeamWait {
    name: String,
    repo: String,
    lead: AgentKind,
    workers: Vec<Option<AgentKind>>,
    model: String,
    /// worktree name per worker, and its path once the server made it
    names: Vec<String>,
    paths: Vec<Option<String>>,
}

pub struct Launch {
    pub filter: Entity<InputState>,
    pub wt_name: Entity<InputState>,
    pub prompt: Entity<TextareaState>,
    pub focus: bool,
    repo: Option<usize>,
    place: Place,
    who: Who,
    model: usize,
    /// (path, branch) of the chosen project's other worktrees.
    worktrees: Vec<(String, String)>,
    /// Splitting this pane: start beside it, and offer what already runs.
    split: Option<SessionId>,
    plan: Option<Plan>,
    isolate: bool,
    team_wait: Option<TeamWait>,
    error: Option<String>,
}

impl Launch {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("find, name a new one, or paste a git URL")),
            wt_name: cx.new(|cx| InputState::new(window, cx).placeholder("worktree name, e.g. fix-login")),
            prompt: cx.new(|cx| TextareaState::new(window, cx).placeholder("first message (optional)")),
            focus: false,
            repo: None,
            place: Place::Main,
            who: Who::Solo(Some(AgentKind::Claude)),
            model: 0,
            worktrees: Vec::new(),
            split: None,
            plan: None,
            isolate: false,
            team_wait: None,
            error: None,
        }
    }
}

/// Letters, digits, `.`, `_` and `-`, starting with a letter or digit.
pub fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.chars().next().map_or(false, |c| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// "https://github.com/a/b.git" or "git@host:a/b" -> "b"
pub fn clone_name(url: &str) -> Option<String> {
    let git = url.starts_with("https://") || url.starts_with("git@") || url.starts_with("ssh://");
    let last = url.trim_end_matches('/').rsplit(['/', ':']).next()?.trim_end_matches(".git");
    (git && !url.contains(char::is_whitespace) && valid_name(last)).then(|| last.to_string())
}

/// A folder name turned into something `valid_name` accepts.
pub fn slug(s: &str) -> String {
    let t: String = s.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
    let t = t.trim_matches(|c: char| !c.is_ascii_alphanumeric()).chars().take(40).collect::<String>();
    if t.is_empty() { "work".into() } else { t }
}

/// `git worktree list --porcelain` -> (path, branch), the main one first.
pub fn parse_worktrees(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for block in text.split("\n\n") {
        let path = block.lines().find_map(|l| l.strip_prefix("worktree "));
        let branch = block.lines().find_map(|l| l.strip_prefix("branch refs/heads/")).unwrap_or("detached");
        if let Some(p) = path {
            out.push((p.to_string(), branch.to_string()));
        }
    }
    out
}

fn kind_name(k: Option<AgentKind>) -> &'static str {
    match k {
        Some(AgentKind::Claude) => "claude",
        Some(AgentKind::Agy) => "agy",
        None => "shell",
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl Brambler {
    pub(crate) fn open_launcher(&mut self, who: Who, split: Option<SessionId>) {
        self.palette = None;
        self.drawer_open = false;
        let l = &mut self.launch;
        l.who = who;
        l.split = split;
        l.error = None;
        l.focus = true;
        l.place = Place::Main;
        l.repo = (!self.repos.is_empty()).then_some(self.repo_pick.min(self.repos.len().saturating_sub(1)));
        // splitting: start where that pane is
        if let Some(cwd) = split.and_then(|id| self.pane_cwd(id)) {
            let best = self.repos.iter().enumerate().filter(|(_, r)| cwd == r.path || cwd.starts_with(&format!("{}/", r.path))).max_by_key(|(_, r)| r.path.len()).map(|(i, r)| (i, r.path == cwd));
            self.launch.repo = best.map(|b| b.0);
            if best.map_or(true, |b| !b.1) {
                self.launch.place = Place::At(cwd);
            }
        }
        self.anim_gen += 1;
        self.new_menu = true;
        self.ask_worktrees();
    }

    /// A fresh project list: keep the launcher on the same project, or pick one.
    pub(crate) fn set_repos(&mut self, repos: Vec<bramble_proto::Repo>) {
        let was = self.launch.repo.and_then(|i| self.repos.get(i)).map(|r| r.path.clone());
        self.repos = repos;
        let now = was.as_ref().and_then(|p| self.repos.iter().position(|r| &r.path == p));
        let fresh = was.is_none() && self.new_menu && !matches!(self.launch.place, Place::At(_)) && !self.repos.is_empty();
        self.launch.repo = if fresh { Some(self.repo_pick.min(self.repos.len() - 1)) } else { now };
        if fresh {
            self.ask_worktrees();
        }
    }

    pub(crate) fn launch_set(&mut self, repo: Option<usize>, place: Place) {
        self.launch.repo = repo;
        self.launch.place = place;
        self.ask_worktrees();
    }

    pub(crate) fn close_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.new_menu = false;
        self.launch.split = None;
        window.focus(&self.focus, cx);
    }

    fn pane_cwd(&self, id: SessionId) -> Option<String> {
        let name = self.tmux_name(id)?;
        self.tmux.iter().find(|t| t.name == name).map(|t| t.cwd.clone())
    }

    fn ask_worktrees(&mut self) {
        self.launch.worktrees.clear();
        let Some(repo) = self.launch.repo.and_then(|i| self.repos.get(i)).map(|r| r.path.clone()) else { return };
        self.next_exec += 1;
        let id = self.next_exec;
        self.execs.insert(id, (Ask::Worktrees(repo.clone()), Vec::new()));
        self.send(ClientMsg::Exec { id, cwd: "~".into(), cmd: format!("git -C {} worktree list --porcelain", quote(&repo)), timeout_s: 15 });
    }

    pub(crate) fn on_worktrees(&mut self, repo: String, text: &str) {
        if self.launch.repo.and_then(|i| self.repos.get(i)).map_or(false, |r| r.path == repo) {
            self.launch.worktrees = parse_worktrees(text).into_iter().filter(|w| w.0 != repo).collect();
        }
    }

    /// The prepare command (if the folder must be made first), the folder when
    /// it is already known, and what to start.
    fn plan(&self, cx: &App) -> Result<(Option<String>, Option<String>, Plan), String> {
        let l = &self.launch;
        let filter = l.filter.read(cx).value().trim().to_string();
        let repo = l.repo.and_then(|i| self.repos.get(i));
        let new_project = repo.is_none() && !matches!(l.place, Place::At(_));
        let cloned = clone_name(&filter);
        if new_project && !valid_name(&filter) && cloned.is_none() {
            return Err("pick a project, or type a name (letters, digits, . _ -) to make one".into());
        }
        let wt = l.wt_name.read(cx).value().trim().to_string();
        if l.place == Place::NewWorktree && !valid_name(&wt) {
            return Err("give the worktree a name (letters, digits, . _ -)".into());
        }
        if let Who::Team(_, w) = &l.who {
            if w.is_empty() {
                return Err("a team needs at least one worker".into());
            }
        }
        let name = repo.map(|r| r.name.clone()).or_else(|| cloned.clone()).unwrap_or_else(|| filter.clone());
        let base = match &l.place {
            Place::NewWorktree => wt.clone(),
            Place::At(p) => slug(p.rsplit('/').next().unwrap_or(p)),
            Place::Main => slug(&name),
        };
        let mut steps = Vec::new();
        if let (true, Some(c)) = (new_project, &cloned) {
            steps.push(format!("mkdir -p \"$HOME\"/work && git clone -q {} \"$HOME\"/work/{c} && cd \"$HOME\"/work/{c}", quote(&filter)));
        } else if new_project {
            steps.push(format!("mkdir -p \"$HOME\"/work/{f} && cd \"$HOME\"/work/{f} && (git rev-parse --git-dir >/dev/null 2>&1 || git init -q)", f = quote(&filter)));
        } else if let Some(r) = repo.filter(|_| !matches!(l.place, Place::At(_))) {
            steps.push(format!("cd {}", quote(&r.path)));
        }
        if l.place == Place::NewWorktree && new_project {
            // the worktree starts from HEAD, so a brand new project needs a first commit
            steps.push("(git rev-parse -q --verify HEAD >/dev/null || git commit -q --allow-empty -m 'first commit')".into());
        }
        let known = match (&l.place, repo, new_project) {
            (Place::At(p), _, _) => Some(p.clone()),
            (Place::Main | Place::NewWorktree, Some(r), false) => Some(r.path.clone()),
            _ => None,
        };
        let prep = known.is_none().then(|| format!("{} && printf '{MARK}%s' \"$PWD\"", steps.join(" && ")));
        let prompt = l.prompt.read(cx).value().trim().to_string();
        Ok((prep, known, Plan { who: l.who.clone(), base, model: l.model, prompt, split: l.split, wt: (l.place == Place::NewWorktree).then(|| wt.clone()), isolate: l.isolate && matches!(l.who, Who::Team(..)) }))
    }

    fn launch_go(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (prep, known, plan) = match self.plan(cx) {
            Ok(x) => x,
            Err(e) => {
                self.launch.error = Some(e);
                return;
            }
        };
        if let Some(i) = self.launch.repo {
            self.repo_pick = i;
        }
        match (prep, known) {
            (_, Some(cwd)) => self.begin(plan, cwd),
            (Some(cmd), None) => {
                self.next_exec += 1;
                let id = self.next_exec;
                self.execs.insert(id, (Ask::Launch, Vec::new()));
                self.launch.plan = Some(plan);
                self.send(ClientMsg::Exec { id, cwd: "~".into(), cmd, timeout_s: 60 });
                self.say(false, "preparing the folder...".into());
            }
            (None, None) => return,
        }
        self.launch.prompt.update(cx, |s, cx| s.set_value("", window, cx));
        self.launch.wt_name.update(cx, |s, cx| s.set_value("", window, cx));
        self.close_launcher(window, cx);
    }

    /// The prepare command finished: start in the folder it printed, or say why not.
    pub(crate) fn on_prepared(&mut self, out: &str) {
        let Some(plan) = self.launch.plan.take() else { return };
        match out.rsplit_once(MARK) {
            Some((_, cwd)) if !cwd.trim().is_empty() => self.begin(plan, cwd.trim().to_string()),
            _ => {
                let why: Vec<&str> = out.lines().filter(|l| !l.trim().is_empty()).collect();
                let why = why.iter().rev().take(2).rev().cloned().collect::<Vec<_>>().join("  ");
                self.say(true, format!("could not prepare the folder: {}", if why.is_empty() { "no output".into() } else { why }));
            }
        }
    }

    /// The folder is ready: make the worktree first if one was asked for, else start.
    fn begin(&mut self, plan: Plan, cwd: String) {
        match plan.wt.clone() {
            Some(name) => {
                self.say(false, format!("making worktree {name}..."));
                self.launch.plan = Some(plan);
                self.send(ClientMsg::WorktreeAdd { repo: cwd, name, base: String::new() });
            }
            None => self.start(plan, cwd),
        }
    }

    /// The server finished a worktree add or remove.
    pub(crate) fn on_worktree_done(&mut self, ok: bool, msg: String, path: String) {
        if self.launch.team_wait.is_some() {
            self.team_worktree_done(ok, msg, path);
            return;
        }
        if let Some(kind) = self.pj.wt_wait.take() {
            if ok {
                let base = path.rsplit('/').next().unwrap_or("wt").to_string();
                self.quick_start(kind, path, base);
            } else {
                self.say(true, msg);
            }
            return;
        }
        match self.launch.plan.take() {
            Some(plan) if plan.wt.is_some() && ok => self.start(plan, path),
            _ => self.say(!ok, msg),
        }
    }

    /// A session name nobody uses yet.
    pub(crate) fn free(&self, want: String) -> String {
        let taken = |n: &str| self.tmux.iter().any(|t| t.name == n || t.name.starts_with(&format!("{n}-lead")) || t.name.starts_with(&format!("{n}-w")));
        (1..).map(|i| if i == 1 { want.clone() } else { format!("{want}{i}") }).find(|n| !taken(n)).unwrap_or(want)
    }

    fn start(&mut self, plan: Plan, cwd: String) {
        self.set_mode(crate::sys::Mode::Work);
        let count = match &plan.who {
            Who::Solo(_) => 1,
            Who::Team(_, w) => 1 + w.len(),
        };
        self.split_after = plan.split.filter(|p| self.panes.contains(p)).map(|p| (p, count as u8));
        match plan.who {
            Who::Solo(kind) => {
                let name = self.free(format!("{}-{}", plan.base, if kind.is_none() { "sh" } else { kind_name(kind) }));
                let mut cmd: Vec<String> = match kind {
                    Some(AgentKind::Claude) => vec!["claude".into()],
                    Some(AgentKind::Agy) => vec!["agy".into()],
                    None => vec![],
                };
                if kind == Some(AgentKind::Claude) && plan.model > 0 {
                    cmd.extend(["--model".into(), MODELS[plan.model].into()]);
                }
                if !plan.prompt.is_empty() {
                    match kind {
                        // claude takes the first message on its command line
                        Some(AgentKind::Claude) => cmd.push(plan.prompt),
                        Some(AgentKind::Agy) => self.pending_prompts.push((name.clone(), plan.prompt)),
                        None => {}
                    }
                }
                self.attach_q.push_back(name.clone());
                self.say(false, format!("starting {name} in {}...", cwd.replace("/home/herd", "~")));
                self.send(ClientMsg::NewTmux { name, cwd, cmd });
            }
            Who::Team(lead, workers) => {
                let name = self.free(plan.base);
                if !plan.prompt.is_empty() {
                    self.pending_prompts.push((format!("{name}-lead"), plan.prompt));
                }
                if plan.isolate {
                    // workers each get a worktree first; the team starts when all of them exist
                    let names: Vec<String> = (1..=workers.len()).map(|i| format!("{name}-w{i}")).collect();
                    let model = if plan.model > 0 { MODELS[plan.model].to_string() } else { String::new() };
                    self.say(false, format!("making {} worktrees for team {name}...", names.len()));
                    for n in &names {
                        self.send(ClientMsg::WorktreeAdd { repo: cwd.clone(), name: n.clone(), base: String::new() });
                    }
                    let paths = vec![None; names.len()];
                    self.launch.team_wait = Some(TeamWait { name, repo: cwd, lead, workers, model, names, paths });
                    return;
                }
                self.say(false, format!("starting team {name} in {}...", cwd.replace("/home/herd", "~")));
                let model = if plan.model > 0 { MODELS[plan.model].to_string() } else { String::new() };
                let seat = |kind: Option<AgentKind>| bramble_proto::Member { kind, model: if kind.is_some() { model.clone() } else { String::new() }, cwd: String::new() };
                let members: Vec<_> = workers.into_iter().map(seat).collect();
                self.send(ClientMsg::NewTeam2 { name, cwd, lead: seat(Some(lead)), workers: members });
            }
        }
    }

    /// One of a team's worker worktrees is ready (or failed: that worker shares the project folder).
    fn team_worktree_done(&mut self, ok: bool, msg: String, path: String) {
        let Some(tw) = self.launch.team_wait.as_mut() else { return };
        let slot = tw.names.iter().position(|n| path.ends_with(&format!("/{n}"))).or_else(|| tw.paths.iter().position(|p| p.is_none()));
        if let Some(i) = slot {
            tw.paths[i] = Some(if ok { path } else { tw.repo.clone() });
        }
        if !ok {
            self.say(true, format!("worktree failed, that worker shares the folder: {msg}"));
        }
        let Some(tw) = self.launch.team_wait.as_ref() else { return };
        if tw.paths.iter().any(|p| p.is_none()) {
            return;
        }
        let tw = self.launch.team_wait.take().unwrap();
        let model = tw.model.clone();
        let seat = |kind: Option<AgentKind>, cwd: String| bramble_proto::Member { kind, model: if kind.is_some() { model.clone() } else { String::new() }, cwd };
        let members: Vec<_> = tw.workers.iter().zip(tw.paths.iter()).map(|(k, p)| seat(*k, p.clone().unwrap_or_default())).collect();
        self.say(false, format!("starting team {}...", tw.name));
        self.send(ClientMsg::NewTeam2 { name: tw.name, cwd: tw.repo, lead: seat(Some(tw.lead), String::new()), workers: members });
    }

    /// First messages go out once their agent has started and is waiting.
    pub(crate) fn deliver_prompts(&mut self) {
        let ready: Vec<usize> = self
            .pending_prompts
            .iter()
            .enumerate()
            .filter(|(_, (n, _))| self.tmux.iter().any(|t| &t.name == n && t.agent.is_some() && t.status == bramble_proto::AgentStatus::Idle))
            .map(|(i, _)| i)
            .collect();
        for i in ready.into_iter().rev() {
            let (name, text) = self.pending_prompts.remove(i);
            self.send(ClientMsg::TmuxPrompt { name, text, from: None });
        }
    }

    pub(crate) fn launcher_view(&self, cx: &mut Context<Self>) -> Div {
        let l = &self.launch;
        let filter = l.filter.read(cx).value().trim().to_string();
        let chip = |id: String, text: String, on: bool| {
            div()
                .id(ElementId::Name(id.into()))
                .h(px(24.))
                .px(px(9.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .bg(if on { alpha(ACCENT, 0.2) } else { alpha(PANEL_HI, 1.0) })
                .border_1()
                .border_color(if on { alpha(ACCENT, 0.7) } else { alpha(LINE, 1.0) })
                .hover(|d| d.bg(alpha(ACCENT, 0.12)))
                .text_size(px(11.))
                .text_color(rgb(if on { FG } else { MUTED }))
                .child(text)
        };
        let label = |t: &'static str| div().text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(FAINT)).child(t);
        let field = || div().h(px(28.)).px(px(8.)).flex().items_center().rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.5));

        // ── projects
        let mut list = div().id("ln-projects").flex_1().min_h_0().overflow_y_scroll().flex().flex_col();
        let mut shown: Vec<(usize, &bramble_proto::Repo)> = self.repos.iter().enumerate().filter(|(_, r)| filter.is_empty() || crate::palette::fuzzy(&filter, &r.name).is_some()).collect();
        if !filter.is_empty() {
            shown.sort_by_key(|(_, r)| crate::palette::fuzzy(&filter, &r.name));
        }
        let clone = clone_name(&filter);
        if (valid_name(&filter) || clone.is_some()) && !self.repos.iter().any(|r| r.name == filter) {
            let on = l.repo.is_none() && !matches!(l.place, Place::At(_));
            list = list.child(
                div()
                    .id("ln-newproj")
                    .flex_none()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.16) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.launch.repo = None;
                        this.launch.place = Place::Main;
                        this.launch.worktrees.clear();
                        cx.notify();
                    }))
                    .child(icon("plus", 13., STEEL))
                    .child(div().min_w_0().truncate().text_size(px(11.5)).text_color(rgb(FG)).child(match &clone {
                        Some(c) => format!("clone into ~/work/{c}"),
                        None => format!("new project ~/work/{filter}"),
                    })),
            );
        }
        for (i, r) in shown.into_iter().take(200) {
            let on = l.repo == Some(i);
            list = list.child(
                div()
                    .id(ElementId::Name(format!("ln-r{i}").into()))
                    .flex_none()
                    .h(px(34.))
                    .px(px(8.))
                    .flex()
                    .flex_col()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.16) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.launch.repo = Some(i);
                        if !matches!(this.launch.place, Place::NewWorktree) {
                            this.launch.place = Place::Main;
                        }
                        this.ask_worktrees();
                        cx.notify();
                    }))
                    .child(div().truncate().text_size(px(11.5)).text_color(rgb(if on { FG } else { MUTED })).child(r.name.clone()))
                    .child(div().truncate().text_size(px(9.5)).text_color(rgb(FAINT)).child(format!("{}  ·  {}", r.branch, r.path.replace("/home/herd", "~")))),
            );
        }
        let left = div().w(px(260.)).flex_none().flex().flex_col().gap(px(8.)).p(px(12.)).border_r_1().border_color(rgb(LINE)).child(label("PROJECT")).child(field().child(Input::new(&l.filter).appearance(false))).child(list);

        // ── where
        let mut places = div().flex().flex_wrap().gap(px(6.));
        let main_label = match l.repo.and_then(|i| self.repos.get(i)) {
            Some(r) => format!("main folder · {}", r.branch),
            None => "project folder".into(),
        };
        places = places.child(chip("ln-main".into(), main_label, l.place == Place::Main).on_click(cx.listener(|this, _, _, cx| {
            this.launch.place = Place::Main;
            cx.notify();
        })));
        places = places.child(chip("ln-newwt".into(), "+ new worktree".into(), l.place == Place::NewWorktree).on_click(cx.listener(|this, _, _, cx| {
            this.launch.place = Place::NewWorktree;
            cx.notify();
        })));
        let mut ats: Vec<(String, String)> = l.worktrees.iter().map(|(p, b)| (p.clone(), b.clone())).collect();
        if let Place::At(p) = &l.place {
            if !ats.iter().any(|w| &w.0 == p) {
                ats.insert(0, (p.clone(), "this pane's folder".into()));
            }
        }
        for (i, (p, b)) in ats.into_iter().enumerate() {
            let on = l.place == Place::At(p.clone());
            let short = p.rsplit('/').next().unwrap_or(&p).to_string();
            places = places.child(chip(format!("ln-wt{i}"), format!("{short} · {b}"), on).on_click(cx.listener(move |this, _, _, cx| {
                this.launch.place = Place::At(p.clone());
                cx.notify();
            })));
        }
        let mut right = div().flex_1().min_w_0().flex().flex_col().gap(px(10.)).p(px(14.)).child(label("WHERE")).child(places);
        if l.place == Place::NewWorktree {
            right = right.child(div().flex().items_center().gap(px(8.)).child(field().w(px(260.)).child(Input::new(&l.wt_name).appearance(false))).child(div().text_size(px(10.)).text_color(rgb(FAINT)).child("branch bramble/<name>, in ~/work/.wt")));
        }

        // ── who
        let team = matches!(l.who, Who::Team(..));
        let mut who = div().flex().flex_wrap().gap(px(6.));
        for (i, k) in [Some(AgentKind::Claude), Some(AgentKind::Agy), None].into_iter().enumerate() {
            let on = matches!(l.who, Who::Solo(x) if x == k);
            who = who.child(chip(format!("ln-solo{i}"), kind_name(k).into(), on).on_click(cx.listener(move |this, _, _, cx| {
                this.launch.who = Who::Solo(k);
                cx.notify();
            })));
        }
        who = who.child(div().w(px(1.)).h(px(20.)).mx(px(4.)).bg(rgb(LINE))).child(chip("ln-team".into(), "team: lead + workers".into(), team).on_click(cx.listener(|this, _, _, cx| {
            if !matches!(this.launch.who, Who::Team(..)) {
                this.launch.who = Who::Team(AgentKind::Claude, vec![Some(AgentKind::Claude)]);
            }
            cx.notify();
        })));
        right = right.child(label("WHO")).child(who);
        match &l.who {
            Who::Solo(Some(AgentKind::Claude)) => {
                let mut models = div().flex().gap(px(6.)).items_center().child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("model"));
                for (i, m) in MODELS.iter().enumerate() {
                    models = models.child(chip(format!("ln-m{i}"), m.to_string(), l.model == i).on_click(cx.listener(move |this, _, _, cx| {
                        this.launch.model = i;
                        cx.notify();
                    })));
                }
                right = right.child(models);
            }
            Who::Team(lead, workers) => {
                let lead = *lead;
                let mut row = div().flex().flex_wrap().items_center().gap(px(6.)).child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("lead"));
                for (i, k) in [AgentKind::Claude, AgentKind::Agy].into_iter().enumerate() {
                    row = row.child(chip(format!("ln-lead{i}"), kind_name(Some(k)).into(), lead == k).on_click(cx.listener(move |this, _, _, cx| {
                        if let Who::Team(l, _) = &mut this.launch.who {
                            *l = k;
                        }
                        cx.notify();
                    })));
                }
                row = row.child(div().ml(px(8.)).text_size(px(10.5)).text_color(rgb(FAINT)).child("workers"));
                for (i, w) in workers.iter().enumerate() {
                    row = row.child(
                        chip(format!("ln-w{i}"), format!("w{} {}", i + 1, kind_name(*w)), true)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                // click cycles claude -> agy -> shell
                                if let Who::Team(_, ws) = &mut this.launch.who {
                                    ws[i] = match ws[i] {
                                        Some(AgentKind::Claude) => Some(AgentKind::Agy),
                                        Some(AgentKind::Agy) => None,
                                        None => Some(AgentKind::Claude),
                                    };
                                }
                                cx.notify();
                            }))
                            .child(div().id(ElementId::Name(format!("ln-wx{i}").into())).child(icon("x", 10., MUTED)).on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Who::Team(_, ws) = &mut this.launch.who {
                                    ws.remove(i);
                                }
                                cx.notify();
                            }))),
                    );
                }
                if workers.len() < 8 {
                    row = row.child(chip("ln-wadd".into(), "+ worker".into(), false).on_click(cx.listener(|this, _, _, cx| {
                        if let Who::Team(_, ws) = &mut this.launch.who {
                            ws.push(Some(AgentKind::Claude));
                        }
                        cx.notify();
                    })));
                }
                let mut models = div().flex().gap(px(6.)).items_center().child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("model for every agent"));
                for (i, m) in MODELS.iter().enumerate() {
                    models = models.child(chip(format!("ln-tm{i}"), m.to_string(), l.model == i).on_click(cx.listener(move |this, _, _, cx| {
                        this.launch.model = i;
                        cx.notify();
                    })));
                }
                let iso = l.isolate;
                row = row.child(div().ml(px(8.)).child(chip("ln-iso".into(), "own worktree per worker".into(), iso).on_click(cx.listener(|this, _, _, cx| {
                    this.launch.isolate = !this.launch.isolate;
                    cx.notify();
                }))));
                right = right.child(row).child(models).child(div().text_size(px(9.5)).text_color(rgb(FAINT)).child("click a worker to switch claude / agy / shell. the lead is told who its workers are."));
            }
            _ => {}
        }
        if !matches!(l.who, Who::Solo(None)) {
            right = right.child(label("FIRST MESSAGE")).child(div().h(px(84.)).px(px(8.)).py(px(5.)).rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.5)).child(Textarea::new(&l.prompt).appearance(false).h_full()));
        }
        let summary = match self.plan(cx) {
            Ok((prep, known, p)) => {
                let what = match &p.who {
                    Who::Solo(k) => kind_name(*k).to_string(),
                    Who::Team(lead, w) => format!("{} lead + {} worker{}", kind_name(Some(*lead)), w.len(), if w.len() == 1 { "" } else { "s" }),
                };
                let at = known.map(|k| k.replace("/home/herd", "~")).unwrap_or_else(|| if prep.is_some() { "a new folder".into() } else { String::new() });
                Ok(format!("start {what} in {at}{}", if l.split.is_some() { ", beside the pane" } else { "" }))
            }
            Err(e) => Err(e),
        };
        let go_ok = summary.is_ok();
        right = right.child(div().flex_1()).children(l.error.clone().map(|e| div().text_size(px(10.5)).text_color(rgb(RED)).child(e))).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().truncate().text_size(px(10.5)).text_color(rgb(if go_ok { MUTED } else { FAINT })).child(summary.unwrap_or_else(|e| e)))
                .child(keycap("ln-cancel", "cancel".into(), Some("esc".into()), false, false).on_click(cx.listener(|this, _, window, cx| {
                    this.close_launcher(window, cx);
                    cx.notify();
                })))
                .child(keycap("ln-go", "start".into(), None, true, false).on_click(cx.listener(|this, _, window, cx| {
                    this.launch_go(window, cx);
                    cx.notify();
                }))),
        );

        // ── already running, when splitting a pane
        let mut existing = None;
        if let Some(pane) = l.split {
            let shown: Vec<&String> = self.tmux_att.iter().filter(|(_, id)| self.panes.contains(id)).map(|(n, _)| n).collect();
            let mut row = div().flex().flex_wrap().gap(px(6.));
            let mut any = false;
            for (i, t) in self.tmux.iter().filter(|t| !shown.contains(&&t.name)).enumerate().take(30) {
                any = true;
                let name = t.name.clone();
                let kind = if t.agent.is_some() { "agent" } else { "shell" };
                row = row.child(chip(format!("ln-ex{i}"), format!("{} · {kind}", crate::side::pretty(t)), false).on_click(cx.listener(move |this, _, window, cx| {
                    this.split_after = Some((pane, 1));
                    this.open_tmux(&name);
                    this.close_launcher(window, cx);
                    cx.notify();
                })));
            }
            if !any {
                row = row.child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("everything running is already on screen"));
            }
            existing = Some(div().flex_none().p(px(14.)).flex().flex_col().gap(px(8.)).border_b_1().border_color(rgb(LINE)).child(label("OPEN BESIDE THIS PANE")).child(row));
        }

        let w = (self.win_w - 40.0).min(900.0);
        let h = (self.win_h - TOPBAR - 110.0).min(600.0);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .bg(alpha(0x000000, 0.45))
            .font_family(UI)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_launcher(window, cx);
                cx.notify();
            }))
            .child(
                div()
                    .mt(px(TOPBAR + 30.0))
                    .w(px(w))
                    .h(px(h))
                    .flex()
                    .flex_col()
                    .rounded(px(12.))
                    .overflow_hidden()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(alpha(ACCENT, 0.35))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .children(existing)
                    .child(div().flex_1().min_h_0().flex().child(left).child(right))
                    .with_animation(crate::fx::id("launch", self.anim_gen), crate::fx::ms(300, crate::fx::out_back), |el, e| el.opacity(e.clamp(0.0, 1.0)).mt(px(TOPBAR + 30.0 + (1.0 - e) * 34.0))),
            )
    }
}

impl Brambler {
    /// Where a newly opened pane goes: after the split pane, else at the end.
    pub(crate) fn place_pane(&mut self, id: SessionId) {
        match self.split_after {
            Some((after, left)) if left > 0 => match self.panes.iter().position(|p| *p == after) {
                Some(i) => {
                    self.panes.insert(i + 1, id);
                    self.split_after = (left > 1).then_some((id, left - 1));
                }
                None => {
                    self.panes.push(id);
                    self.split_after = None;
                }
            },
            _ => self.panes.push(id),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_worktrees, slug, valid_name};

    #[test]
    fn names_and_worktrees() {
        assert!(valid_name("fix-login_2.0"));
        assert!(!valid_name("-x") && !valid_name("a b") && !valid_name("") && !valid_name("a;rm"));
        assert_eq!(slug("/home/herd/work/.wt/swan/black swan"), "home-herd-work-.wt-swan-black-swan");
        assert_eq!(slug("..."), "work");
        assert_eq!(super::clone_name("https://github.com/a/orca.git"), Some("orca".into()));
        assert_eq!(super::clone_name("git@github.com:a/b"), Some("b".into()));
        assert_eq!(super::clone_name("orca"), None);
        let t = "worktree /w/r\nHEAD 1\nbranch refs/heads/main\n\nworktree /w/.wt/r/x\nHEAD 2\nbranch refs/heads/bramble/x\n\nworktree /w/d\nHEAD 3\ndetached\n";
        assert_eq!(parse_worktrees(t), vec![("/w/r".into(), "main".into()), ("/w/.wt/r/x".into(), "bramble/x".into()), ("/w/d".into(), "detached".into())]);
    }
}
