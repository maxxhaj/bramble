//! cmd+K: one box to reach everything — screens, actions, sessions, projects,
//! files in the chosen project (`?text` searches inside them) and `> command`.

use bramble_proto::{ClientMsg, SearchHit};
use gpui_kit::*;

use crate::sys::Mode;
use crate::view::{STEEL, alpha, icon, ACCENT, BG, FAINT, FG, LINE, MUTED, PANEL, PANEL_HI, TOPBAR, UI};
use crate::{Brambler, View};

#[derive(Default)]
pub struct Palette {
    pub query: String,
    pub sel: usize,
    pub hits: Vec<SearchHit>,
    pub root: String,
    asked: String,
}

#[derive(Clone)]
pub enum Act {
    Home,
    Replay,
    Control(crate::control::Tab),
    Activity(crate::activity::Tab),
    Accounts,
    Pair,
    Welcome,
    Live,
    Mode(Mode),
    New(Option<bramble_proto::AgentKind>),
    Team,
    Sessions,
    Session(String),
    Project(usize),
    Git(usize),
    Run(String),
    File(String),
    Logs,
    SendClipboard,
    Prs,
    Task(String, String, String),
    Zed(String),
    Client(crate::client::Tab),
    /// An extension's move, with what was typed after `;trigger`.
    Ext(crate::ext::Item, String),
    ExtLibrary,
    Race,
    Beam,
    Vault,
    SessionUi,
    ExtNew,
    ExtInstall(String),
}

/// How well `q` matches `text` as a subsequence: lower is better, None is no match.
pub fn fuzzy(q: &str, text: &str) -> Option<usize> {
    let text = text.to_lowercase();
    let mut chars = text.char_indices();
    let (mut first, mut last, mut gaps) = (None, 0, 0);
    for c in q.to_lowercase().chars().filter(|c| !c.is_whitespace()) {
        let (i, _) = chars.find(|(_, t)| *t == c)?;
        if first.is_some() {
            gaps += i.saturating_sub(last + 1);
        }
        first.get_or_insert(i);
        last = i;
    }
    Some(first.unwrap_or(0) + gaps * 3)
}

impl Brambler {
    pub(crate) fn open_palette(&mut self) {
        let root = self.sys.root.clone().or_else(|| self.repos.get(self.repo_pick).map(|r| r.path.clone())).unwrap_or_else(|| "~".into());
        self.anim_gen += 1;
        self.ptasks.clear();
        self.send(ClientMsg::ProjectTasks { root: root.clone() });
        self.palette = Some(Palette { root, ..Default::default() });
        self.drawer_open = false;
        self.new_menu = false;
    }

    fn palette_items(&self) -> Vec<(&'static str, String, String, Act)> {
        let Some(p) = &self.palette else { return Vec::new() };
        let q = p.query.trim();
        if let Some(cmd) = q.strip_prefix('>') {
            let cmd = cmd.trim().to_string();
            return if cmd.is_empty() { Vec::new() } else { vec![("terminal", format!("run: {cmd}"), "on the VM, output on Home".into(), Act::Run(cmd))] };
        }
        let file = |h: &SearchHit| {
            let full = format!("{}/{}", p.root.trim_end_matches('/'), h.path);
            let sub = h.line.map_or_else(|| "file".to_string(), |l| format!("line {l}:  {}", h.text.trim()));
            ("file", h.path.clone(), sub, Act::File(full))
        };
        if q.starts_with('?') {
            return p.hits.iter().map(file).collect();
        }
        if q.starts_with(';') {
            let (hits, rest) = crate::ext::by_trigger(self.ext_items(), q);
            return hits
                .into_iter()
                .map(|it| {
                    let sub = if rest.is_empty() { format!("{} · {}", it.ext, it.about) } else { crate::ext::expand(it.template(), &rest, "project", "", "").chars().take(120).collect() };
                    ("puzzle", format!("{}: {}", it.kind(), it.title), sub, Act::Ext(it, rest.clone()))
                })
                .collect();
        }
        if let Some(url) = q.strip_prefix("ext add ").map(str::trim).filter(|u| u.starts_with("http") || u.starts_with("git@")) {
            return vec![("package", format!("install extension from {url}"), "git clone into ~/.config/bramble/ext".into(), Act::ExtInstall(url.to_string()))];
        }
        let mut all: Vec<(&'static str, String, String, Act)> = vec![
            ("layout-grid", "Home".into(), "dashboard".into(), Act::Home),
            ("square-terminal", "Live".into(), "your sessions side by side".into(), Act::Live),
            ("bot", "New Claude Code".into(), "in the chosen project".into(), Act::New(Some(bramble_proto::AgentKind::Claude))),
            ("sparkles", "New agy".into(), "in the chosen project".into(), Act::New(Some(bramble_proto::AgentKind::Agy))),
            ("terminal", "New shell".into(), "in the chosen project".into(), Act::New(None)),
            ("users", "New team".into(), "lead, worker and shell".into(), Act::Team),
            ("folder-open", "Files".into(), "browse and edit".into(), Act::Mode(Mode::Files)),
            ("git-branch", "Git".into(), "changes, commit, tasks".into(), Act::Mode(Mode::Git)),
            ("globe", "Preview".into(), "browse a dev server on the VM".into(), Act::Mode(Mode::Web)),
            ("cpu", "Processes".into(), "signal and inspect".into(), Act::Mode(Mode::Procs)),
            ("server-cog", "Services".into(), "systemd units and journal".into(), Act::Mode(Mode::Units)),
            ("braces", "API tester".into(), "requests from the VM".into(), Act::Client(crate::client::Tab::Http)),
            ("braces", "Database".into(), "sqlite and postgres on the VM".into(), Act::Client(crate::client::Tab::Sql)),
            ("server-cog", "Logs".into(), "follow the system journal, a unit or a file".into(), Act::Logs),
            ("code", "Open project in Zed".into(), "Zed on the VM (remote development): completions, debugger, agent panel".into(), Act::Zed(self.repos.get(self.repo_pick).map(|r| r.path.clone()).unwrap_or_else(|| "~".into()))),
            ("layout-grid", "Mission control".into(), "every agent by what it needs from you".into(), Act::Activity(crate::activity::Tab::Mission)),
            ("history", "Replay a session".into(), "watch what an agent did, like a video".into(), Act::Replay),
            ("shield", "Auto-approve rules".into(), "stop agents asking for things you always allow".into(), Act::Control(crate::control::Tab::Rules)),
            ("smartphone", "Devices".into(), "paired devices: view-only, revoke".into(), Act::Control(crate::control::Tab::Devices)),
            ("history", "Audit log".into(), "what each device did".into(), Act::Control(crate::control::Tab::Audit)),
            ("bell", "Inbox".into(), "agents that need you, with quick replies".into(), Act::Activity(crate::activity::Tab::Inbox)),
            ("chart-line", "Usage and cost".into(), "tokens, $, 5h window, context per session".into(), Act::Activity(crate::activity::Tab::Usage)),
            ("history", "Rewind an agent".into(), "restore code and chat to before a turn".into(), Act::Activity(crate::activity::Tab::Rewind)),
            ("users", "Accounts".into(), "Claude logins: switch, add, move a session".into(), Act::Accounts),
            ("sparkles", "Welcome tour".into(), "the wolf, again".into(), Act::Welcome),
            ("smartphone", "Pair phone".into(), "show a QR for the Android app".into(), Act::Pair),
            ("git-branch", "Pull requests".into(), "review, approve, merge".into(), Act::Prs),
            ("copy", "Send clipboard to VM".into(), "cmd+shift+c".into(), Act::SendClipboard),
            ("panel-left", "Sessions drawer".into(), "everything running".into(), Act::Sessions),
            ("layout-sidebar-left", "Agent page: moments, steer, scrubber".into(), "wrap the terminal with checkpoints and one-tap steering (toggle)".into(), Act::SessionUi),
            ("key", "Vault".into(), "your keys and passwords, kept on the VM".into(), Act::Vault),
            ("cloud-download", "Beam".into(), "move files between your Mac, phone and the VM".into(), Act::Beam),
            ("git-compare", "The race".into(), "side by side: keep the best of N hunts".into(), Act::Race),
            ("library", "Your library".into(), "recipes, commands and tells you can run with ;trigger".into(), Act::ExtLibrary),
            ("folder-plus", "Make an extension".into(), "scaffold one you can edit".into(), Act::ExtNew),
        ];
        for it in self.ext_items() {
            all.push(("puzzle", format!("{}: {}", it.kind(), it.title), format!("{} · ;{} · {}", it.ext, it.trigger, it.about), Act::Ext(it.clone(), String::new())));
        }
        for t in &self.ptasks {
            all.push(("terminal", format!("run: {}", t.label), format!("{} task · {}", t.source, t.cwd.replace("/home/herd", "~")), Act::Task(t.label.clone(), t.command.clone(), t.cwd.clone())));
        }
        for t in &self.tmux {
            all.push((match t.agent { Some(bramble_proto::AgentKind::Agy) => "sparkles", Some(_) => "bot", None => "terminal" }, crate::side::pretty(t), format!("session · {}", t.cwd.replace("/home/herd", "~")), Act::Session(t.name.clone())));
        }
        for (i, r) in self.repos.iter().enumerate() {
            all.push(("folder", r.name.clone(), format!("project · {} · open", r.branch), Act::Project(i)));
            if r.dirty > 0 {
                all.push(("git-branch", format!("git {}", r.name), format!("{} changed", r.dirty), Act::Git(i)));
            }
        }
        if q.is_empty() {
            all.truncate(20);
            return all;
        }
        let mut scored: Vec<_> = all.into_iter().filter_map(|it| fuzzy(q, &format!("{} {}", it.1, it.2)).map(|s| (fuzzy(q, &it.1).map_or(s + 100, |t| t), it))).collect();
        scored.sort_by_key(|x| x.0);
        let mut out: Vec<_> = scored.into_iter().map(|x| x.1).take(10).collect();
        out.extend(p.hits.iter().take(20).map(file));
        out
    }

    /// Ask the VM for matching files when the query changes.
    fn palette_search(&mut self) {
        let Some(p) = &mut self.palette else { return };
        let q = p.query.trim().to_string();
        if q == p.asked {
            return;
        }
        p.asked = q.clone();
        p.hits.clear();
        let (query, content) = match q.strip_prefix('?') {
            Some(rest) => (rest.trim().to_string(), true),
            None => (q, false),
        };
        if query.len() < 2 || query.starts_with('>') {
            return;
        }
        let root = p.root.clone();
        self.send(ClientMsg::Search { root, query, content, max: 40 });
    }

    pub(crate) fn palette_results(&mut self, query: String, hits: Vec<SearchHit>) {
        if let Some(p) = &mut self.palette {
            let asked = p.asked.strip_prefix('?').map_or(p.asked.as_str(), str::trim);
            if asked == query {
                p.hits = hits;
            }
        }
    }

    fn palette_run(&mut self, act: Act, cx: &mut Context<Self>) {
        // a move that needs words: stay open and turn the box into `;trigger `
        if let Act::Ext(it, input) = &act {
            if it.needs_input() && input.trim().is_empty() {
                if let Some(p) = &mut self.palette {
                    p.query = format!(";{} ", it.trigger);
                    p.sel = 0;
                }
                return;
            }
        }
        self.palette = None;
        match act {
            Act::Home => {
                self.set_mode(Mode::Work);
                self.view = View::Board;
                self.want_focus = Some(false);
            }
            Act::Live => self.show_live(),
            Act::Mode(m) => self.set_mode(m),
            Act::New(k) => self.open_launcher(crate::launch::Who::Solo(k), None),
            Act::Team => self.open_launcher(crate::launch::Who::Team(bramble_proto::AgentKind::Claude, vec![Some(bramble_proto::AgentKind::Claude)]), None),
            Act::Sessions => self.drawer_open = true,
            Act::Session(n) => self.open_tmux(&n),
            Act::Project(i) => {
                if let Some(path) = self.repos.get(i).map(|r| r.path.clone()) {
                    self.open_workspace(path, true);
                }
            }
            Act::Git(i) => {
                self.repo_pick = i;
                self.set_mode(Mode::Git);
                self.git_refresh();
            }
            Act::Run(cmd) => {
                self.set_mode(Mode::Work);
                self.view = View::Board;
                self.run_command(cmd);
            }
            Act::File(path) => self.show_file(path),
            Act::Logs => self.open_logs("system:".into()),
            Act::Prs => self.open_prs(),
            Act::Pair => self.open_pair(),
            Act::Welcome => self.welcome = Some(crate::welcome::Welcome::new()),
            Act::Accounts => self.open_accounts(),
            Act::Replay => self.open_replay(),
            Act::Control(t) => self.open_control(t),
            Act::Activity(t) => self.open_activity(t),
            Act::Task(label, command, cwd) => self.run_task(label, command, cwd),
            Act::Zed(path) => self.open_in_zed(&path),
            Act::Client(t) => {
                self.client.tab = t;
                self.set_mode(Mode::Client);
            }
            Act::SendClipboard => self.send_clipboard(cx),
            Act::Ext(it, input) => self.ext_run(&it, &input, cx),
            Act::ExtLibrary => self.ext_open = true,
            Act::Race => self.race_open = true,
            Act::SessionUi => self.session_ui = !self.session_ui,
            Act::Vault => self.open_vault(),
            Act::Beam => {
                self.kn.beam_open = true;
                self.send(ClientMsg::BeamList);
            }
            Act::ExtNew => self.ext_scaffold(),
            Act::ExtInstall(url) => self.ext_install(url, cx),
        }
    }

    /// Keys while the palette is open. Always consumed.
    pub(crate) fn palette_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let n = self.palette_items().len();
        let Some(p) = &mut self.palette else { return };
        match k.key.as_str() {
            "escape" => self.palette = None,
            "up" => p.sel = p.sel.saturating_sub(1),
            "down" => p.sel = (p.sel + 1).min(n.saturating_sub(1)),
            "enter" => {
                let sel = p.sel;
                if let Some(item) = self.palette_items().into_iter().nth(sel) {
                    self.palette_run(item.3, cx);
                }
            }
            "backspace" => {
                p.query.pop();
                p.sel = 0;
            }
            "k" if k.modifiers.platform => self.palette = None,
            "v" if k.modifiers.platform => {
                if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    p.query.push_str(t.lines().next().unwrap_or(""));
                    p.sel = 0;
                }
            }
            _ => {
                if let Some(c) = k.key_char.as_deref() {
                    if !k.modifiers.platform && !k.modifiers.control && !c.chars().any(|c| c.is_control()) {
                        p.query.push_str(c);
                        p.sel = 0;
                    }
                }
            }
        }
        self.palette_search();
    }

    pub(crate) fn palette_view(&self, cx: &mut Context<Self>) -> Div {
        let Some(p) = &self.palette else { return div() };
        let items = self.palette_items();
        let first = p.sel.saturating_sub(9);
        let mut list = div().flex().flex_col().p(px(6.));
        for (i, (ic, title, sub, act)) in items.into_iter().enumerate().skip(first).take(11) {
            let on = i == p.sel;
            list = list.child(
                div()
                    .id(ElementId::Name(format!("pal{i}").into()))
                    .h(px(40.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .rounded(px(8.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.18) } else { alpha(BG, 0.0) })
                    .hover(|d| d.bg(rgb(PANEL_HI)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.palette_run(act.clone(), cx);
                        cx.notify();
                    }))
                    .child(icon(ic, 16., if on { ACCENT } else { MUTED }))
                    .child(div().flex_none().max_w(px(330.)).truncate().text_size(px(15.)).text_color(rgb(FG)).child(title))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(12.5)).text_color(rgb(FAINT)).child(sub)),
            );
        }
        let empty = p.query.is_empty();
        let w = (self.win_w - 40.0).min(620.0);
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .justify_center()
            .bg(alpha(0x000000, 0.45))
            .font_family(UI)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.palette = None;
                cx.notify();
            }))
            .child(
                div()
                    .mt(px(TOPBAR + 50.0))
                    .w(px(w))
                    .h_auto()
                    .self_start()
                    .rounded(px(14.))
                    .overflow_hidden()
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(alpha(ACCENT, 0.4))
                    .shadow_lg()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .h(px(56.))
                            .px(px(18.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .border_b_1()
                            .border_color(rgb(LINE))
                            .child(icon("search", 17., STEEL))
                              .child(div().text_size(px(17.)).text_color(rgb(if empty { FAINT } else { FG })).child(if empty { "go anywhere · ?text searches files · ;recipe runs yours · > runs a command".to_string() } else { p.query.clone() }))
                            .children((!empty).then(|| div().w(px(2.)).h(px(16.)).bg(rgb(ACCENT)))),
                    )
                    .child(list)
                    .with_animation(crate::fx::id("pal", self.anim_gen), crate::fx::ms(280, crate::fx::out_back), |el, e| el.opacity(e.clamp(0.0, 1.0)).mt(px(TOPBAR + 50.0 + (1.0 - e) * 30.0))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::fuzzy;

    #[test]
    fn fuzzy_ranking() {
        assert!(fuzzy("nc", "New Claude Code").is_some());
        assert!(fuzzy("xyz", "New Claude Code").is_none());
        assert!(fuzzy("home", "Home").unwrap() < fuzzy("home", "herd-vm home").unwrap());
        assert_eq!(fuzzy("", "anything"), Some(0));
    }
}
