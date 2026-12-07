//! v33 "swiss knife": extension library, beam drop folder, ask cards, the
//! night scheduler and the per-task extras (prompt, lead status).
//! Everything here is small on purpose; state lives in ~/.local/state/bramble.

use anyhow::{bail, Context, Result};
use bramble_proto::{AskCard, BeamFile, Digest, DigestTask, ExtFile, Job, JobDone, RailSet, Role, RunInfo, Scheduled, TaskExtra, TaskInfo, TaskState};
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
    /// v34: finished jobs, newest last, at most 100 (done.json).
    done: Mutex<Vec<JobDone>>,
}

impl Schedule {
    pub fn load() -> Self {
        let list = std::fs::read(state("schedule.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let done = std::fs::read(state("done.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Schedule { list: Mutex::new(list), done: Mutex::new(done) }
    }
    /// v34: record a finished job.
    pub fn finish(&self, d: JobDone) {
        let mut v = self.done.lock();
        v.push(d);
        let n = v.len();
        if n > 100 {
            v.drain(..n - 100);
        }
        let p = state("done.json");
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec_pretty(&*v) {
            let _ = std::fs::write(p, b);
        }
    }
    /// v34: finished jobs, newest first.
    pub fn done(&self) -> Vec<JobDone> {
        self.done.lock().iter().rev().cloned().collect()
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
        // never reuse an id, so a JobDone always names one job
        let done_max = self.done.lock().iter().map(|d| d.id).max().unwrap_or(0);
        let id = v.iter().map(|s| s.id).max().unwrap_or(0).max(done_max) + 1;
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
/// in ~/.local/state/bramble/runs/<id>.log (also appended to schedule.log when
/// it ends). `on_exit(ok, tail)` runs on a watcher thread when the command exits.
pub fn spawn_run(id: u64, cwd: &str, cmd: &str, on_exit: impl FnOnce(bool, String) + Send + 'static) -> Result<u32> {
    use std::os::unix::process::CommandExt;
    let p = state(&format!("runs/{id}.log"));
    let _ = std::fs::create_dir_all(p.parent().unwrap());
    let out = std::fs::File::create(&p)?;
    let err = out.try_clone()?;
    let mut child = std::process::Command::new("bash")
        .args(["-lc", cmd])
        .current_dir(cwd)
        .stdin(std::process::Stdio::null())
        .stdout(out)
        .stderr(err)
        .process_group(0)
        .spawn()?;
    let pid = child.id();
    std::thread::spawn(move || {
        let ok = child.wait().map(|s| s.success()).unwrap_or(false);
        let all = std::fs::read(&p).unwrap_or_default();
        let t = tail(&String::from_utf8_lossy(&all), 20, 4096);
        log(&format!("#{id} exited {}: {}", if ok { "ok" } else { "FAILED" }, t.lines().last().unwrap_or("")));
        on_exit(ok, t);
    });
    Ok(pid)
}

/// Last `lines` lines, at most `max` bytes, home dir shown as `~`.
pub fn tail(s: &str, lines: usize, max: usize) -> String {
    let v: Vec<&str> = s.trim_end().lines().collect();
    let mut t = v[v.len().saturating_sub(lines)..].join("\n");
    if t.len() > max {
        let mut cut = t.len() - max;
        while !t.is_char_boundary(cut) {
            cut += 1;
        }
        t = t[cut..].to_string();
    }
    unhome(&t)
}

/// Replace the home directory with `~` (no absolute paths in what clients show).
pub fn unhome(s: &str) -> String {
    let h = home();
    let h = h.to_string_lossy();
    if h.len() > 1 { s.replace(&*h, "~") } else { s.to_string() }
}

/// Last two folders of a path: `/home/x/work/bramble` -> `work/bramble`.
pub fn short(p: &str) -> String {
    let v: Vec<&str> = p.split('/').filter(|s| !s.is_empty()).collect();
    v[v.len().saturating_sub(2)..].join("/")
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

        // v34: a Run job reports its exit and tail; ids are never reused
        let (tx, rx) = std::sync::mpsc::channel();
        spawn_run(a.id, "/", "echo one; echo two; exit 3", move |ok, t| tx.send((ok, t)).unwrap()).unwrap();
        let (ok, t) = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(!ok);
        assert_eq!(t, "one\ntwo");
        s.finish(JobDone { id: 50, at: now(), what: "x".into(), ok, tail: t });
        assert_eq!(Schedule::load().done()[0].id, 50);
        assert!(s.add(now() + 60, Job::Tell { tmux: "x".into(), text: "y".into() }, "t").unwrap().id > 50);
        let g = digest(0, &[], &s.done(), 1, 2, vec!["a".into()]);
        assert_eq!(g.headline, "2 questions waiting, 1 agent needs you, 1 scheduled job failed");
        assert_eq!(short("/home/x/work/bramble/"), "work/bramble");
        let _ = std::fs::remove_dir_all(&d);
    }
}
