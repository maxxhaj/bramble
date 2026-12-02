//! v28 Inbox: things that want Minhaj, built from agent status changes.
//! NeedsYou (with quick replies parsed from the menu on screen), Done
//! (Working -> Idle after a real turn), Limit (usage limit on screen).
//! A NeedsYou item goes away by itself when the agent stops waiting.
//! Kept in ~/.local/state/bramble/inbox.json, newest first, max 100.

use bramble_proto::{AgentStatus, InboxItem, InboxKind, TmuxSession};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;
use tokio::sync::watch;

const MAX: usize = 100;
/// A Working stretch shorter than this isn't worth a "done" item.
const MIN_WORK_S: i64 = 20;

struct State {
    items: Vec<InboxItem>,
    next: u64,
    /// When each tmux session went Working.
    since: HashMap<String, i64>,
    tx: watch::Sender<Vec<InboxItem>>,
}

fn path() -> PathBuf {
    std::env::var_os("BRAMBLE_INBOX")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/bramble/inbox.json"))
}

fn state() -> &'static Mutex<State> {
    static S: OnceLock<Mutex<State>> = OnceLock::new();
    S.get_or_init(|| {
        let items: Vec<InboxItem> = std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let next = items.iter().map(|i| i.id).max().unwrap_or(0) + 1;
        let (tx, _) = watch::channel(items.clone());
        Mutex::new(State { items, next, since: HashMap::new(), tx })
    })
}

pub fn subscribe() -> watch::Receiver<Vec<InboxItem>> {
    state().lock().tx.subscribe()
}

fn save(s: &State) {
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(b) = serde_json::to_vec(&s.items) {
        let tmp = p.with_extension("tmp");
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(tmp, p);
        }
    }
    s.tx.send_replace(s.items.clone());
}

fn now() -> i64 {
    crate::usage::now()
}

pub(crate) fn screen(name: &str) -> String {
    crate::accounts::tmux(&["capture-pane", "-p", "-J", "-t", &format!("={name}:"), "-S", "-40"]).unwrap_or_default()
}

/// Last `n` non-empty lines, box-drawing borders stripped.
pub fn tail(text: &str, n: usize) -> String {
    let lines: Vec<String> = text
        .lines()
        .map(|l| l.trim_matches(|c: char| c.is_whitespace() || "│╭╮╰╯─┃━".contains(c)).to_string())
        .filter(|l| !l.is_empty())
        .collect();
    lines[lines.len().saturating_sub(n)..].join("\n")
}

/// Numbered menu on the screen ("❯ 1. Yes", "2. No, and tell Claude…"),
/// last block only, in order.
pub fn options(text: &str) -> Vec<String> {
    let mut block: Vec<(u32, String)> = vec![];
    let mut out: Vec<String> = vec![];
    for raw in text.lines() {
        let inner = raw.trim_start_matches(|c: char| "│┃".contains(c));
        let l = raw.trim_matches(|c: char| c.is_whitespace() || "│┃".contains(c));
        // a long option wraps onto a deeper-indented line: part of the item
        let indent = inner.len() - inner.trim_start().len();
        if indent >= 5 && !l.is_empty() && !l.starts_with(|c: char| c.is_ascii_digit()) {
            if let Some(last) = block.last_mut() {
                last.1.push(' ');
                last.1.push_str(l);
                continue;
            }
        }
        let l = l.trim_start_matches(['❯', '>', '›', '●']).trim_start();
        let digits: String = l.chars().take_while(|c| c.is_ascii_digit()).collect();
        let rest = &l[digits.len()..];
        let item = (!digits.is_empty() && digits.len() <= 2)
            .then(|| rest.strip_prefix(". ").or_else(|| rest.strip_prefix(") ")))
            .flatten()
            .map(|r| (digits.parse::<u32>().unwrap_or(0), r.trim().to_string()));
        match item {
            Some((n, t)) if !t.is_empty() && n == block.last().map(|b| b.0 + 1).unwrap_or(1) => block.push((n, t)),
            Some((1, t)) if !t.is_empty() => block = vec![(1, t)],
            _ => {
                if block.len() >= 2 {
                    out = block.iter().map(|(n, t)| format!("{n}. {t}")).collect();
                }
                if !l.is_empty() {
                    block.clear();
                }
            }
        }
    }
    if block.len() >= 2 {
        out = block.iter().map(|(n, t)| format!("{n}. {t}")).collect();
    }
    out
}

fn place(cwd: &str) -> String {
    std::path::Path::new(cwd).file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default()
}

fn push(s: &mut State, kind: InboxKind, t: &TmuxSession, title: String, body: String, options: Vec<String>) {
    // one live item per (session, kind): replace the older one
    s.items.retain(|i| !(i.tmux.as_deref() == Some(&t.name) && i.kind == kind));
    let id = s.next;
    s.next += 1;
    s.items.insert(
        0,
        InboxItem { id, ts: now(), kind, title, body, tmux: Some(t.name.clone()), cwd: t.cwd.clone(), options },
    );
    s.items.truncate(MAX);
    crate::push::notify(&s.items[0]);
}

/// Feed every tmux snapshot change. Blocking (captures panes).
pub fn on_change(prev: &[TmuxSession], next: &[TmuxSession]) {
    let before: HashMap<&str, AgentStatus> = prev.iter().map(|t| (t.name.as_str(), t.status)).collect();
    let mut s = state().lock();
    let mut changed = false;
    let alive: std::collections::HashSet<&str> = next.iter().map(|t| t.name.as_str()).collect();
    for t in next.iter().filter(|t| t.agent.is_some()) {
        let was = before.get(t.name.as_str()).copied();
        if was == Some(t.status) {
            continue;
        }
        let kind = t.agent.map(|k| format!("{k:?}")).unwrap_or_default();
        let p = place(&t.cwd);
        if t.status == AgentStatus::Working {
            s.since.insert(t.name.clone(), now());
        }
        // waiting is over: drop its NeedsYou item
        if was == Some(AgentStatus::NeedsYou) {
            let n = s.items.len();
            s.items.retain(|i| !(i.tmux.as_deref() == Some(&t.name) && i.kind == InboxKind::NeedsYou));
            changed |= n != s.items.len();
        }
        let Some(was) = was else { continue };
        match t.status {
            AgentStatus::NeedsYou => {
                let scr = screen(&t.name);
                if let Some(done) = crate::policy::auto(&t.name, &t.cwd, &scr) {
                    push(&mut s, InboxKind::Info, t, format!("{kind} auto-answered · {p}"), done, vec![]);
                    changed = true;
                    continue;
                }
                let opts = options(&scr);
                push(&mut s, InboxKind::NeedsYou, t, format!("{kind} needs you · {p}"), tail(&scr, 12), opts);
                changed = true;
            }
            AgentStatus::Idle if was == AgentStatus::Working => {
                let scr = screen(&t.name);
                let started = s.since.remove(&t.name).unwrap_or(0);
                if crate::agents::is_limit_text(&tail(&scr, 15)) {
                    push(&mut s, InboxKind::Limit, t, format!("{kind} hit a usage limit · {p}"), tail(&scr, 6), vec![]);
                    changed = true;
                } else if now() - started >= MIN_WORK_S {
                    push(&mut s, InboxKind::Done, t, format!("{kind} finished · {p}"), tail(&scr, 8), vec![]);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    // sessions that are gone can't be answered
    let n = s.items.len();
    s.items.retain(|i| i.kind != InboxKind::NeedsYou || i.tmux.as_deref().is_none_or(|t| alive.contains(t)));
    changed |= n != s.items.len();
    if changed {
        save(&s);
    }
}

/// Server-side events that aren't tmux transitions (failed runs/tasks).
#[allow(dead_code)]
pub fn note(kind: InboxKind, title: String, body: String, tmux: Option<String>, cwd: String) {
    let mut s = state().lock();
    let id = s.next;
    s.next += 1;
    s.items.insert(0, InboxItem { id, ts: now(), kind, title, body, tmux, cwd, options: vec![] });
    s.items.truncate(MAX);
    save(&s);
}

pub fn dismiss(id: u64) {
    let mut s = state().lock();
    if id == 0 {
        s.items.clear();
    } else {
        s.items.retain(|i| i.id != id);
    }
    save(&s);
}

/// Answer an item: a menu choice sends just its number (Claude's menus pick
/// on the digit), anything else is pasted and submitted. Blocking.
pub fn reply(id: u64, text: &str) -> anyhow::Result<String> {
    let it = state().lock().items.iter().find(|i| i.id == id).cloned();
    let it = it.ok_or_else(|| anyhow::anyhow!("inbox item {id} is gone"))?;
    let name = it.tmux.clone().ok_or_else(|| anyhow::anyhow!("{} has no session to answer", it.title))?;
    let text = text.trim();
    if text.is_empty() {
        anyhow::bail!("empty reply");
    }
    let is_choice = !it.options.is_empty() && text.len() <= 2 && text.chars().all(|c| c.is_ascii_digit());
    if is_choice {
        crate::policy::record(&it.cwd, &screen(&name), text);
        crate::accounts::tmux(&["send-keys", "-t", &format!("={name}:"), text])
            .ok_or_else(|| anyhow::anyhow!("no tmux session {name}"))?;
    } else {
        crate::comms::deliver(&name, text)?;
    }
    dismiss(id);
    Ok(format!("sent to {name}"))
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn menu() {
        let s = "Do you want to make this edit to main.rs?\n│ ❯ 1. Yes\n│   2. Yes, allow all edits during this session (shift+tab)\n│   3. No, and tell Claude what to do differently (esc)\n╰────╯";
        assert_eq!(
            options(s),
            vec!["1. Yes", "2. Yes, allow all edits during this session (shift+tab)", "3. No, and tell Claude what to do differently (esc)"]
        );
        assert!(options("1. only one").is_empty());
        assert!(options("step 1. do x\nsee 2. later").is_empty());
        // last menu wins
        assert_eq!(options("1. a\n2. b\ntext\n1. c\n2. d\n3. e").len(), 3);
    }
    #[test]
    fn tails() {
        assert_eq!(tail("a\n\n│ b │\n╰──╯\nc\n", 2), "b\nc");
    }
}
