//! v20: repos and worktrees under ~/work, the Orca way: main checkout plus
//! `~/work/.wt/REPO/NAME` worktrees on `bramble/NAME` branches.

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use bramble_proto::{RepoTrees, Worktree};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn work() -> PathBuf {
    let w = home().join("work");
    std::fs::canonicalize(&w).unwrap_or(w)
}

fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let o = Command::new("git").args(args).current_dir(dir).env("GIT_TERMINAL_PROMPT", "0").output().context("run git")?;
    if !o.status.success() {
        bail!("{}", String::from_utf8_lossy(&o.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

/// Main repos (a `.git` folder, not a worktree's `.git` file) at depth 1-2.
pub fn find_repos() -> Vec<PathBuf> {
    let mut out = vec![];
    let skip = |n: &str| n.starts_with('.') || n == "node_modules" || n == "target";
    let Ok(top) = std::fs::read_dir(work()) else { return out };
    let mut dirs: Vec<PathBuf> = top.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false) && !skip(&e.file_name().to_string_lossy())).map(|e| e.path()).collect();
    dirs.sort();
    for d in dirs {
        if d.join(".git").is_dir() {
            out.push(d);
            continue;
        }
        let Ok(sub) = std::fs::read_dir(&d) else { continue };
        let mut subs: Vec<PathBuf> = sub.flatten().filter(|e| e.file_type().map(|t| t.is_dir()).unwrap_or(false) && !skip(&e.file_name().to_string_lossy())).map(|e| e.path()).filter(|p| p.join(".git").is_dir()).collect();
        subs.sort();
        out.extend(subs);
    }
    out
}

/// The main worktree for any path inside a repo or one of its worktrees.
pub fn root(repo: &str) -> Result<PathBuf> {
    let p = if let Some(r) = repo.strip_prefix("~/") { home().join(r) } else { PathBuf::from(repo) };
    let common = git(&p, &["rev-parse", "--path-format=absolute", "--git-common-dir"]).with_context(|| format!("{repo} is not a git repo"))?;
    let common = PathBuf::from(common.trim());
    let top = if common.file_name().map(|n| n == ".git").unwrap_or(false) { common.parent().unwrap().to_path_buf() } else { bail!("{repo}: bare repos aren't supported") };
    let top = std::fs::canonicalize(&top)?;
    if !top.starts_with(std::fs::canonicalize(home()).unwrap_or_else(|_| home())) {
        bail!("refused: {} is outside $HOME", top.display());
    }
    Ok(top)
}

pub fn list(root: &Path) -> Result<RepoTrees> {
    let out = git(root, &["worktree", "list", "--porcelain"])?;
    let mut wts = vec![];
    for block in out.split("\n\n").filter(|b| !b.trim().is_empty()) {
        let mut w = Worktree { path: String::new(), branch: String::new(), head: String::new(), main: wts.is_empty(), locked: false, prunable: false };
        for l in block.lines() {
            let (k, v) = l.split_once(' ').unwrap_or((l, ""));
            match k {
                "worktree" => w.path = v.to_string(),
                "HEAD" => w.head = v.chars().take(12).collect(),
                "branch" => w.branch = v.trim_start_matches("refs/heads/").to_string(),
                "locked" => w.locked = true,
                "prunable" => w.prunable = true,
                _ => {}
            }
        }
        wts.push(w);
    }
    Ok(RepoTrees { root: root.display().to_string(), worktrees: wts })
}

pub fn all() -> Vec<RepoTrees> {
    find_repos().iter().filter_map(|r| list(r).ok()).collect()
}

fn clean(name: &str) -> Result<String> {
    let n: String = name.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '-' }).collect();
    let n = n.trim_matches(|c| c == '-' || c == '.').to_string();
    if n.is_empty() || n.len() > 64 {
        bail!("bad worktree name {name:?}");
    }
    Ok(n)
}

/// Returns the new worktree's path.
pub fn add(repo: &str, name: &str, base: &str) -> Result<String> {
    let root = root(repo)?;
    let name = clean(name)?;
    let rname = root.file_name().context("repo name")?.to_string_lossy().to_string();
    let path = work().join(".wt").join(&rname).join(&name);
    if path.exists() {
        bail!("{} already exists", path.display());
    }
    if base.starts_with('-') {
        bail!("bad base {base:?}");
    }
    std::fs::create_dir_all(path.parent().unwrap())?;
    let branch = format!("bramble/{name}");
    let p = path.display().to_string();
    let mut args = vec!["worktree", "add", "-b", &branch, &p];
    if !base.is_empty() {
        args.push("--");
        args.push(base);
    }
    git(&root, &args)?;
    Ok(p)
}

/// Returns a short report.
pub fn remove(repo: &str, path: &str, force: bool) -> Result<String> {
    let root = root(repo)?;
    let r = list(&root)?;
    let want = std::fs::canonicalize(path).map(|p| p.display().to_string()).unwrap_or_else(|_| path.to_string());
    let Some(w) = r.worktrees.iter().find(|w| w.path == want || w.path == path) else { bail!("{path} is not a worktree of {}", root.display()) };
    if w.main {
        bail!("refused: that's the main worktree");
    }
    let mut msg = vec![];
    // Close the sessions working in it first, or git refuses (and they'd be orphaned).
    let killed = crate::tmux::kill_under(&w.path);
    if !killed.is_empty() {
        msg.push(format!("closed {}", killed.join(", ")));
    }
    let mut args = vec!["worktree", "remove"];
    if force {
        args.push("--force");
    }
    args.push(&w.path);
    git(&root, &args)?;
    msg.push(format!("removed {}", w.path));
    if !w.branch.is_empty() {
        match git(&root, &["branch", "-d", "--", &w.branch]) {
            Ok(_) => msg.push(format!("deleted branch {}", w.branch)),
            Err(e) => msg.push(format!("kept branch {} ({})", w.branch, e.to_string().lines().next().unwrap_or(""))),
        }
    }
    Ok(msg.join("; "))
}
