//! v7: git status / diff / stage / commit / push for the workspace changes
//! strip, and repo file search for the palette.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use bramble_proto::{FileDiff, GitFile, GitInfo, GitOp, SearchHit};

use crate::tasks::{git, parse_diff};

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}

/// The repo root for `repo`; must be a git work tree under $HOME.
pub fn root(repo: &str) -> Result<PathBuf> {
    let p = if let Some(r) = repo.strip_prefix("~/") {
        home().join(r)
    } else {
        PathBuf::from(repo)
    };
    let top = git(&p, &["rev-parse", "--show-toplevel"])
        .with_context(|| format!("{repo} is not a git repo"))?;
    let top = PathBuf::from(top.trim());
    if !top.starts_with(std::fs::canonicalize(home()).unwrap_or_else(|_| home())) {
        bail!("refused: {} is outside $HOME", top.display());
    }
    Ok(top)
}

fn paths_ok(paths: &[String]) -> Result<()> {
    for p in paths {
        if p.is_empty()
            || p.starts_with('-')
            || Path::new(p).is_absolute()
            || p.split('/').any(|c| c == "..")
        {
            bail!("bad path {p:?}");
        }
    }
    Ok(())
}

pub fn status(repo: &str) -> Result<GitInfo> {
    let top = root(repo)?;
    let out = git(
        &top,
        &[
            "status",
            "--porcelain=v1",
            "-b",
            "-z",
            "--untracked-files=all",
        ],
    )?;
    let mut info = GitInfo {
        repo: top.display().to_string(),
        branch: String::new(),
        upstream: String::new(),
        ahead: 0,
        behind: 0,
        files: vec![],
    };
    let mut it = out.split('\0').filter(|s| !s.is_empty());
    while let Some(e) = it.next() {
        if let Some(h) = e.strip_prefix("## ") {
            // "main...origin/main [ahead 1, behind 2]" | "No commits yet on x" | "HEAD (no branch)"
            let (names, rest) = h
                .split_once(" [")
                .map(|(a, b)| (a, b.trim_end_matches(']')))
                .unwrap_or((h, ""));
            let (b, u) = names.split_once("...").unwrap_or((names, ""));
            info.branch = b.trim_start_matches("No commits yet on ").to_string();
            info.upstream = u.to_string();
            for part in rest.split(", ") {
                if let Some(n) = part.strip_prefix("ahead ") {
                    info.ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix("behind ") {
                    info.behind = n.parse().unwrap_or(0);
                }
            }
            continue;
        }
        let mut c = e.chars();
        let (x, y) = (c.next().unwrap_or(' '), c.next().unwrap_or(' '));
        let path = e.get(3..).unwrap_or("").to_string();
        if x == 'R' || x == 'C' {
            it.next(); // rename source
        }
        info.files.push(GitFile {
            path,
            staged: x,
            unstaged: y,
            added: 0,
            removed: 0,
        });
    }
    // Line counts vs HEAD (staged + unstaged); untracked: count lines.
    let mut counts: HashMap<String, (u32, u32)> = HashMap::new();
    if let Ok(ns) = git(&top, &["diff", "HEAD", "--numstat", "--no-renames"]) {
        for l in ns.lines() {
            let f: Vec<&str> = l.splitn(3, '\t').collect();
            if f.len() == 3 {
                counts.insert(
                    f[2].to_string(),
                    (f[0].parse().unwrap_or(0), f[1].parse().unwrap_or(0)),
                );
            }
        }
    }
    for f in &mut info.files {
        if let Some(&(a, r)) = counts.get(&f.path) {
            (f.added, f.removed) = (a, r);
        } else if f.staged == '?' {
            let n = std::fs::read(top.join(&f.path))
                .map(|b| {
                    if b.contains(&0) {
                        0
                    } else {
                        b.iter().filter(|&&c| c == b'\n').count() as u32
                    }
                })
                .unwrap_or(0);
            f.added = n;
        }
    }
    Ok(info)
}

pub fn diff(repo: &str, path: &str, staged: bool) -> Result<Option<FileDiff>> {
    let top = root(repo)?;
    paths_ok(&[path.to_string()])?;
    let tracked = git(&top, &["ls-files", "--error-unmatch", "--", path]).is_ok();
    let text = if !tracked && !staged {
        // exit code 1 means "differs", so call it directly.
        let out = Command::new("git")
            .arg("-C")
            .arg(&top)
            .args(["diff", "--no-index", "--", "/dev/null", path])
            .output()?;
        String::from_utf8_lossy(&out.stdout).into_owned()
    } else if staged {
        git(&top, &["diff", "--cached", "--", path])?
    } else {
        git(&top, &["diff", "--", path])?
    };
    Ok(parse_diff(&text).into_iter().next())
}

pub fn act(repo: &str, op: GitOp) -> Result<String> {
    let top = root(repo)?;
    Ok(match op {
        GitOp::Stage(p) => {
            paths_ok(&p)?;
            let mut a = vec!["add", "--"];
            a.extend(p.iter().map(String::as_str));
            git(&top, &a)?;
            format!("staged {}", p.len())
        }
        GitOp::StageAll => {
            git(&top, &["add", "-A"])?;
            "staged all".into()
        }
        GitOp::Unstage(p) => {
            paths_ok(&p)?;
            let mut a = vec!["restore", "--staged", "--"];
            a.extend(p.iter().map(String::as_str));
            git(&top, &a)?;
            format!("unstaged {}", p.len())
        }
        GitOp::Commit { message } => {
            if message.trim().is_empty() {
                bail!("empty commit message");
            }
            git(&top, &["commit", "-m", &message])?;
            let h = git(&top, &["log", "-1", "--format=%h %s"])?;
            format!("committed {}", h.trim())
        }
        GitOp::Push => {
            // Plain push only; set upstream the first time. Never --force.
            let b = git(&top, &["rev-parse", "--abbrev-ref", "HEAD"])?;
            let b = b.trim();
            if git(&top, &["rev-parse", "--abbrev-ref", "@{u}"]).is_ok() {
                git(&top, &["push"])?;
            } else {
                git(&top, &["push", "-u", "origin", b])?;
            }
            format!("pushed {b}")
        }
        GitOp::Pull => {
            git(&top, &["pull", "--ff-only"])?;
            "pulled (fast-forward)".into()
        }
    })
}

pub fn search(
    root_dir: &str,
    query: &str,
    content: bool,
    max: u16,
) -> Result<(String, Vec<SearchHit>, bool)> {
    let r = if let Some(x) = root_dir.strip_prefix("~/") {
        home().join(x)
    } else if root_dir.is_empty() || root_dir == "~" {
        home()
    } else {
        PathBuf::from(root_dir)
    };
    let max = max.clamp(1, 1000) as usize;
    let q = query.trim();
    if q.is_empty() {
        return Ok((r.display().to_string(), vec![], false));
    }
    let mut hits = Vec::new();
    if content {
        let out = Command::new("rg")
            .current_dir(&r)
            .args([
                "--line-number",
                "--no-heading",
                "--color=never",
                "--smart-case",
                "--max-columns=200",
                "--max-count=5",
                "--fixed-strings",
                "--",
                q,
            ])
            .output()
            .context("rg")?;
        for l in String::from_utf8_lossy(&out.stdout).lines() {
            let mut f = l.splitn(3, ':');
            let (Some(p), Some(n), Some(t)) = (f.next(), f.next(), f.next()) else {
                continue;
            };
            hits.push(SearchHit {
                path: p.to_string(),
                line: n.parse().ok(),
                text: t.trim().to_string(),
            });
            if hits.len() > max {
                break;
            }
        }
    } else {
        // Fuzzy-ish: every query char in order, ranked by how tight the match is.
        let fd = if Path::new("/usr/bin/fdfind").exists() {
            "fdfind"
        } else {
            "fd"
        };
        let out = Command::new(fd)
            .current_dir(&r)
            .args([
                "--type",
                "f",
                "--hidden",
                "--exclude",
                ".git",
                "--max-results",
                "20000",
            ])
            .output()
            .context("fd")?;
        let ql: Vec<char> = q
            .to_lowercase()
            .chars()
            .filter(|c| !c.is_whitespace())
            .collect();
        let mut scored: Vec<(usize, String)> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|p| {
                let pl = p.to_lowercase();
                let mut pos = 0usize;
                let mut first = None;
                for &c in &ql {
                    let i = pl[pos..].find(c)? + pos;
                    first.get_or_insert(i);
                    pos = i + c.len_utf8();
                }
                // tighter span and match in the file name rank higher
                let name_bonus = if pl
                    .rsplit('/')
                    .next()
                    .unwrap_or("")
                    .contains(&q.to_lowercase())
                {
                    0
                } else {
                    1000
                };
                Some((
                    name_bonus + (pos - first.unwrap_or(0)) + p.len() / 8,
                    p.to_string(),
                ))
            })
            .collect();
        scored.sort();
        hits = scored
            .into_iter()
            .take(max + 1)
            .map(|(_, p)| SearchHit {
                path: p,
                line: None,
                text: String::new(),
            })
            .collect();
    }
    let truncated = hits.len() > max;
    hits.truncate(max);
    Ok((r.display().to_string(), hits, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_and_search_on_this_repo() {
        let here = env!("CARGO_MANIFEST_DIR");
        let s = status(here).unwrap();
        assert!(!s.branch.is_empty());
        let (_, hits, _) = search(here, "gitops", false, 10).unwrap();
        assert!(hits.iter().any(|h| h.path.ends_with("gitops.rs")));
        let (_, hits, _) = search(here, "fn search(", true, 10).unwrap();
        assert!(hits.iter().any(|h| h.line.is_some()));
        assert!(paths_ok(&["../x".into()]).is_err());
        assert!(act(
            here,
            GitOp::Commit {
                message: " ".into()
            }
        )
        .is_err());
    }
}
