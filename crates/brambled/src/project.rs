//! v37: make a new project folder under ~/work (optionally a git repo with an
//! empty first commit, so worktrees work straight away).

use anyhow::{ensure, Result};
use std::process::Command;

fn ok_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && !s.starts_with(['.', '-']) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

pub fn new(name: &str, git: bool) -> Result<String> {
    let name = name.trim();
    ensure!(ok_name(name), "project names: letters, digits, . _ - (no spaces, no slashes)");
    let dir = bramble_scheduler::home().join("work").join(name);
    ensure!(!dir.exists(), "~/work/{name} already exists");
    std::fs::create_dir_all(&dir)?;
    if git {
        if let Err(e) = init(&dir) {
            let _ = std::fs::remove_dir_all(&dir); // only the folder we just made
            return Err(e);
        }
    }
    crate::audit::log("project", &format!("new ~/work/{name}{}", if git { " (git)" } else { "" }));
    Ok(format!("~/work/{name}"))
}

fn init(dir: &std::path::Path) -> Result<()> {
    {
        let run = |args: &[&str]| -> Result<()> {
            let mut c = Command::new("git");
            c.args(args).current_dir(dir);
            // no global identity on the VM: the first empty commit is signed "bramble"
            if !has_identity() {
                for (k, v) in [("GIT_AUTHOR_NAME", "bramble"), ("GIT_COMMITTER_NAME", "bramble"), ("GIT_AUTHOR_EMAIL", "bramble@localhost"), ("GIT_COMMITTER_EMAIL", "bramble@localhost")] {
                    c.env(k, v);
                }
            }
            let o = c.output()?;
            ensure!(o.status.success(), "git {}: {}", args[0], String::from_utf8_lossy(&o.stderr).trim());
            Ok(())
        };
        run(&["init", "-q", "-b", "main"])?;
        run(&["commit", "-q", "--allow-empty", "-m", "start"])?;
    }
    Ok(())
}

fn has_identity() -> bool {
    Command::new("git").args(["config", "--global", "user.email"]).output().map(|o| o.status.success()).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert!(super::ok_name("my-app") && super::ok_name("x.ai"));
        assert!(!super::ok_name("../x") && !super::ok_name("a b") && !super::ok_name(".git") && !super::ok_name("-rf"));
    }
}
