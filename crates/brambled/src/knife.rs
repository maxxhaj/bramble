//! v33 "swiss knife": extension library, beam drop folder, ask cards, the
//! digest (the scheduler lives in services/scheduler) and the per-task extras (prompt, lead status).
//! Everything here is small on purpose; state lives in ~/.local/state/bramble.

use anyhow::{Context, Result};
use bramble_proto::{AskCard, BeamFile, Digest, DigestTask, ExtFile, JobDone, RailSet, Role, RunInfo, TaskExtra, TaskInfo, TaskState};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;

pub use bramble_scheduler::{log, now, short, spawn_run, unhome, Schedule};
use bramble_scheduler::{home, state};

// ---- extension library ----

pub fn ext_dir() -> PathBuf {
    std::env::var_os("BRAMBLE_EXT_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".config/bramble/ext"))
}

/// Every `<name>/ext.toml` (max 256 KiB each), sorted by name. Read-only.
pub fn ext_list() -> Vec<ExtFile> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(ext_dir()) else { return v };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let f = e.path().join("ext.toml");
        match std::fs::metadata(&f) {
            Ok(m) if m.is_file() && m.len() <= 256 * 1024 => {}
            _ => continue,
        }
        if let Ok(toml) = std::fs::read_to_string(&f) {
            v.push(ExtFile { name, toml });
        }
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

// ---- beam: a drop folder shared by every screen ----

pub fn beam_dir() -> PathBuf {
    std::env::var_os("BRAMBLE_BEAM_DIR").map(PathBuf::from).unwrap_or_else(|| home().join("beam"))
}

/// Visible files in ~/beam (created if missing), newest first, max 200.
pub fn beam_list() -> (String, Vec<BeamFile>) {
    let d = beam_dir();
    let _ = std::fs::create_dir_all(&d);
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(&d) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if !m.is_file() {
                continue;
            }
            let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            v.push(BeamFile { name, size: m.len(), mtime });
        }
    }
    v.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(a.name.cmp(&b.name)));
    v.truncate(200);
    (d.to_string_lossy().into_owned(), v)
}

// ---- ask cards ----

#[derive(Default)]
pub struct Cards {
    open: Mutex<Vec<AskCard>>,
}

impl Cards {
    pub fn load() -> Self {
        let open = std::fs::read(state("cards.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Cards { open: Mutex::new(open) }
    }
    fn save(&self, v: &[AskCard]) {
        let p = state("cards.json");
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec(v) {
            let _ = std::fs::write(p, b);
        }
    }
    pub fn open(&self) -> Vec<AskCard> {
        self.open.lock().clone()
    }
    /// Store and return the card (id and time filled in). Max 100 open; the oldest drop.
    pub fn post(&self, mut c: AskCard) -> AskCard {
        let mut v = self.open.lock();
        if c.id == 0 || v.iter().any(|o| o.id == c.id) {
            c.id = v.iter().map(|o| o.id).max().unwrap_or(0).max(now() * 1000) + 1;
        }
        if c.at == 0 {
            c.at = now();
        }
        v.push(c.clone());
        if v.len() > 100 {
            let n = v.len() - 100;
            v.drain(..n);
        }
        self.save(&v);
        c
    }
    /// Close card `id`. Error if it isn't open (already answered elsewhere).
    pub fn answer(&self, id: u64) -> Result<AskCard> {
        let mut v = self.open.lock();
        let i = v.iter().position(|c| c.id == id).with_context(|| format!("card {id} is not open (answered already?)"))?;
        let c = v.remove(i);
        self.save(&v);
        Ok(c)
    }
}

// ---- v34 digest ----

/// The morning card: open tasks, finished jobs, what waits on you.
pub fn digest(since: u64, tasks: &[TaskInfo], done: &[JobDone], pending: usize, cards: usize, needs_you: Vec<String>) -> Digest {
    let t = now();
    let since = if since == 0 { t.saturating_sub(12 * 3600) } else { since };
    let rank = |s: TaskState| match s {
        TaskState::NeedsYou => 0,
        TaskState::Review => 1,
        TaskState::Working => 2,
        _ => 3,
    };
    let mut open: Vec<&TaskInfo> = tasks.iter().filter(|x| rank(x.state) < 3).collect();
    open.sort_by_key(|x| (rank(x.state), std::cmp::Reverse(x.created_at)));
    let tasks: Vec<DigestTask> = open
        .iter()
        .map(|x| DigestTask {
            id: x.id,
            title: x.title.clone(),
            repo: short(&x.repo),
            state: x.state,
            added: x.added,
            removed: x.removed,
            files: x.files,
        })
        .collect();
    let done: Vec<JobDone> = done.iter().filter(|d| d.at >= since).cloned().collect();
    let dropped: Vec<String> = beam_list().1.into_iter().filter(|f| f.mtime >= since).map(|f| f.name).collect();
    let n = |k: usize, one: &str, many: &str| if k == 1 { format!("1 {one}") } else { format!("{k} {many}") };
    let mut parts = vec![];
    let review = tasks.iter().filter(|x| x.state == TaskState::Review).count();
    let blocked = tasks.iter().filter(|x| x.state == TaskState::NeedsYou).count() + needs_you.len();
    let failed = done.iter().filter(|d| !d.ok).count();
    if review > 0 {
        parts.push(n(review, "task ready for review", "tasks ready for review"));
    }
    if cards > 0 {
        parts.push(n(cards, "question waiting", "questions waiting"));
    }
    if blocked > 0 {
        parts.push(n(blocked, "agent needs you", "agents need you"));
    }
    if failed > 0 {
        parts.push(n(failed, "scheduled job failed", "scheduled jobs failed"));
    } else if !done.is_empty() {
        parts.push(n(done.len(), "scheduled job ran", "scheduled jobs ran"));
    }
    if !dropped.is_empty() {
        parts.push(n(dropped.len(), "new file dropped", "new files dropped"));
    }
    let headline = if parts.is_empty() { "all quiet".to_string() } else { parts.join(", ") };
    Digest { since, now: t, headline, tasks, done, pending: pending as u32, cards: cards as u32, needs_you, dropped }
}

// ---- task extras ----

#[derive(Default)]
pub struct Prompts {
    map: Mutex<HashMap<u32, String>>,
}

impl Prompts {
    pub fn load() -> Self {
        let map = std::fs::read(state("task-prompts.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Prompts { map: Mutex::new(map) }
    }
    pub fn set(&self, task: u32, prompt: &str) {
        let mut m = self.map.lock();
        m.insert(task, prompt.to_string());
        let p = state("task-prompts.json");
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec(&*m) {
            let _ = std::fs::write(p, b);
        }
    }
    pub fn extras(&self, tasks: &[TaskInfo], runs: &[RunInfo]) -> Vec<TaskExtra> {
        let m = self.map.lock();
        tasks
            .iter()
            .map(|t| {
                let lead = runs.iter().find(|r| r.task == Some(t.id) && r.role == Role::Lead && t.runs.contains(&r.id));
                TaskExtra {
                    id: t.id,
                    prompt: m.get(&t.id).cloned().unwrap_or_default(),
                    lead_run: lead.map(|r| r.id),
                    lead_status: lead.filter(|r| r.alive).map(|r| r.status),
                }
            })
            .collect()
    }
}

// ---- rails: standing rules that survive /clear ----

#[derive(Default)]
pub struct Rails {
    map: Mutex<HashMap<String, Vec<String>>>,
    /// tmux -> transcript file last seen there; a new one means /clear or a new session.
    seen: Mutex<HashMap<String, PathBuf>>,
}

impl Rails {
    pub fn load() -> Self {
        let map = std::fs::read(state("rails.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Rails { map: Mutex::new(map), seen: Default::default() }
    }
    pub fn list(&self) -> Vec<RailSet> {
        let mut v: Vec<RailSet> = self.map.lock().iter().map(|(t, r)| RailSet { tmux: t.clone(), rules: r.clone() }).collect();
        v.sort_by(|a, b| a.tmux.cmp(&b.tmux));
        v
    }
    /// Store (empty clears) and return the text to send now, if any.
    pub fn set(&self, tmux: &str, rules: Vec<String>) -> Option<String> {
        let rules: Vec<String> = rules.into_iter().map(|r| r.trim().to_string()).filter(|r| !r.is_empty()).take(20).collect();
        let mut m = self.map.lock();
        if rules.is_empty() {
            m.remove(tmux);
        } else {
            m.insert(tmux.to_string(), rules.clone());
        }
        let p = state("rails.json");
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec_pretty(&*m) {
            let _ = std::fs::write(p, b);
        }
        drop(m);
        // Don't re-send for the transcript that gets this message.
        self.seen.lock().remove(tmux);
        (!rules.is_empty()).then(|| text(&rules))
    }
    /// Sessions whose agent started a new transcript since the last look
    /// (`/clear`, restart): (tmux, text to re-send). Blocking (reads dirs).
    pub fn due(&self) -> Vec<(String, String)> {
        let m = self.map.lock().clone();
        if m.is_empty() {
            return vec![];
        }
        let live = crate::accounts::live();
        let mut out = vec![];
        let mut seen = self.seen.lock();
        for (tmux, rules) in m {
            let Some(l) = live.iter().find(|l| l.tmux == tmux) else { continue };
            let d = crate::accounts::dir(&l.account).join("projects").join(crate::accounts::slug(&l.cwd));
            let Some((_, f)) = crate::accounts::newest_jsonl(&d) else { continue };
            match seen.insert(tmux.clone(), f.clone()) {
                Some(old) if old != f => out.push((tmux, text(&rules))),
                _ => {}
            }
        }
        out
    }
}

fn text(rules: &[String]) -> String {
    let mut s = String::from("Standing rules from Minhaj (keep them for the rest of this session, no need to reply):");
    for r in rules {
        s += "\n- ";
        s += r;
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_and_digest() {
        let d = std::env::temp_dir().join(format!("bramble-knife-{}", std::process::id()));
        std::env::set_var("XDG_STATE_HOME", &d);
        let c = Cards::load();
        let card = c.post(AskCard { id: 0, from: "t".into(), title: "q".into(), body: bramble_proto::CardBody::Question { text: "?".into(), options: vec![], free: true }, at: 0 });
        assert!(card.id > 0 && card.at > 0);
        assert_eq!(Cards::load().open().len(), 1);
        c.answer(card.id).unwrap();
        assert!(c.answer(card.id).is_err());

        let done = vec![JobDone { id: 1, at: now(), what: "x".into(), ok: false, tail: String::new() }];
        let g = digest(0, &[], &done, 1, 2, vec!["a".into()]);
        assert_eq!(g.headline, "2 questions waiting, 1 agent needs you, 1 scheduled job failed");
        let _ = std::fs::remove_dir_all(&d);
    }
}
