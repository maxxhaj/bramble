//! Low-level control of the VM: processes, systemd units, files.
//! The server enforces the safety rules; this side only confirms and shows
//! what the server said, including every refusal.

use bramble_proto::{ClientMsg, DirEntry, EntryKind, Proc, Sig, Unit, UnitOp, UnitScope};
use gpui_kit::component::input::{Editor, EditorState};
use gpui_kit::*;

use crate::view::{STEEL, alpha, hs, keycap, small_caps, th, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::Brambler;

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    Work,
    Git,
    Web,
    Logs,
    Client,
    Prs,
    Procs,
    Units,
    Files,
}

#[derive(Clone, Copy, PartialEq)]
pub enum SortBy {
    Cpu,
    Mem,
    Pid,
    Name,
}

pub enum Pending {
    Signal { pid: u32, sig: Sig, force: bool },
    Unit { unit: String, scope: UnitScope, op: UnitOp },
}

pub struct Confirm {
    pub text: String,
    pub danger: bool,
    pub action: Pending,
}

pub struct OpenFile {
    pub path: String,
    pub text: String,
    pub size: u64,
    pub mtime: i64,
    pub truncated: bool,
    pub binary: bool,
}

#[derive(Default)]
pub struct Sys {
    /// A file and line to scroll to (and mark) once it has loaded: from a compiler error in a terminal.
    pub goto: Option<(String, u32)>,
    pub view_scroll: ScrollHandle,
    /// The open project or worktree: Files shows it as a tree, quick open and search stay inside it.
    pub root: Option<String>,
    pub tree: std::collections::HashMap<String, Vec<DirEntry>>,
    pub open: std::collections::HashSet<String>,
    /// Files opened in the editor this session, in the order you opened them (tabs).
    pub tabs: Vec<String>,
    pub procs: Vec<Proc>,
    pub sort: Option<SortBy>,
    pub filter: String,
    pub filtering: bool,
    pub proc_sel: Option<u32>,
    pub units: Vec<Unit>,
    pub unit_sel: Option<(String, bool)>, // (name, is_system)
    pub journal: Option<(String, Vec<String>)>,
    pub dir: Option<(String, Vec<DirEntry>)>,
    pub file_sel: usize,
    pub file: Option<OpenFile>,
    pub editor: Option<Entity<EditorState>>,
    pub diag_count: usize,
    pub list_scroll: ScrollHandle,
}

/// tree-sitter language name from a path's extension (plain text when unknown).
fn lang_for(path: &str) -> &'static str {
    match path.rsplit('.').next().unwrap_or("") {
        "rs" => "rust",
        "py" => "python",
        "js" | "mjs" | "cjs" | "jsx" => "javascript",
        "ts" | "tsx" => "typescript",
        "json" => "json",
        "toml" => "toml",
        "yml" | "yaml" => "yaml",
        "md" => "markdown",
        "sh" | "bash" | "zsh" => "bash",
        "go" => "go",
        "c" | "h" => "c",
        "cc" | "cpp" | "hpp" | "cxx" => "cpp",
        "html" | "htm" => "html",
        "css" => "css",
        _ => "text",
    }
}

fn size(b: u64) -> String {
    match b {
        b if b >= 1 << 30 => format!("{:.1}G", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{:.1}M", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{:.0}K", b as f64 / 1024.0),
        b => format!("{b}B"),
    }
}

fn age(t: i64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    let d = (now - t).max(0);
    match d {
        d if d < 60 => format!("{d}s"),
        d if d < 3600 => format!("{}m", d / 60),
        d if d < 86400 => format!("{}h", d / 3600),
        d => format!("{}d", d / 86400),
    }
}

fn scope_of(sys: bool) -> UnitScope {
    if sys { UnitScope::System } else { UnitScope::User }
}

pub(crate) fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('/') { format!("{dir}{name}") } else { format!("{dir}/{name}") }
}

pub(crate) fn parent(dir: &str) -> String {
    match dir.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/".into(),
        Some((p, _)) => p.into(),
    }
}

impl Brambler {
    pub(crate) fn set_mode(&mut self, m: Mode) {
        if self.mode == Mode::Logs && m != Mode::Logs {
            self.logs_stop();
        }
        if self.mode == m {
            return;
        }
        self.mode = m;
        self.confirm = None;
        self.sys.filtering = false;
        self.sys.list_scroll = ScrollHandle::new();
        self.watch();
        if m == Mode::Git {
            self.git_refresh();
        }
        if m == Mode::Web {
            self.list_artifacts();
            self.web.fresh = 0;
        }
        if m == Mode::Files && self.sys.root.is_none() {
            let last = self.recent.iter().find(|(k, _)| *k == 'w').map(|(_, n)| n.clone());
            match last.or_else(|| self.repos.get(self.repo_pick).map(|r| r.path.clone())) {
                Some(r) => self.open_workspace(r, false),
                None if self.sys.dir.is_none() => self.send(ClientMsg::ListDir { path: "~".into() }),
                None => {}
            }
        }
    }

    /// Ask the server only for the live lists on screen.
    pub(crate) fn watch(&self) {
        self.send(ClientMsg::Watch { procs: true, units: self.mode == Mode::Units });
    }

    pub(crate) fn shown_procs(&self) -> Vec<&Proc> {
        let f = self.sys.filter.to_lowercase();
        let mut v: Vec<&Proc> = self.sys.procs.iter().filter(|p| f.is_empty() || p.command.to_lowercase().contains(&f) || p.user.contains(&f) || p.pid.to_string() == f).collect();
        match self.sys.sort.unwrap_or(SortBy::Cpu) {
            SortBy::Cpu => v.sort_by(|a, b| b.cpu.partial_cmp(&a.cpu).unwrap_or(std::cmp::Ordering::Equal).then(b.mem.cmp(&a.mem))),
            SortBy::Mem => v.sort_by(|a, b| b.mem.cmp(&a.mem)),
            SortBy::Pid => v.sort_by_key(|p| p.pid),
            SortBy::Name => v.sort_by(|a, b| a.command.cmp(&b.command)),
        }
        v
    }

    fn shown_units(&self) -> Vec<&Unit> {
        let f = self.sys.filter.to_lowercase();
        let mut v: Vec<&Unit> = self.sys.units.iter().filter(|u| f.is_empty() || u.name.to_lowercase().contains(&f) || u.description.to_lowercase().contains(&f)).collect();
        // failed first, then user units (controllable), then the rest
        v.sort_by_key(|u| (u.active != "failed", u.scope == UnitScope::System, u.active != "active", u.name.clone()));
        v
    }

    fn move_sel(&mut self, down: bool, page: bool) {
        let step = if page { 20 } else { 1 };
        let mv = |cur: Option<usize>, n: usize| -> Option<usize> {
            if n == 0 {
                return None;
            }
            Some(match (cur, down) {
                (None, _) => 0,
                (Some(i), true) => (i + step).min(n - 1),
                (Some(i), false) => i.saturating_sub(step),
            })
        };
        match self.mode {
            Mode::Procs => {
                let v = self.shown_procs();
                let cur = self.sys.proc_sel.and_then(|p| v.iter().position(|x| x.pid == p));
                if let Some(i) = mv(cur, v.len()) {
                    self.sys.proc_sel = Some(v[i].pid);
                    self.sys.list_scroll.scroll_to_item(i);
                }
            }
            Mode::Units => {
                let v = self.shown_units();
                let cur = self.sys.unit_sel.as_ref().and_then(|(n, s)| v.iter().position(|u| &u.name == n && (u.scope == UnitScope::System) == *s));
                if let Some(i) = mv(cur, v.len()) {
                    let u = v[i];
                    self.sys.unit_sel = Some((u.name.clone(), u.scope == UnitScope::System));
                    self.sys.list_scroll.scroll_to_item(i);
                    self.load_journal();
                }
            }
            Mode::Files => {
                let n = if self.sys.root.is_some() { self.tree_rows().len() } else { self.sys.dir.as_ref().map_or(0, |d| d.1.len() + 1) }; // +1 for ".."
                if let Some(i) = mv(Some(self.sys.file_sel).filter(|_| n > 0), n) {
                    self.sys.file_sel = i;
                    self.sys.list_scroll.scroll_to_item(i);
                }
            }
            Mode::Work | Mode::Git | Mode::Web | Mode::Logs | Mode::Client | Mode::Prs => {}
        }
    }

    fn load_journal(&mut self) {
        if let Some((name, sys)) = self.sys.unit_sel.clone() {
            self.sys.journal = Some((name.clone(), Vec::new()));
            self.send(ClientMsg::GetJournal { unit: name, scope: scope_of(sys), lines: 300 });
        }
    }

    fn ask_signal(&mut self, sig: Sig) {
        let Some(pid) = self.sys.proc_sel else { return };
        let Some(p) = self.sys.procs.iter().find(|p| p.pid == pid) else { return };
        if p.locked {
            self.say(true, format!("pid {pid} is not yours to signal (root, another user, pid 1 or brambled)."));
            return;
        }
        let name: String = p.command.split_whitespace().next().unwrap_or("").rsplit('/').next().unwrap_or("").chars().take(40).collect();
        let what = match sig {
            Sig::Kill => "KILL",
            _ => "TERM",
        };
        self.confirm = Some(if p.protected {
            Confirm { text: format!("{what} {pid} {name}: this is protected and can cut your access to the VM. Press shift+Y to do it anyway."), danger: true, action: Pending::Signal { pid, sig, force: true } }
        } else {
            Confirm { text: format!("{what} {pid} {name}?"), danger: sig == Sig::Kill, action: Pending::Signal { pid, sig, force: false } }
        });
    }

    fn ask_unit(&mut self, op: UnitOp) {
        let Some((name, sys)) = self.sys.unit_sel.clone() else { return };
        let ctl = self.sys.units.iter().any(|u| u.name == name && (u.scope == UnitScope::System) == sys && u.controllable);
        if !ctl {
            self.say(true, format!("{name} is a system unit: read-only from bramble."));
            return;
        }
        let verb = match op {
            UnitOp::Start => "Start",
            UnitOp::Stop => "Stop",
            UnitOp::Restart => "Restart",
        };
        self.confirm = Some(Confirm { text: format!("{verb} {name}?"), danger: op != UnitOp::Start, action: Pending::Unit { unit: name, scope: scope_of(sys), op } });
    }

    fn run_confirm(&mut self, forced_key: bool) {
        let Some(c) = self.confirm.take() else { return };
        match c.action {
            Pending::Signal { pid, sig, force } => {
                if force && !forced_key {
                    self.confirm = Some(Confirm { action: Pending::Signal { pid, sig, force }, ..c });
                    return;
                }
                self.send(ClientMsg::Signal { pid, signal: sig, force });
            }
            Pending::Unit { unit, scope, op } => self.send(ClientMsg::UnitAction { unit, scope, action: op }),
        }
        self.say(false, "sent...".into());
    }

    /// The tree as rows: (path, name, kind, depth), folders you opened expanded in place.
    pub(crate) fn tree_rows(&self) -> Vec<(String, String, EntryKind, usize)> {
        fn walk(s: &Sys, dir: &str, depth: usize, out: &mut Vec<(String, String, EntryKind, usize)>) {
            for e in s.tree.get(dir).into_iter().flatten().filter(|e| e.name != ".git") {
                let p = join(dir, &e.name);
                out.push((p.clone(), e.name.clone(), e.kind, depth));
                if matches!(e.kind, EntryKind::Dir) && s.open.contains(&p) {
                    walk(s, &p, depth + 1, out);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(r) = &self.sys.root {
            walk(&self.sys, r, 0, &mut out);
        }
        out
    }

    /// Open a project or worktree as the workspace: tree, quick open, search and git follow it.
    pub(crate) fn open_workspace(&mut self, root: String, to_files: bool) {
        if let Some(i) = self.repos.iter().position(|r| r.path == root) {
            self.repo_pick = i;
        }
        if self.sys.root.as_deref() != Some(root.as_str()) {
            self.sys.root = Some(root.clone());
            self.sys.open.clear();
            self.sys.file_sel = 0;
            self.remember('w', &root);
        }
        self.sys.open.insert(root.clone());
        self.send(ClientMsg::ListDir { path: root });
        if to_files {
            self.set_mode(Mode::Files);
        }
    }

    /// Show where a file is: open every folder above it (inside the workspace) and read it.
    pub(crate) fn reveal(&mut self, path: &str) {
        let Some(root) = self.sys.root.clone() else { return };
        if !path.starts_with(&root) {
            return;
        }
        let mut dir = parent(path);
        let mut chain = vec![];
        while dir.len() > root.len() && dir.starts_with(&root) {
            chain.push(dir.clone());
            dir = parent(&dir);
        }
        for d in chain {
            if self.sys.open.insert(d.clone()) && !self.sys.tree.contains_key(&d) {
                self.send(ClientMsg::ListDir { path: d });
            }
        }
    }

    fn toggle_dir(&mut self, p: String) {
        if !self.sys.open.remove(&p) {
            self.sys.open.insert(p.clone());
            if !self.sys.tree.contains_key(&p) {
                self.send(ClientMsg::ListDir { path: p });
            }
        }
    }

    /// A file the artifact server (:8421) already serves (html, markdown, pdf, images): show it as a page, where it
    /// scrolls and selects properly, instead of as lines of text.
    fn artifact_for(&self, path: &str) -> Option<(u16, String)> {
        let (base, items) = self.web.files.as_ref()?;
        let rel = path.strip_prefix("/home/herd/work/").or_else(|| path.split_once("/work/").map(|x| x.1))?;
        items.iter().find(|a| a.rel == rel && a.kind != "notebook")?;
        crate::web::artifact_target(base, rel)
    }

    fn open_entry(&mut self) {
        if self.sys.root.is_some() {
            if let Some((p, _, kind, _)) = self.tree_rows().get(self.sys.file_sel).cloned() {
                match kind {
                    EntryKind::Dir | EntryKind::Link => self.toggle_dir(p),
                    _ => {
                        if let Some(target) = self.artifact_for(&p) {
                            self.web.jump = Some(target);
                            return;
                        }
                        self.drop_editor();
                        self.send(ClientMsg::ReadFile { path: p, max: 2 << 20 });
                    }
                }
            }
            return;
        }
        let Some((path, entries)) = self.sys.dir.clone() else { return };
        if self.sys.file_sel == 0 {
            self.go_dir(parent(&path));
            return;
        }
        let Some(e) = entries.get(self.sys.file_sel - 1) else { return };
        let p = join(&path, &e.name);
        match e.kind {
            EntryKind::Dir | EntryKind::Link => self.go_dir(p),
            _ => {
                self.drop_editor();
                self.send(ClientMsg::ReadFile { path: p, max: 2 << 20 });
            }
        }
    }

    /// Switch to another open tab; unsaved edits stay put until you save or cancel.
    pub(crate) fn goto_tab(&mut self, path: String, cx: &mut Context<Self>) {
        let dirty = match (&self.sys.editor, &self.sys.file) {
            (Some(ed), Some(f)) => ed.read(cx).value().as_ref() != f.text.as_str(),
            _ => false,
        };
        if dirty {
            self.say(true, "Unsaved changes: save (cmd+S) or cancel (esc) first.".into());
            return;
        }
        self.drop_editor();
        self.send(ClientMsg::ReadFile { path, max: 2 << 20 });
    }

    pub(crate) fn close_tab(&mut self, path: &str, cx: &mut Context<Self>) {
        let i = self.sys.tabs.iter().position(|p| p == path);
        let active = self.sys.file.as_ref().map_or(false, |f| f.path == path);
        if active && self.sys.editor.is_some() && !self.sys.editor.as_ref().map_or(true, |ed| self.sys.file.as_ref().map_or(true, |f| ed.read(cx).value().as_ref() == f.text.as_str())) {
            self.say(true, "Unsaved changes: save (cmd+S) or cancel (esc) first.".into());
            return;
        }
        if let Some(i) = i {
            self.sys.tabs.remove(i);
            if active {
                self.drop_editor();
                match self.sys.tabs.get(i.saturating_sub(1)).or(self.sys.tabs.first()).cloned() {
                    Some(next) => self.send(ClientMsg::ReadFile { path: next, max: 2 << 20 }),
                    None => self.sys.file = None,
                }
            }
        }
    }

    fn tab_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        if self.sys.tabs.is_empty() {
            return None;
        }
        let cur = self.sys.file.as_ref().map(|f| f.path.clone());
        let mut row = div().flex_none().h(px(38.)).px(px(10.)).flex().items_center().gap(px(6.)).border_b_1().border_color(rgb(LINE)).overflow_hidden();
        for (k, p) in self.sys.tabs.iter().enumerate() {
            let on = cur.as_deref() == Some(p.as_str());
            let name = p.rsplit('/').next().unwrap_or(p).to_string();
            let (go, shut) = (p.clone(), p.clone());
            row = row.child(
                div()
                    .id(ElementId::Name(format!("tab{k}").into()))
                    .h(px(28.))
                    .pl(px(12.))
                    .pr(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .flex_none()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(alpha(ACCENT, if on { 0.16 } else { 0.0 }))
                    .hover(|d| d.bg(alpha(ACCENT, 0.1)))
                    .text_size(px(12.))
                    .text_color(rgb(if on { FG } else { MUTED }))
                    .child(name)
                    .child(
                        div()
                            .id(ElementId::Name(format!("tabx{k}").into()))
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(|d| d.bg(alpha(ACCENT, 0.25)))
                            .child(crate::view::icon("close", 11., FAINT))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.close_tab(&shut, cx);
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.goto_tab(go.clone(), cx);
                        cx.notify();
                    })),
            );
        }
        Some(row)
    }

    /// Open a file (from search) in the Files screen.
    pub(crate) fn show_file(&mut self, path: String) {
        self.set_mode(Mode::Files);
        self.drop_editor();
        if self.sys.root.as_ref().map_or(false, |r| path.starts_with(r.as_str())) {
            self.reveal(&path);
        } else {
            self.go_dir(parent(&path));
        }
        self.send(ClientMsg::ReadFile { path, max: 2 << 20 });
    }

    fn go_dir(&mut self, p: String) {
        self.sys.file_sel = 0;
        self.send(ClientMsg::ListDir { path: p });
    }

    pub(crate) fn start_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(f) = &self.sys.file else { return };
        if f.binary || f.truncated {
            self.say(true, "this file is binary or too big to edit here; open it in a shell.".into());
            return;
        }
        let text = f.text.clone();
        let (lang, path) = (lang_for(&f.path), f.path.clone());
        let st = cx.new(|cx| EditorState::new(window, cx).language(lang).line_number(true));
        st.update(cx, |s, cx| s.set_value(text.clone(), window, cx));
        st.update(cx, |s, cx| s.focus(window, cx));
        self.drop_editor();
        self.sys.editor = Some(st.clone());
        self.start_lsp(&st, &path, &text, window, cx);
    }

    /// Leaving the editor also stops its language server.
    pub(crate) fn drop_editor(&mut self) {
        self.sys.editor = None;
        if let Some(c) = self.lsp.take() {
            c.stop();
        }
    }

    fn start_lsp(&mut self, st: &Entity<EditorState>, path: &str, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::component::input::InputEvent;
        let Some((server, _)) = crate::lsp::server_for(path) else { return };
        let root = self.repos.iter().filter(|r| path.starts_with(&r.path)).max_by_key(|r| r.path.len()).map(|r| r.path.clone()).unwrap_or_else(|| parent(path));
        self.lsp_n += 1;
        let c = crate::lsp::Client::start(self.net.clone(), self.lsp_n, &root, server, path, crate::lsp::server_for(path).unwrap().1, text);
        let p = std::rc::Rc::new(crate::lsp::Provider(c.clone()));
        st.update(cx, |e, _| {
            let l = e.lsp_mut();
            l.completion_provider = Some(p.clone());
            l.hover_provider = Some(p.clone());
            l.definition_provider = Some(p);
        });
        cx.subscribe_in(st, window, |this: &mut Self, ed, ev: &InputEvent, _, cx| {
            if matches!(ev, InputEvent::Change) {
                if let Some(c) = &this.lsp {
                    c.changed(&ed.read(cx).value());
                }
            }
        })
        .detach();
        self.lsp = Some(c);
        self.say(false, format!("starting {server}..."));
    }

    /// Server output for the open file: answers resolve requests, diagnostics go to the editor.
    pub(crate) fn on_lsp_out(&mut self, id: u32, data: &[u8], cx: &mut Context<Self>) {
        let Some(c) = self.lsp.as_ref().filter(|c| c.id() == id) else { return };
        if !c.on_out(data) {
            return;
        }
        let (Some(ed), d) = (self.sys.editor.clone(), c.diagnostics()) else { return };
        self.sys.diag_count = d.len();
        if std::env::var("BRAMBLER_LOG").is_ok() {
            eprintln!("[lsp] {} diagnostics: {:?}", d.len(), d.iter().take(3).map(|x| (&x.message, x.range.start.line)).collect::<Vec<_>>());
        }
        ed.update(cx, |e, cx| {
            let t = e.text().clone();
            if let Some(set) = e.diagnostics_mut() {
                set.reset(&t);
                set.extend(d);
            }
            cx.notify();
        });
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let (Some(ed), Some(f)) = (&self.sys.editor, &self.sys.file) else { return };
        let data = ed.read(cx).value().to_string().into_bytes();
        self.send(ClientMsg::WriteFile { path: f.path.clone(), data, expect_mtime: Some(f.mtime) });
        self.say(false, format!("saving {}...", f.path));
    }

    /// Keys for the system modes. Returns false when the key isn't ours.
    pub(crate) fn sys_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        let key = k.key.as_str();
        // Git and Preview are typed into: only escape belongs to the screen
        if matches!(self.mode, Mode::Git | Mode::Web | Mode::Logs | Mode::Client | Mode::Prs) {
            if key == "escape" {
                self.set_mode(Mode::Work);
                return true;
            }
            return false;
        }
        if let Some(c) = &self.confirm {
            let forced = c.danger && matches!(c.action, Pending::Signal { force: true, .. });
            match (key, m.shift) {
                ("y", true) => self.run_confirm(true),
                ("y", false) if !forced => self.run_confirm(false),
                ("enter", _) if !forced => self.run_confirm(false),
                _ => self.confirm = None,
            }
            return true;
        }
        if self.sys.editor.is_some() {
            match (key, m.platform) {
                ("s", true) => self.save(cx),
                ("escape", _) => {
                    self.drop_editor();
                    self.focus.clone().focus(window, cx);
                }
                _ => return false, // the editor has it
            }
            return true;
        }
        if self.sys.filtering {
            match key {
                "escape" => {
                    self.sys.filtering = false;
                    self.sys.filter.clear();
                }
                "enter" => self.sys.filtering = false,
                "backspace" => {
                    self.sys.filter.pop();
                }
                _ => match k.key_char.as_deref() {
                    Some(c) if !m.platform && !m.control => self.sys.filter.push_str(c),
                    _ => return false,
                },
            }
            return true;
        }
        if m.platform {
            return match (self.mode, key) {
                (Mode::Files, "e") => {
                    self.start_edit(window, cx);
                    true
                }
                _ => false,
            };
        }
        match (self.mode, key) {
            (_, "up") => self.move_sel(false, false),
            (_, "down") => self.move_sel(true, false),
            (_, "pageup") => self.move_sel(false, true),
            (_, "pagedown") => self.move_sel(true, true),
            (_, "/") => {
                self.sys.filtering = true;
                self.sys.filter.clear();
            }
            (_, "escape") if !self.sys.filter.is_empty() => self.sys.filter.clear(),
            (_, "escape") => self.set_mode(Mode::Work),
            (Mode::Procs, "k") if !m.shift => self.ask_signal(Sig::Term),
            (Mode::Procs, "k") => self.ask_signal(Sig::Kill),
            (Mode::Procs, "c") => self.sys.sort = Some(SortBy::Cpu),
            (Mode::Procs, "m") => self.sys.sort = Some(SortBy::Mem),
            (Mode::Procs, "p") => self.sys.sort = Some(SortBy::Pid),
            (Mode::Procs, "n") => self.sys.sort = Some(SortBy::Name),
            (Mode::Units, "s") => self.ask_unit(UnitOp::Start),
            (Mode::Units, "x") => self.ask_unit(UnitOp::Stop),
            (Mode::Units, "r") => self.ask_unit(UnitOp::Restart),
            (Mode::Units, "enter") | (Mode::Units, "j") => self.load_journal(),
            (Mode::Files, "enter") | (Mode::Files, "right") => self.open_entry(),
            (Mode::Files, "backspace") | (Mode::Files, "left") if self.sys.root.is_some() => {
                if let Some((p, _, EntryKind::Dir, _)) = self.tree_rows().get(self.sys.file_sel).cloned() {
                    self.sys.open.remove(&p);
                }
            }
            (Mode::Files, "backspace") | (Mode::Files, "left") => {
                if let Some((p, _)) = &self.sys.dir {
                    let p = parent(p);
                    self.go_dir(p);
                }
            }
            (Mode::Files, "e") => self.start_edit(window, cx),
            (Mode::Files, "~") => {
                self.sys.root = None;
                self.go_dir("~".into())
            }
            _ => return false,
        }
        true
    }

    // ───────────────────────── drawing ─────────────────────────

    fn toolbar(&self, left: Div, keys: &str) -> Div {
        div()
            .flex_none()
            .h(px(34.))
            .px(px(16.))
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(rgb(LINE))
            .font_family(UI)
            .text_size(px(11.5))
            .child(left)
            .child(div().text_color(rgb(FAINT)).text_size(px(11.5)).child(keys.to_string()))
    }

    fn filter_chip(&self) -> Div {
        let f = &self.sys.filter;
        if self.sys.filtering {
            div().px(px(6.)).h(px(20.)).flex().items_center().border_1().border_color(rgb(ACCENT)).text_color(rgb(FG)).child(format!("/{f}")).child(div().ml(px(1.)).w(px(2.)).h(px(13.)).bg(rgb(ACCENT)))
        } else if !f.is_empty() {
            div().px(px(6.)).h(px(20.)).flex().items_center().border_1().border_color(rgb(LINE)).text_color(rgb(FG)).child(format!("/{f}  esc clears"))
        } else {
            div().text_color(rgb(FAINT)).child("/ filter")
        }
    }

    pub(crate) fn procs_view(&self, cx: &mut Context<Self>) -> Div {
        let v = self.shown_procs();
        let sort = self.sys.sort.unwrap_or(SortBy::Cpu);
        let total_cpu: f32 = self.sys.procs.iter().map(|p| p.cpu).sum();
        let mine = self.sys.procs.iter().filter(|p| !p.locked).count();
        let mark = |s: SortBy, t: &str| -> Div {
            let on = s == sort;
            div().text_size(px(10.)).text_color(rgb(if on { ACCENT } else { FAINT })).child(if on { format!("{} v", t.to_uppercase()) } else { t.to_uppercase() })
        };
        let header = div()
            .flex_none()
            .flex()
            .items_center()
            .h(px(22.))
            .px(px(16.))
            .gap(px(10.))
            .border_b_1()
            .border_color(rgb(LINE))
            .font_family(UI)
            .child(mark(SortBy::Pid, "pid").w(px(56.)))
            .child(th(Some(72.), "user"))
            .child(mark(SortBy::Cpu, "cpu").w(px(84.)))
            .child(mark(SortBy::Mem, "mem").w(px(64.)))
            .child(th(Some(16.), "s"))
            .child(th(Some(44.), "age"))
            .child(mark(SortBy::Name, "command").flex_1());
        let mut rows = div().flex().flex_col();
        if self.sys.procs.is_empty() {
            rows = rows.child(div().px(px(16.)).py(px(10.)).text_color(rgb(FAINT)).child("waiting for the process list... (it refreshes every 2 s)"));
        } else if v.is_empty() {
            rows = rows.child(div().px(px(16.)).py(px(10.)).text_color(rgb(FAINT)).child(format!("no process matches \"{}\"", self.sys.filter)));
        }
        for p in &v {
            let pid = p.pid;
            let sel = self.sys.proc_sel == Some(pid);
            let cpu = p.cpu;
            let ccol = if cpu > 0.9 { RED } else if cpu > 0.3 { AMBER } else if cpu > 0.01 { FG } else { FAINT };
            let cmd = if p.command.is_empty() { "?".to_string() } else { p.command.clone() };
            let (exe, args) = if cmd.starts_with('[') { (cmd.clone(), String::new()) } else { match cmd.split_once(' ') {
                Some((a, b)) => (a.rsplit('/').next().unwrap_or(a).to_string(), b.to_string()),
                None => (cmd.rsplit('/').next().unwrap_or(&cmd).to_string(), String::new()),
            } };
            rows = rows.child(
                div()
                    .id(ElementId::Name(format!("p{pid}").into()))
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px(px(16.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .bg(if sel { alpha(ACCENT, 0.16) } else { alpha(BG, 0.0) })
                    .rounded(px(8.))
                    .hover(|d| d.bg(rgb(PANEL)))
                    .text_color(rgb(if p.locked { FAINT } else { FG }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sys.proc_sel = Some(pid);
                        cx.notify();
                    }))
                    .child(div().w(px(56.)).flex_none().child(pid.to_string()))
                    .child(div().w(px(72.)).flex_none().truncate().text_color(rgb(if p.locked { FAINT } else { MUTED })).child(p.user.clone()))
                    .child(
                        div()
                            .w(px(84.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(div().w(px(30.)).h(px(3.)).bg(rgb(LINE)).child(div().h_full().w(px(30. * cpu.clamp(0.0, 1.0))).bg(rgb(ccol))))
                            .child(div().text_color(rgb(ccol)).child(format!("{:.0}%", cpu * 100.0))),
                    )
                    .child(div().w(px(64.)).flex_none().text_color(rgb(MUTED)).child(size(p.mem)))
                    .child(div().w(px(16.)).flex_none().text_color(rgb(match p.state { 'R' => GREEN, 'D' | 'Z' => RED, 'T' => AMBER, _ => FAINT })).child(p.state.to_string()))
                    .child(div().w(px(44.)).flex_none().text_color(rgb(FAINT)).child(age(p.started_at)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .gap(px(8.))
                            .children(p.protected.then(|| crate::view::icon("shield", 12., AMBER)))
                            .child(div().flex_none().text_color(rgb(if p.locked { FAINT } else { 0xffffff })).child(exe))
                            .child(div().flex_1().truncate().text_color(rgb(FAINT)).child(args)),
                    ),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(UI)
            .text_size(px(12.5))
            .child(self.toolbar(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(small_caps("Processes", MUTED))
                    .child(div().text_color(rgb(FAINT)).child(format!("{} total · {} yours · {:.1} cores busy", self.sys.procs.len(), mine, total_cpu)))
                    .child(self.filter_chip()),
                "up/down select   k TERM   shift+K KILL   c m p n sort   shield = protected",
            ))
            .child(header)
            .child(div().id("procs").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.sys.list_scroll).child(rows))
    }

    pub(crate) fn units_view(&self, cx: &mut Context<Self>) -> Div {
        let v = self.shown_units();
        let mut rows = div().flex().flex_col();
        if self.sys.units.is_empty() {
            rows = rows.child(div().px(px(16.)).py(px(10.)).text_color(rgb(FAINT)).child("waiting for the unit list..."));
        }
        let mut last_sys: Option<bool> = None;
        for u in &v {
            let sys = u.scope == UnitScope::System;
            if last_sys != Some(sys) && u.active != "failed" {
                rows = rows.child(div().px(px(16.)).pt(px(10.)).pb(px(4.)).child(small_caps(if sys { "System · read-only" } else { "User" }, FAINT)));
                last_sys = Some(sys);
            }
            let name = u.name.clone();
            let sel = self.sys.unit_sel.as_ref() == Some(&(name.clone(), sys));
            let c = match u.active.as_str() {
                "active" => GREEN,
                "failed" => RED,
                "activating" | "deactivating" => AMBER,
                _ => FAINT,
            };
            rows = rows.child(
                div()
                    .id(ElementId::Name(format!("u{}{}", sys as u8, u.name).into()))
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px(px(16.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .bg(if sel { alpha(ACCENT, 0.16) } else { alpha(BG, 0.0) })
                    .rounded(px(8.))
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sys.unit_sel = Some((name.clone(), sys));
                        this.load_journal();
                        cx.notify();
                    }))
                    .child(crate::view::pip(8., c))
                    .child(div().w(px(220.)).flex_none().truncate().text_color(rgb(if sys { MUTED } else { FG })).child(u.name.clone()))
                    .child(div().w(px(150.)).flex_none().whitespace_nowrap().truncate().text_color(rgb(c)).child(format!("{} · {}", u.active, u.sub)))
                    .child(div().flex_1().truncate().text_color(rgb(FAINT)).child(u.description.clone())),
            );
        }
        let mut journal = div().flex().flex_col().px(px(16.)).py(px(10.)).font_family(MONO).text_size(px(11.5));
        match &self.sys.journal {
            None => journal = journal.child(div().text_color(rgb(FAINT)).child("select a unit to read its journal")),
            Some((_, l)) if l.is_empty() => journal = journal.child(div().text_color(rgb(FAINT)).child("loading...")),
            Some((_, lines)) => {
                for l in lines.iter().rev().take(300).rev() {
                    let c = if l.contains("error") || l.contains("Error") || l.contains("failed") || l.contains("Failed") { 0xff8a80 } else { MUTED };
                    journal = journal.child(div().whitespace_nowrap().text_color(rgb(c)).child(l.clone()));
                }
            }
        }
        let jt = self.sys.journal.as_ref().map(|(n, _)| n.clone()).unwrap_or_default();
        div()
            .size_full()
            .flex()
            .flex_col()
            .font_family(UI)
            .text_size(px(12.5))
            .child(self.toolbar(
                div()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .child(small_caps("Services", MUTED))
                    .child(div().text_color(rgb(FAINT)).child(format!("{} units · {} failed", self.sys.units.len(), self.sys.units.iter().filter(|u| u.active == "failed").count())))
                    .child(self.filter_chip()),
                "up/down select   s start   x stop   r restart   enter journal",
            ))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(div().id("units").w(px(620.)).flex_none().h_full().overflow_y_scroll().track_scroll(&self.sys.list_scroll).border_r_1().border_color(rgb(LINE)).pb(px(16.)).child(rows))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .flex()
                            .flex_col()
                            .child(div().flex_none().h(px(26.)).px(px(16.)).flex().items_center().border_b_1().border_color(rgb(LINE)).child(small_caps("Journal", FAINT)).child(div().ml(px(10.)).flex_1().min_w_0().truncate().text_color(rgb(MUTED)).child(jt)).children(self.sys.unit_sel.clone().map(|(name, system)| {
                                keycap("u-logs", "logs".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_logs(format!("{}:{name}", if system { "system" } else { "unit" }));
                                    cx.notify();
                                }))
                            })))
                            .child(div().id("journal").flex_1().min_h_0().overflow_scroll().child(journal)),
                    ),
            )
    }

    pub(crate) fn files_view(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (path, entries) = match &self.sys.dir {
            Some((p, e)) => (p.clone(), e.clone()),
            None => (String::new(), Vec::new()),
        };
        let mut list = div().flex().flex_col();
        let mut all: Vec<(String, EntryKind, u64, i64, u32)> = vec![("..".into(), EntryKind::Dir, 0, 0, 0)];
        all.extend(entries.iter().map(|e| (e.name.clone(), e.kind, e.size, e.mtime, e.mode)));
        if self.sys.dir.is_none() && self.sys.root.is_none() {
            list = list.child(div().px(px(16.)).py(px(10.)).text_color(rgb(FAINT)).child("listing ~ ..."));
        }
        let in_tree = self.sys.root.is_some();
        let searching = in_tree && self.fs.q.read(cx).value().trim().len() >= 2;
        if in_tree {
            list = list.child(self.fs_bar(cx));
        }
        if searching {
            list = list.child(self.fs_results(cx));
        }
        if let Some(root) = self.sys.root.clone().filter(|_| !searching) {
            let names: Vec<String> = self.sys.tree.get(&root).map(|v| v.iter().map(|e| e.name.clone()).collect()).unwrap_or_default();
            let mut env = div().flex().flex_col().gap(px(6.)).px(px(12.)).pt(px(10.)).pb(px(8.)).border_b_1().border_color(rgb(LINE));
            let r0 = root.clone();
            env = env.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(div().text_size(px(12.)).text_color(rgb(FG)).child(self.repos.iter().find(|r| r.path == root).map_or(crate::tools::short_path(&root), |r| format!("{}  ·  {}", r.name, r.branch))))
                    .child(keycap("env-term", "terminal".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                        this.shell_in(r0.clone(), None);
                        cx.notify();
                    }))),
            );
            for (ei, e) in bramble_logic::envs::detect(&names).into_iter().enumerate() {
                let mut row = div().flex().flex_wrap().items_center().gap(px(6.)).child(div().w(px(52.)).text_size(px(11.)).text_color(rgb(FAINT)).child(e.name));
                for (ti, (label, script)) in e.tasks.into_iter().enumerate() {
                    let r1 = root.clone();
                    row = row.child(keycap(ElementId::Name(format!("env-{ei}-{ti}").into()), label.into(), None, ti == 0, false).on_click(cx.listener(move |this, _, _, cx| {
                        this.shell_in(r1.clone(), Some(script.to_string()));
                        cx.notify();
                    })));
                }
                env = env.child(row);
            }
            list = list.child(env);
        }
        if in_tree && !searching {
            let rows = self.tree_rows();
            if rows.is_empty() {
                list = list.child(div().px(px(16.)).py(px(10.)).text_color(rgb(FAINT)).child("opening..."));
            }
            for (i, (p, name, kind, depth)) in rows.into_iter().enumerate() {
                let sel = self.sys.file_sel == i;
                let is_dir = matches!(kind, EntryKind::Dir | EntryKind::Link);
                let opened = self.sys.open.contains(&p);
                let current = self.sys.file.as_ref().map_or(false, |f| f.path == p);
                list = list.child(
                    div()
                        .id(ElementId::Name(format!("t{i}").into()))
                        .flex()
                        .items_center()
                        .h(px(26.))
                        .pl(px(12. + depth as f32 * 14.))
                        .pr(px(12.))
                        .gap(px(6.))
                        .cursor_pointer()
                        .bg(if sel || current { alpha(ACCENT, 0.16) } else { alpha(BG, 0.0) })
                        .rounded(px(6.))
                        .hover(|d| d.bg(rgb(PANEL)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.sys.file_sel = i;
                            this.open_entry();
                            cx.notify();
                        }))
                        .child(crate::view::icon(if is_dir { if opened { "chevron-down" } else { "chevron-right" } } else { "file" }, 12., FAINT))
                        .child(div().flex_1().truncate().text_color(rgb(if is_dir { STEEL } else { FG })).child(name)),
                );
            }
        }
        for (i, (name, kind, sz, mt, mode)) in all.iter().enumerate().take(if self.sys.dir.is_some() && !in_tree { usize::MAX } else { 0 }) {
            let sel = self.sys.file_sel == i;
            let is_dir = matches!(kind, EntryKind::Dir);
            let glyph = match kind {
                EntryKind::Dir => "folder",
                EntryKind::Link => "link",
                EntryKind::Other => "circle-dot",
                EntryKind::File => "file",
            };
            list = list.child(
                div()
                    .id(ElementId::Name(format!("f{i}").into()))
                    .flex()
                    .items_center()
                    .h(px(22.))
                    .px(px(16.))
                    .gap(px(10.))
                    .cursor_pointer()
                    .bg(if sel { alpha(ACCENT, 0.16) } else { alpha(BG, 0.0) })
                    .rounded(px(8.))
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, ev: &ClickEvent, _, cx| {
                        this.sys.file_sel = i;
                        if ev.click_count() >= 2 {
                            this.open_entry();
                        }
                        cx.notify();
                    }))
                    .child(crate::view::icon(glyph, 13., if is_dir { STEEL } else { FAINT }))
                    .child(div().flex_1().truncate().text_color(rgb(if is_dir { STEEL } else { FG })).child(name.clone()))
                    .child(div().w(px(56.)).flex_none().flex().justify_end().text_color(rgb(FAINT)).child(if is_dir || i == 0 { String::new() } else { size(*sz) }))
                    .child(div().w(px(36.)).flex_none().flex().justify_end().text_color(rgb(FAINT)).child(if i == 0 { String::new() } else { age(*mt) }))
                    .child(div().w(px(36.)).flex_none().text_color(rgb(0x6e7681)).child(if i == 0 { String::new() } else { format!("{:o}", mode & 0o777) })),
            );
        }

        // right: viewer or editor
        let mut right = div().flex_1().min_w_0().h_full().flex().flex_col();
        right = right.children(self.tab_strip(cx));
        match (&self.sys.file, &self.sys.editor) {
            (None, _) => {
                right = right.child(div().px(px(20.)).py(px(14.)).text_color(rgb(FAINT)).child("enter or double-click opens a file · e edits it · cmd+S saves"));
            }
            (Some(f), ed) => {
                let editing = ed.is_some();
                right = right.child(
                    div()
                        .flex_none()
                        .h(px(30.))
                        .px(px(16.))
                        .flex()
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(rgb(LINE))
                        .child(div().flex().gap(px(10.)).child(div().text_color(rgb(FG)).child(f.path.replace("/home/herd", "~"))).child(div().text_color(rgb(FAINT)).child(format!("{} · {}", size(f.size), age(f.mtime)))))
                        .child(div().flex().gap(px(8.)).children((!editing).then(|| {
                            let (get, tail, nb) = (f.path.clone(), f.path.clone(), f.path.clone());
                            let mut row = div().flex().gap(px(8.)).child(keycap("f-get", "download".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                                this.download(get.clone());
                                cx.notify();
                            })));
                            if !f.binary {
                                row = row.child(keycap("f-tail", "logs".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_logs(tail.clone());
                                    cx.notify();
                                })));
                            }
                            if f.path.ends_with(".ipynb") {
                                row = row.child(keycap("f-nb", "jupyter".into(), None, false, false).on_click(cx.listener(move |this, _, _, cx| {
                                    this.open_jupyter(nb.clone());
                                    cx.notify();
                                })));
                            }
                            row
                        })).child(if editing {
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(keycap("save", "save".into(), Some("cmd+S".into()), true, false).on_click(cx.listener(|this, _, _, cx| {
                                    this.save(cx);
                                    cx.notify();
                                })))
                                .child(keycap("cancel", "cancel".into(), Some("esc".into()), false, false).on_click(cx.listener(|this, _, window, cx| {
                                    this.sys.editor = None;
                                    this.focus.clone().focus(window, cx);
                                    cx.notify();
                                })))
                        } else {
                            div().child(keycap("edit", "edit".into(), Some("e".into()), false, false).on_click(cx.listener(|this, _, window, cx| {
                                this.start_edit(window, cx);
                                cx.notify();
                            })))
                        })),
                );
                if let Some(ed) = ed {
                    right = right.child(div().flex_1().min_h_0().p(px(8.)).font_family(MONO).text_size(px(11.5)).child(Editor::new(ed).h_full()));
                } else if f.binary {
                    right = right.child(div().px(px(20.)).py(px(14.)).text_color(rgb(FAINT)).child(format!("binary file, {}", size(f.size))));
                } else {
                    let mark = self.sys.goto.as_ref().filter(|(p, _)| *p == f.path).map(|(_, l)| *l as usize);
                    let mut body = div().id("viewer").flex_1().min_h_0().overflow_scroll().track_scroll(&self.sys.view_scroll).flex().flex_col().py(px(8.)).font_family(MONO).text_size(px(11.));
                    for (n, l) in f.text.lines().enumerate().take(5000) {
                        body = body.child(
                            div()
                                .flex()
                                .h(px(19.))
                                .flex_none()
                                .whitespace_nowrap()
                                .bg(if mark == Some(n + 1) { alpha(ACCENT, 0.22) } else { alpha(BG, 0.0) })
                                .child(div().w(px(52.)).flex_none().pr(px(12.)).flex().justify_end().text_color(rgb(if mark == Some(n + 1) { ACCENT } else { 0x3d444d })).child(format!("{}", n + 1)))
                                .child(div().text_color(rgb(0xc9d1d9)).child(if l.is_empty() { " ".to_string() } else { l.replace('\t', "    ") })),
                        );
                    }
                    if f.truncated {
                        body = body.child(div().px(px(64.)).py(px(8.)).text_color(rgb(AMBER)).child("... truncated; the file is larger than what was loaded"));
                    }
                    right = right.child(body);
                }
            }
        }
        let crumbs = match &self.sys.root {
            Some(r) => crate::tools::short_path(r),
            None => path.replace("/home/herd", "~"),
        };
        div()
            .id("files-drop")
            .drag_over::<ExternalPaths>(|d, _, _, _| d.bg(alpha(ACCENT, 0.08)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                this.upload(paths.paths());
                cx.notify();
            }))
            .size_full()
            .flex()
            .flex_col()
            .font_family(UI)
            .text_size(px(12.5))
            .child(self.toolbar(div().flex().items_center().gap(px(18.)).child(self.files_tabs(cx)).child(div().text_color(rgb(FAINT)).child(crumbs)), ""))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .child(div().id("dir").w(px((self.win_w * 0.34).clamp(240., 440.))).flex_none().h_full().overflow_y_scroll().track_scroll(&self.sys.list_scroll).border_r_1().border_color(rgb(LINE)).pb(px(16.)).child(list))
                    .child(right),
            )
    }

    pub(crate) fn confirm_bar(&self) -> Option<Div> {
        let c = self.confirm.as_ref()?;
        let forced = matches!(c.action, Pending::Signal { force: true, .. });
        Some(
            div()
                .flex_none()
                .h(px(32.))
                .px(px(16.))
                .flex()
                .items_center()
                .justify_between()
                .bg(if c.danger { alpha(RED, 0.14) } else { hs(PANEL_HI) })
                .border_t_1()
                .border_color(if c.danger { hs(RED) } else { hs(ACCENT) })
                .font_family(UI)
                .text_size(px(12.5))
                .child(div().text_color(rgb(FG)).child(c.text.clone()))
                .child(div().text_color(rgb(MUTED)).child(if forced { "shift+Y do it   any other key cancels" } else { "y / enter confirm   any other key cancels" })),
        )
    }
}
