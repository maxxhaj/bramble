//! v28 Checkpoints: every time a Claude session starts a turn, snapshot the
//! work tree (`git stash create`, or HEAD when clean, pinned under
//! refs/bramble/cp/<id> so gc keeps it) and remember where its transcript
//! was. Restore puts the files back (after a safety checkpoint, without
//! moving HEAD or touching untracked files) and/or forks the conversation
//! to just before that prompt and resumes it in the same tmux pane.
//! Index: ~/.local/state/bramble/checkpoints.jsonl.

use anyhow::{bail, Context, Result};
use bramble_proto::{AgentKind, AgentStatus, Checkpoint, TmuxSession};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

const KEEP: usize = 600;

#[derive(Serialize, Deserialize, Clone)]
struct Rec {
    cp: Checkpoint,
    account: String,
    /// Transcript and how many of its lines came before the prompt.
    jsonl: String,
    lines: u64,
}

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    std::env::var_os("BRAMBLE_CHECKPOINTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/bramble/checkpoints.jsonl"))
}

fn load() -> Vec<Rec> {
    let Ok(f) = std::fs::File::open(path()) else { return vec![] };
    std::io::BufReader::new(f).lines().map_while(|l| l.ok()).filter_map(|l| serde_json::from_str(&l).ok()).collect()
}

fn append(r: &Rec) -> Result<()> {
    let p = path();
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d)?;
    }
    let all = load();
    if all.len() >= KEEP + 100 {
        // compact: keep the newest KEEP, drop the refs of the rest
        let cut = all.len() - KEEP;
        for old in &all[..cut] {
            let _ = git(&old.cp.cwd, &["update-ref", "-d", &format!("refs/bramble/cp/{}", old.cp.id)]);
        }
        let mut s = String::new();
        for x in &all[cut..] {
            s += &serde_json::to_string(x)?;
            s.push('\n');
        }
        std::fs::write(&p, s)?;
    }
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(&p)?;
    writeln!(f, "{}", serde_json::to_string(r)?)?;
    Ok(())
}

fn git(cwd: &str, args: &[&str]) -> Option<String> {
    let o = Command::new("git").args(args).current_dir(cwd).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

/// (HEAD, snapshot) of a work tree; None outside git.
fn snapshot(cwd: &str) -> Option<(String, String)> {
    let head = git(cwd, &["rev-parse", "HEAD"])?;
    let snap = git(cwd, &["stash", "create"]).filter(|s| !s.is_empty()).unwrap_or_else(|| head.clone());
    Some((head, snap))
}

/// The newest transcript of this session and the index of its last real
/// user prompt (lines before it, prompt text).
fn transcript(account: &str, cwd: &str) -> Option<(PathBuf, u64, String)> {
    let d = crate::accounts::dir(account).join("projects").join(crate::accounts::slug(cwd));
    let (_, p) = crate::accounts::newest_jsonl(&d)?;
    let f = std::fs::File::open(&p).ok()?;
    let mut at: Option<(u64, String)> = None;
    for (i, l) in std::io::BufReader::new(f).lines().map_while(|l| l.ok()).enumerate() {
        if !l.contains("\"type\":\"user\"") || l.contains("\"tool_result\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&l) else { continue };
        if v.get("isMeta").and_then(|x| x.as_bool()) == Some(true) || v.get("isSidechain").and_then(|x| x.as_bool()) == Some(true) {
            continue;
        }
        let c = v.pointer("/message/content");
        let text = match c {
            Some(serde_json::Value::String(s)) => s.clone(),
            Some(serde_json::Value::Array(a)) => a
                .iter()
                .filter(|b| b.get("type").and_then(|t| t.as_str()) == Some("text"))
                .filter_map(|b| b.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n"),
            _ => continue,
        };
        // Background-task events and reminders aren't prompts either; a real
        // prompt that carries them keeps only its own text.
        let text = strip_auto(&text);
        // local command echoes and caveats aren't prompts
        if text.is_empty() || text.starts_with("<local-command") || text.starts_with("<command-") {
            continue;
        }
        at = Some((i as u64, text));
    }
    let (n, text) = at?;
    Some((p, n, text))
}

/// Drop `<task-notification>` and `<system-reminder>` blocks (harness
/// events, not the human typing) and trim what is left.
fn strip_auto(text: &str) -> String {
    let mut s = text.to_string();
    for tag in ["task-notification", "system-reminder"] {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        while let Some(i) = s.find(&open) {
            match s[i..].find(&close) {
                Some(j) => s.replace_range(i..i + j + close.len(), ""),
                None => s.truncate(i),
            }
        }
    }
    s.trim().to_string()
}

#[test]
fn strip_auto_events() {
    assert_eq!(strip_auto("<task-notification>\n<id>x</id>\n</task-notification>"), "");
    assert_eq!(strip_auto("<system-reminder>r</system-reminder>\nfix the bug"), "fix the bug");
    assert_eq!(strip_auto("plain"), "plain");
}

fn next_id(all: &[Rec]) -> u64 {
    all.iter().map(|r| r.cp.id).max().unwrap_or(0) + 1
}

fn take(tmux: &str, cwd: &str, account: &str, prompt_override: Option<String>, pre: Option<(String, String)>) -> Option<Checkpoint> {
    let _g = LOCK.lock();
    let (head, snap) = pre.or_else(|| snapshot(cwd))?;
    let all = load();
    let id = next_id(&all);
    let tr = transcript(account, cwd);
    let prev = all.iter().rev().find(|r| r.cp.tmux == tmux && r.cp.cwd == cwd).map(|r| r.cp.snap.clone());
    let files = prev
        .and_then(|p| git(cwd, &["diff", "--name-only", &p, &snap]))
        .map(|s| s.lines().filter(|l| !l.is_empty()).count() as u32)
        .unwrap_or(0);
    let _ = git(cwd, &["update-ref", &format!("refs/bramble/cp/{id}"), &snap]);
    let prompt = prompt_override.or_else(|| tr.as_ref().map(|t| t.2.clone())).unwrap_or_default();
    let cp = Checkpoint {
        id,
        ts: crate::usage::now(),
        tmux: tmux.to_string(),
        cwd: cwd.to_string(),
        prompt: prompt.chars().take(200).collect(),
        head,
        snap,
        files,
        chat: tr.is_some(),
    };
    let r = Rec {
        cp: cp.clone(),
        account: account.to_string(),
        jsonl: tr.as_ref().map(|t| t.0.display().to_string()).unwrap_or_default(),
        lines: tr.map(|t| t.1).unwrap_or(0),
    };
    append(&r).ok()?;
    Some(cp)
}

/// Work-tree state when each Claude session last went idle: (cwd, head, snap).
/// A turn's edits can land before the next status poll sees it Working, so
/// "before this prompt" is the idle snapshot, not one taken at Working.
static IDLE: Mutex<Option<HashMap<String, (String, String, String)>>> = Mutex::new(None);

/// Feed every tmux snapshot change: Claude sessions that just went Working
/// get a checkpoint; ones that just went idle get their state remembered.
/// Blocking (git + pane scans).
pub fn on_change(prev: &[TmuxSession], next: &[TmuxSession]) -> Vec<Checkpoint> {
    let mut taken = vec![];
    let before: HashMap<&str, AgentStatus> = prev.iter().map(|t| (t.name.as_str(), t.status)).collect();
    let claude: Vec<&TmuxSession> = next.iter().filter(|t| t.agent == Some(AgentKind::Claude)).collect();
    let changed: Vec<&&TmuxSession> = claude.iter().filter(|t| before.get(t.name.as_str()) != Some(&t.status)).collect();
    if changed.is_empty() {
        return taken;
    }
    let live = crate::accounts::live();
    let who = |t: &TmuxSession| {
        let l = live.iter().find(|l| l.tmux == t.name);
        (
            l.map(|l| l.account.clone()).unwrap_or_else(|| "default".into()),
            l.map(|l| l.cwd.clone()).unwrap_or_else(|| t.cwd.clone()),
        )
    };
    for t in changed {
        let (acct, cwd) = who(t);
        if t.status == AgentStatus::Working {
            let pre = IDLE
                .lock()
                .get_or_insert_with(HashMap::new)
                .remove(&t.name)
                .filter(|(c, _, _)| *c == cwd)
                .map(|(_, h, s)| (h, s));
            taken.extend(take(&t.name, &cwd, &acct, None, pre));
        } else if let Some((h, s)) = snapshot(&cwd) {
            IDLE.lock().get_or_insert_with(HashMap::new).insert(t.name.clone(), (cwd, h, s));
        }
    }
    taken
}

pub fn list(tmux: &str) -> Vec<Checkpoint> {
    let mut v: Vec<Checkpoint> = load().into_iter().filter(|r| r.cp.tmux == tmux).map(|r| r.cp).collect();
    v.reverse();
    v.truncate(100);
    v
}

fn uuid() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/uuid").map(|s| s.trim().to_string()).unwrap_or_else(|_| format!("{:x}", crate::usage::now()))
}

/// Copy the first `lines` lines of a transcript into a new session file.
fn fork(src: &Path, lines: u64) -> Result<String> {
    let old = src.file_stem().context("bad transcript path")?.to_string_lossy().into_owned();
    let new = uuid();
    let f = std::fs::File::open(src).with_context(|| format!("transcript {} is gone", src.display()))?;
    let mut out = String::new();
    for l in std::io::BufReader::new(f).lines().take(lines as usize) {
        out += &l?.replace(&format!("\"sessionId\":\"{old}\""), &format!("\"sessionId\":\"{new}\""));
        out.push('\n');
    }
    if out.is_empty() {
        bail!("nothing to rewind to: the prompt was the first message");
    }
    std::fs::write(src.with_file_name(format!("{new}.jsonl")), out)?;
    Ok(new)
}

/// Blocking. A branch `name` holding the files as they were at checkpoint
/// `id`: one commit (the snapshot's tree) on top of the HEAD of that moment.
/// Nothing is checked out; the working tree is untouched.
pub fn branch(id: u64, name: &str) -> Result<String> {
    let r = load().into_iter().find(|r| r.cp.id == id).with_context(|| format!("no checkpoint {id}"))?;
    let cp = &r.cp;
    if cp.snap.is_empty() || cp.head.is_empty() {
        bail!("checkpoint {id} is not in a git repo");
    }
    if !Path::new(&cp.cwd).is_dir() {
        bail!("{} is gone", cp.cwd);
    }
    let name = name.trim();
    let ok = Command::new("git").args(["check-ref-format", "--branch", name]).current_dir(&cp.cwd).output()?;
    if name.is_empty() || !ok.status.success() {
        bail!("{name:?} is not a valid branch name");
    }
    let run = |args: &[&str]| -> Result<String> {
        let o = Command::new("git").args(args).current_dir(&cp.cwd).output()?;
        if !o.status.success() {
            bail!("git {}: {}", args[0], String::from_utf8_lossy(&o.stderr).trim());
        }
        Ok(String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    let commit = if cp.snap == cp.head {
        cp.head.clone()
    } else {
        let tree = format!("{}^{{tree}}", cp.snap);
        let msg = format!("checkpoint #{id} of {}: {}", cp.tmux, cp.prompt.lines().next().unwrap_or(""));
        run(&["-c", "user.name=bramble", "-c", "user.email=bramble@localhost", "commit-tree", &tree, "-p", &cp.head, "-m", &msg])?
    };
    run(&["branch", name, &commit])?;
    Ok(format!("branch {name} at checkpoint #{id} ({}) in {}", &commit[..8.min(commit.len())], cp.cwd))
}

/// Blocking.
pub fn restore(id: u64, code: bool, chat: bool) -> Result<String> {
    if !code && !chat {
        bail!("nothing to restore: pick code, chat or both");
    }
    let r = load().into_iter().find(|r| r.cp.id == id).with_context(|| format!("no checkpoint {id}"))?;
    let cp = &r.cp;
    let mut said = vec![];
    if code {
        if !Path::new(&cp.cwd).is_dir() {
            bail!("{} is gone", cp.cwd);
        }
        let safety = take(&cp.tmux, &cp.cwd, &r.account, Some(format!("(before restoring #{id})")), None)
            .context("couldn't snapshot the current files first")?;
        let o = Command::new("git")
            .args(["restore", &format!("--source={}", cp.snap), "--staged", "--worktree", "--", ":/"])
            .current_dir(&cp.cwd)
            .output()?;
        if !o.status.success() {
            bail!("git restore failed: {}", String::from_utf8_lossy(&o.stderr).trim());
        }
        said.push(format!("files back to #{id} (undo: checkpoint #{})", safety.id));
    }
    if chat {
        if r.jsonl.is_empty() {
            bail!("checkpoint {id} has no conversation to rewind");
        }
        let sid = fork(Path::new(&r.jsonl), r.lines)?;
        let tgt = format!("={}:", cp.tmux);
        let mut args: Vec<String> = vec![];
        let running = crate::tmux::exists(&cp.tmux);
        if running {
            args.extend(["respawn-pane".into(), "-k".into(), "-t".into(), tgt, "-c".into(), cp.cwd.clone()]);
            for (k, v) in crate::accounts::env_for(&r.account) {
                args.extend(["-e".into(), format!("{k}={v}")]);
            }
            args.extend(["claude".into(), "--resume".into(), sid.clone()]);
            let a: Vec<&str> = args.iter().map(String::as_str).collect();
            crate::accounts::tmux(&a).context("tmux respawn-pane failed")?;
            said.push(format!("chat rewound in {} (new session {})", cp.tmux, &sid[..8.min(sid.len())]));
        } else {
            let n = crate::tmux::create_env(
                &cp.tmux,
                &cp.cwd,
                &["claude".into(), "--resume".into(), sid.clone()],
                &crate::accounts::env_for(&r.account),
            )?;
            said.push(format!("chat rewound in new tmux {n}"));
        }
    }
    Ok(said.join("; "))
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn snapshot_restore_roundtrip() {
        let d = std::env::temp_dir().join(format!("bramble-cp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::env::set_var("BRAMBLE_CHECKPOINTS", d.join("cp.jsonl"));
        let w = d.join("repo");
        std::fs::create_dir_all(&w).unwrap();
        let ws = w.to_str().unwrap();
        let sh = |a: &[&str]| assert!(Command::new("git").args(a).current_dir(&w).output().unwrap().status.success(), "{a:?}");
        sh(&["init", "-q"]);
        sh(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "--allow-empty", "-m", "0"]);
        std::fs::write(w.join("a.txt"), "one\n").unwrap();
        sh(&["add", "a.txt"]);
        sh(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-q", "-m", "1"]);
        std::fs::write(w.join("a.txt"), "two\n").unwrap();
        let c1 = take("t1", ws, "default", Some("p1".into()), None).unwrap();
        assert_ne!(c1.snap, c1.head, "dirty tree gets a stash commit");
        std::fs::write(w.join("a.txt"), "three\n").unwrap();
        let c2 = take("t1", ws, "default", Some("p2".into()), None).unwrap();
        assert_eq!(c2.files, 1);
        assert_eq!(list("t1").iter().map(|c| c.id).collect::<Vec<_>>(), vec![c2.id, c1.id]);
        let msg = restore(c1.id, true, false).unwrap();
        assert!(msg.contains("undo"), "{msg}");
        assert_eq!(std::fs::read_to_string(w.join("a.txt")).unwrap(), "two\n");
        // undo via the safety checkpoint
        let safety = list("t1")[0].clone();
        restore(safety.id, true, false).unwrap();
        assert_eq!(std::fs::read_to_string(w.join("a.txt")).unwrap(), "three\n");
        // refs keep snapshots alive
        assert!(git(ws, &["rev-parse", &format!("refs/bramble/cp/{}", c1.id)]).is_some());
        std::fs::remove_dir_all(&d).ok();
    }
    #[test]
    fn fork_rewrites_session() {
        let d = std::env::temp_dir().join(format!("bramble-fork-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("old-id.jsonl");
        std::fs::write(&p, "{\"sessionId\":\"old-id\",\"n\":1}\n{\"sessionId\":\"old-id\",\"n\":2}\n{\"n\":3}\n").unwrap();
        let new = fork(&p, 2).unwrap();
        let s = std::fs::read_to_string(d.join(format!("{new}.jsonl"))).unwrap();
        assert_eq!(s.lines().count(), 2);
        assert!(s.contains(&new) && !s.contains("old-id"));
        assert!(fork(&p, 0).is_err());
        std::fs::remove_dir_all(&d).ok();
    }
}
