//! The sidebar, the way bramble always looked: what is running, what needs
//! you, and three ways to start something. tmux sessions (claude, agy,
//! shells) are first-class: they persist, and clicking one attaches.

use bramble_proto::{AgentKind, AgentStatus, ClientMsg, SessionId, TmuxSession};

use crate::view::{AMBER, GREEN, RED};
use crate::{Brambler, View};

#[allow(dead_code)]
fn status_of(s: AgentStatus, agent: bool) -> (u32, &'static str) {
    match (s, agent) {
        (AgentStatus::NeedsYou, _) => (RED, "needs you"),
        (AgentStatus::Working, _) => (AMBER, "working"),
        (AgentStatus::Idle, true) => (GREEN, "idle"),
        (_, true) => (GREEN, "ready"),
        _ => (0x6e7681, "shell"),
    }
}

/// "agentdeck_herd-vm-claude_f90bbed7" → "herd-vm"; "home2" → "home2".
pub fn pretty(t: &TmuxSession) -> String {
    pretty_name(&t.name)
}

pub fn pretty_name(name: &str) -> String {
    let n = name.strip_prefix("agentdeck_").unwrap_or(name);
    let n = match n.rsplit_once('_') {
        Some((a, b)) if b.len() >= 6 && b.chars().all(|c| c.is_ascii_hexdigit()) => a,
        _ => n,
    };
    let n = n.strip_suffix("-claude").or_else(|| n.strip_suffix("-agy")).unwrap_or(n);
    n.to_string()
}

impl Brambler {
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
        self.remember('a', name);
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

    /// A terminal in `cwd` (a project or worktree), optionally starting with `script`, and a shell left open after it.
    pub(crate) fn shell_in(&mut self, cwd: String, script: Option<String>) {
        self.set_mode(crate::sys::Mode::Work);
        let base = cwd.trim_end_matches('/').rsplit('/').next().unwrap_or("sh").to_string();
        let name = format!("{base}-sh");
        let cmd = script.map(|s| vec!["bash".to_string(), "-lc".to_string(), format!("{s}; exec bash -l")]).unwrap_or_default();
        self.attach_q.push_back(name.clone());
        self.send(ClientMsg::NewTmux { name: name.clone(), cwd, cmd });
        self.say(false, format!("starting {name}..."));
    }
}
