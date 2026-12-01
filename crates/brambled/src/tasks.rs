//! Tasks: one goal = one git worktree on its own branch + a lead agent.
//! You review the diff (with line notes that go back to the lead), then
//! commit, open a PR, merge or discard. Nothing touches your checkout until
//! you merge.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use bramble_proto::{
    AgentStatus, FileDiff, Hunk, LineNote, RunInfo, TaskAction, TaskInfo, TaskState,
};
use parking_lot::Mutex;

#[derive(Default)]
pub struct Tasks {
    pub list: Mutex<Vec<TaskInfo>>,
}

fn state_file() -> PathBuf {
    let base = std::env::var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state")
        });
    base.join("bramble/tasks.json")
}

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

pub fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .context("git")?;
    if !out.status.success() {
        bail!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn slug(title: &str) -> String {
    let s: String = title
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let s: Vec<&str> = s.split('-').filter(|p| !p.is_empty()).take(5).collect();
    let s = s.join("-");
    if s.is_empty() {
        "task".into()
    } else {
        s
    }
}

impl Tasks {
    pub fn load() -> Self {
        let list = std::fs::read(state_file())
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Tasks {
            list: Mutex::new(list),
        }
    }

    fn save(&self) {
        let p = state_file();
        let _ = std::fs::create_dir_all(p.parent().unwrap());
        if let Ok(b) = serde_json::to_vec_pretty(&*self.list.lock()) {
            let _ = std::fs::write(p, b);
        }
    }

    pub fn snapshot(&self) -> Vec<TaskInfo> {
        self.list.lock().clone()
    }

    pub fn get(&self, id: u32) -> Option<TaskInfo> {
        self.list.lock().iter().find(|t| t.id == id).cloned()
    }

    /// Make the worktree; the caller starts the lead and calls `attach_run`.
    pub fn create(&self, repo: &str, title: &str) -> Result<TaskInfo> {
        let repo_path = PathBuf::from(repo);
        let top = git(&repo_path, &["rev-parse", "--show-toplevel"])?
            .trim()
            .to_string();
        let top = PathBuf::from(top);
        let base = git(&top, &["rev-parse", "--abbrev-ref", "HEAD"])?
            .trim()
            .to_string();
        let id = self.list.lock().iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let name = top
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "repo".into());
        let s = format!("{}-{id}", slug(title));
        let wt = home().join("work/.wt").join(&name).join(&s);
        let branch = format!("bramble/{s}");
        std::fs::create_dir_all(wt.parent().unwrap())?;
        git(
            &top,
            &[
                "worktree",
                "add",
                "-b",
                &branch,
                &wt.to_string_lossy(),
                "HEAD",
            ],
        )?;
        let t = TaskInfo {
            id,
            title: title.to_string(),
            repo: top.to_string_lossy().into_owned(),
            worktree: wt.to_string_lossy().into_owned(),
            branch,
            base,
            state: TaskState::Working,
            runs: vec![],
            added: 0,
            removed: 0,
            files: 0,
            created_at: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0),
        };
        self.list.lock().push(t.clone());
        self.save();
        Ok(t)
    }

    pub fn attach_run(&self, task: u32, run: u32) {
        if let Some(t) = self.list.lock().iter_mut().find(|t| t.id == task) {
            t.runs.push(run);
        }
        self.save();
    }

    /// Recompute states from runs and diff stats. Returns true if anything changed.
    pub fn refresh(&self, runs: &[RunInfo]) -> bool {
        let mut changed = false;
        let mut list = self.list.lock();
        for t in list.iter_mut() {
            if matches!(t.state, TaskState::Merged | TaskState::Discarded) {
                continue;
            }
            let mine: Vec<&RunInfo> = runs.iter().filter(|r| t.runs.contains(&r.id)).collect();
            let state = if mine.iter().any(|r| r.status == AgentStatus::NeedsYou) {
                TaskState::NeedsYou
            } else if mine
                .iter()
                .any(|r| r.alive && r.status == AgentStatus::Working)
            {
                TaskState::Working
            } else {
                TaskState::Review
            };
            let (a, r, f) =
                diff_stat(Path::new(&t.worktree), &t.base).unwrap_or((t.added, t.removed, t.files));
            if state != t.state || (a, r, f) != (t.added, t.removed, t.files) {
                t.state = state;
                t.added = a;
                t.removed = r;
                t.files = f;
                changed = true;
            }
        }
        drop(list);
        if changed {
            self.save();
        }
        changed
    }

    pub fn diff(&self, id: u32) -> Result<Vec<FileDiff>> {
        let t = self.get(id).context("no such task")?;
        let wt = Path::new(&t.worktree);
        intent_to_add(wt);
        let text = git(wt, &["diff", "--no-color", "--no-ext-diff", "-U3", &t.base])?;
        Ok(parse_diff(&text))
    }

    pub fn action(&self, id: u32, action: TaskAction) -> Result<String> {
        let t = self.get(id).context("no such task")?;
        let wt = Path::new(&t.worktree);
        let repo = Path::new(&t.repo);
        let msg = match action {
            TaskAction::Commit => {
                git(wt, &["add", "-A"])?;
                if git(wt, &["diff", "--cached", "--quiet"]).is_ok() {
                    return Ok("nothing to commit".into());
                }
                git(wt, &["commit", "-q", "-m", &t.title])?;
                "committed".into()
            }
            TaskAction::PullRequest => {
                git(wt, &["push", "-q", "-u", "origin", &t.branch])?;
                let out = Command::new("gh")
                    .current_dir(wt)
                    .args([
                        "pr", "create", "--fill", "--head", &t.branch, "--base", &t.base,
                    ])
                    .output()?;
                if !out.status.success() {
                    bail!(
                        "gh pr create: {}",
                        String::from_utf8_lossy(&out.stderr).trim()
                    );
                }
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            }
            TaskAction::Merge => {
                if !git(wt, &["status", "--porcelain"])?.trim().is_empty() {
                    bail!("commit the task first");
                }
                let cur = git(repo, &["rev-parse", "--abbrev-ref", "HEAD"])?
                    .trim()
                    .to_string();
                if cur != t.base {
                    bail!("your checkout is on {cur}, not {}", t.base);
                }
                if !git(repo, &["status", "--porcelain", "--untracked-files=no"])?
                    .trim()
                    .is_empty()
                {
                    bail!("your checkout has uncommitted changes");
                }
                git(
                    repo,
                    &[
                        "merge",
                        "--no-ff",
                        "-q",
                        "-m",
                        &format!("Merge: {}", t.title),
                        &t.branch,
                    ],
                )?;
                git(repo, &["worktree", "remove", &t.worktree])?;
                git(repo, &["branch", "-q", "-d", &t.branch])?;
                self.set_state(id, TaskState::Merged);
                format!("merged into {}", t.base)
            }
            TaskAction::Discard => {
                let _ = git(repo, &["worktree", "remove", "--force", &t.worktree]);
                let _ = git(repo, &["branch", "-q", "-D", &t.branch]);
                self.set_state(id, TaskState::Discarded);
                "discarded".into()
            }
        };
        Ok(msg)
    }

    fn set_state(&self, id: u32, s: TaskState) {
        if let Some(t) = self.list.lock().iter_mut().find(|t| t.id == id) {
            t.state = s;
        }
        self.save();
    }
}

/// Make new files show up in `git diff` without staging their content.
fn intent_to_add(wt: &Path) {
    if let Ok(out) = git(wt, &["ls-files", "--others", "--exclude-standard", "-z"]) {
        let files: Vec<&str> = out.split('\0').filter(|f| !f.is_empty()).collect();
        if !files.is_empty() {
            let mut args = vec!["add", "-N", "--"];
            args.extend(files);
            let _ = git(wt, &args);
        }
    }
}

fn diff_stat(wt: &Path, base: &str) -> Result<(u32, u32, u32)> {
    intent_to_add(wt);
    let out = git(wt, &["diff", "--numstat", base])?;
    let (mut a, mut r, mut f) = (0, 0, 0);
    for l in out.lines() {
        let mut p = l.split('\t');
        a += p.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
        r += p.next().and_then(|x| x.parse::<u32>().ok()).unwrap_or(0);
        f += 1;
    }
    Ok((a, r, f))
}

pub fn parse_diff(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("diff --git a/") {
            let path = rest
                .rsplit_once(" b/")
                .map(|(_, b)| b)
                .unwrap_or(rest)
                .to_string();
            files.push(FileDiff {
                path,
                added: 0,
                removed: 0,
                hunks: vec![],
            });
            continue;
        }
        let Some(f) = files.last_mut() else { continue };
        if line.starts_with("@@") {
            f.hunks.push(Hunk {
                header: line.to_string(),
                lines: vec![],
            });
            continue;
        }
        let Some(h) = f.hunks.last_mut() else {
            continue;
        };
        let (tag, body) = match line.chars().next() {
            Some('+') => {
                f.added += 1;
                ('+', &line[1..])
            }
            Some('-') => {
                f.removed += 1;
                ('-', &line[1..])
            }
            Some(' ') => (' ', &line[1..]),
            _ => continue, // "\ No newline at end of file"
        };
        h.lines.push((tag, body.to_string()));
    }
    files
}

/// One message for the lead from line notes.
pub fn review_prompt(notes: &[LineNote]) -> String {
    let mut s = String::from("Review notes on your changes. Address each, then stop:\n");
    for n in notes {
        s.push_str(&format!("\n- {}:{} — {}", n.path, n.line, n.text));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses() {
        let d = "diff --git a/x.rs b/x.rs\nindex 1..2\n--- a/x.rs\n+++ b/x.rs\n@@ -1,2 +1,2 @@\n a\n-b\n+c\n";
        let f = parse_diff(d);
        assert_eq!(f.len(), 1);
        assert_eq!((f[0].added, f[0].removed), (1, 1));
        assert_eq!(f[0].hunks[0].lines.len(), 3);
        assert_eq!(slug("Fix the Login bug!"), "fix-the-login-bug");
    }
}
