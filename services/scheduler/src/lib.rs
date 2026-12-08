//! The scheduler service: jobs that run at a set time (start a task, tell an
//! agent, run a command), their results, and the small path helpers they need.
//! Stage 1 of docs/SERVICES.md: a library crate linked into brambled; it
//! depends on bramble-proto only. State lives in ~/.local/state/bramble.

use anyhow::{bail, Context, Result};
use bramble_proto::{Job, JobDone, Scheduled};
use parking_lot::Mutex;
use std::path::PathBuf;

pub fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

pub fn state(name: &str) -> PathBuf {
    let base = std::env::var("XDG_STATE_HOME").map(PathBuf::from).unwrap_or_else(|_| home().join(".local/state"));
    base.join("bramble").join(name)
}

pub fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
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


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schedule_due_done_and_run() {
        let d = std::env::temp_dir().join(format!("bramble-sched-{}", std::process::id()));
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

        let (tx, rx) = std::sync::mpsc::channel();
        spawn_run(a.id, "/", "echo one; echo two; exit 3", move |ok, t| tx.send((ok, t)).unwrap()).unwrap();
        let (ok, t) = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
        assert!(!ok);
        assert_eq!(t, "one\ntwo");
        s.finish(JobDone { id: 50, at: now(), what: "x".into(), ok, tail: t });
        assert_eq!(Schedule::load().done()[0].id, 50);
        assert!(s.add(now() + 60, Job::Tell { tmux: "x".into(), text: "y".into() }, "t").unwrap().id > 50);
        assert_eq!(short("/home/x/work/bramble/"), "work/bramble");
        let _ = std::fs::remove_dir_all(&d);
    }
}
