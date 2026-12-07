//! v33 "swiss knife": extension library, beam drop folder, ask cards, the
//! night scheduler and the per-task extras (prompt, lead status).
//! Everything here is small on purpose; state lives in ~/.local/state/bramble.

use anyhow::{bail, Context, Result};
use bramble_proto::{AskCard, BeamFile, ExtFile, Job, RailSet, Role, RunInfo, Scheduled, TaskExtra, TaskInfo};
use parking_lot::Mutex;
use std::collections::HashMap;
use std::path::PathBuf;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

fn state(name: &str) -> PathBuf {
    let base = std::env::var("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".local/state"));
    base.join("bramble").join(name)
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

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

// ---- night scheduler ----

#[derive(Default)]
pub struct Schedule {
    list: Mutex<Vec<Scheduled>>,
}

impl Schedule {
    pub fn load() -> Self {
        let list = std::fs::read(state("schedule.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Schedule { list: Mutex::new(list) }
    }
    fn save(&self, v: &[Scheduled]) {
        let p = state("schedule.json");
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec_pretty(v) {
            let _ = std::fs::write(p, b);
        }
    }
    pub fn list(&self) -> Vec<Scheduled> {
        let mut v = self.list.lock().clone();
        v.sort_by_key(|s| (s.at, s.id));
        v
    }
    pub fn add(&self, at: u64, job: Job, by: &str) -> Result<Scheduled> {
        match &job {
            Job::Task { repo, title, .. } if repo.trim().is_empty() || title.trim().is_empty() => bail!("a task needs a repo and a title"),
            Job::Tell { tmux, text } if tmux.trim().is_empty() || text.trim().is_empty() => bail!("a tell needs a tmux session and text"),
            Job::Run { cwd, cmd } if cmd.trim().is_empty() || !std::path::Path::new(cwd).is_dir() => bail!("a run needs a command and an existing cwd"),
            _ => {}
        }
        if at + 60 < now() {
            bail!("that time is in the past");
        }
        let mut v = self.list.lock();
        if v.len() >= 200 {
            bail!("200 jobs scheduled already");
        }
        let id = v.iter().map(|s| s.id).max().unwrap_or(0) + 1;
        let s = Scheduled { id, at, job, by: by.to_string() };
        v.push(s.clone());
        self.save(&v);
        Ok(s)
    }
    pub fn remove(&self, id: u64) -> Result<Scheduled> {
        let mut v = self.list.lock();
        let i = v.iter().position(|s| s.id == id).with_context(|| format!("no scheduled job {id}"))?;
        let s = v.remove(i);
        self.save(&v);
        Ok(s)
    }
    /// Take every job that is due.
    pub fn due(&self) -> Vec<Scheduled> {
        let t = now();
        let mut v = self.list.lock();
        let (due, keep): (Vec<_>, Vec<_>) = v.drain(..).partition(|s| s.at <= t);
        *v = keep;
        if !due.is_empty() {
            self.save(&v);
        }
        due
    }
}

/// Append a line to ~/.local/state/bramble/schedule.log.
pub fn log(line: &str) {
    use std::io::Write;
    let p = state("schedule.log");
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
        let _ = writeln!(f, "{} {line}", now());
    }
}

/// Start `bash -lc cmd` in `cwd`, detached in its own process group, output
/// appended to schedule.log. Returns the pid.
pub fn spawn_run(cwd: &str, cmd: &str) -> Result<u32> {
    use std::os::unix::process::CommandExt;
    let p = state("schedule.log");
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let out = std::fs::OpenOptions::new().create(true).append(true).open(&p)?;
    let err = out.try_clone()?;
    let child = std::process::Command::new("bash")
        .args(["-lc", cmd])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn()?;
    Ok(child.id())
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
    fn schedule_due_and_cards() {
        let d = std::env::temp_dir().join(format!("bramble-knife-{}", std::process::id()));
        std::env::set_var("XDG_STATE_HOME", &d);
        let s = Schedule::load();
        let j = Job::Tell { tmux: "x".into(), text: "hi".into() };
        let a = s.add(now(), j.clone(), "t").unwrap();
        let b = s.add(now() + 3600, j, "t").unwrap();
        assert!(s.add(1, Job::Tell { tmux: "x".into(), text: "y".into() }, "t").is_err());
        let due = s.due();
        assert_eq!(due.len(), 1);
        assert_eq!(due[0].id, a.id);
        assert_eq!(Schedule::load().list().len(), 1);
        s.remove(b.id).unwrap();
        assert!(s.list().is_empty());

        let c = Cards::load();
        let card = c.post(AskCard { id: 0, from: "t".into(), title: "q".into(), body: bramble_proto::CardBody::Question { text: "?".into(), options: vec![], free: true }, at: 0 });
        assert!(card.id > 0 && card.at > 0);
        assert_eq!(Cards::load().open().len(), 1);
        c.answer(card.id).unwrap();
        assert!(c.answer(card.id).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
