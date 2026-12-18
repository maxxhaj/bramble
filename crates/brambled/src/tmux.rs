//! v6: the tmux sessions already running on the VM (agent-deck's Claude
//! sessions, herd shells), so a client sees them without doing anything.

use std::process::Command;

use bramble_proto::{AgentKind, TmuxSession};

use crate::session::classify;

fn tmux(args: &[&str]) -> Option<String> {
    let out = Command::new("tmux")
        .args(args)
        .env_remove("TMUX")
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Phone and Mac attached to one session must not fight over its size: the
/// windows follow whichever client typed last (`window-size latest`), and
/// `aggressive-resize` sizes each window by the clients that look at it.
/// Set per window of the session, so other tmux users keep their defaults.
pub fn follow_latest(name: &str) {
    let t = format!("={name}");
    let Some(ws) = tmux(&["list-windows", "-t", &t, "-F", "#{window_id}"]) else { return };
    for w in ws.lines().filter(|l| !l.is_empty()) {
        let _ = tmux(&["set-option", "-w", "-t", w, "window-size", "latest"]);
        let _ = tmux(&["set-option", "-w", "-t", w, "aggressive-resize", "on"]);
    }
}

/// What the pane really runs: tmux reports `node`/`bash` for wrappers, so
/// look at the pane process and its children too.
fn agent_of(command: &str, pane_pid: u32) -> Option<AgentKind> {
    let mut texts = vec![command.to_lowercase()];
    let mut pids = vec![pane_pid];
    if let Ok(c) = std::fs::read_to_string(format!("/proc/{pane_pid}/task/{pane_pid}/children")) {
        pids.extend(c.split_whitespace().filter_map(|p| p.parse::<u32>().ok()));
    }
    for p in pids {
        if let Ok(b) = std::fs::read(format!("/proc/{p}/cmdline")) {
            let first = b
                .split(|&c| c == 0)
                .take(2)
                .map(|a| String::from_utf8_lossy(a).to_lowercase())
                .collect::<Vec<_>>()
                .join(" ");
            texts.push(first);
        }
    }
    let has = |n: &str| {
        texts.iter().any(|t| {
            t.split(|c: char| c == '/' || c == ' ')
                .any(|w| w == n || w.starts_with(&format!("{n}-")))
        })
    };
    if has("claude") {
        Some(AgentKind::Claude)
    } else if has("agy") || has("antigravity") {
        Some(AgentKind::Agy)
    } else {
        None
    }
}

/// Last status per session: (window_activity + hint, captured at, status).
static STATUS: std::sync::LazyLock<parking_lot::Mutex<std::collections::HashMap<String, (String, u64, bramble_proto::AgentStatus)>>> =
    std::sync::LazyLock::new(Default::default);

pub fn list() -> Vec<TmuxSession> {
    // One line per session, describing its active pane.
    let fmt = "#{session_name}\t#{session_windows}\t#{session_attached}\t#{session_created}\t#{pane_current_path}\t#{pane_current_command}\t#{pane_pid}\t#{window_active}#{pane_active}\t#{window_activity}";
    let Some(out) = tmux(&["list-panes", "-a", "-F", fmt]) else {
        return vec![];
    };
    let mut v = Vec::new();
    for l in out.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 8 || f[7] != "11" {
            continue;
        }
        let (name, command) = (f[0].to_string(), f[5].to_string());
        let agent = agent_of(&command, f[6].parse().unwrap_or(0));
        let hint = format!(
            "{name} {command} {}",
            if agent.is_some() { "claude" } else { "" }
        );
        // Re-read the screen only when the window had output since last poll
        // (one capture-pane fork per changed session instead of per session).
        // window_activity has 1s resolution: trust the cache only if the
        // capture happened in a later second than the last output.
        let act: u64 = f.get(8).and_then(|a| a.parse().ok()).unwrap_or(u64::MAX);
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = format!("{act}\t{hint}");
        let cached = STATUS
            .lock()
            .get(&name)
            .filter(|(k, at, _)| *k == key && act < *at)
            .map(|(_, _, st)| *st);
        let status = cached.unwrap_or_else(|| {
            let screen = tmux(&["capture-pane", "-p", "-t", &format!("={name}:")]).unwrap_or_default();
            let st = classify(&screen, &hint);
            STATUS.lock().insert(name.clone(), (key, now, st));
            st
        });
        v.push(TmuxSession {
            status,
            windows: f[1].parse().unwrap_or(1),
            attached: f[2].parse().unwrap_or(0),
            created: f[3].parse().unwrap_or(0),
            cwd: f[4].to_string(),
            command,
            agent,
            name,
        });
    }
    STATUS.lock().retain(|n, _| v.iter().any(|s| s.name == *n));
    v.sort_by(|a, b| {
        (b.agent.is_some())
            .cmp(&a.agent.is_some())
            .then(a.name.cmp(&b.name))
    });
    v
}

/// Create a detached tmux session; returns the name it really got.
pub fn create(name: &str, cwd: &str, cmd: &[String]) -> anyhow::Result<String> {
    create_env(name, cwd, cmd, &[])
}

/// `create` with session environment (`new-session -e K=V`, tmux 3.2+).
pub fn create_env(name: &str, cwd: &str, cmd: &[String], env: &[(String, String)]) -> anyhow::Result<String> {
    let base: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "-_".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let base = if base.is_empty() {
        "bramble".to_string()
    } else {
        base
    };
    let mut n = base.clone();
    let mut i = 2;
    while exists(&n) {
        n = format!("{base}-{i}");
        i += 1;
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    let cwd = if cwd.is_empty() {
        home.clone()
    } else {
        cwd.replacen('~', &home, 1)
    };
    crate::agents::trust(&cwd); // v39: no "trust this folder?" stop for claude started here
    // If this starts the tmux server, it must not live in brambled's cgroup:
    // `systemctl restart brambled` kills the whole cgroup and every agent in
    // tmux with it. A transient scope gives the server a home of its own.
    let mut c = if scoped() {
        let mut c = Command::new("systemd-run");
        c.args(["--user", "--scope", "--quiet", "--collect", "--unit"])
            .arg(format!("bramble-tmux-{}", std::process::id() as u64 * 1000 + seq()))
            .arg("tmux");
        c
    } else {
        Command::new("tmux")
    };
    c.env_remove("TMUX").args([
        "new-session",
        "-d",
        "-s",
        &n,
        "-c",
        &cwd,
        "-x",
        "200",
        "-y",
        "50",
    ]);
    for (k, v) in env {
        c.arg("-e").arg(format!("{k}={v}"));
    }
    if !cmd.is_empty() {
        // Keep the pane after the program exits so its last screen stays readable.
        c.args(cmd);
    }
    let out = c.output()?;
    if !out.status.success() {
        anyhow::bail!(
            "tmux new-session: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(n)
}

/// systemd-run --user works (a user manager is running), so scopes are available.
pub fn scoped() -> bool {
    static OK: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OK.get_or_init(|| {
        std::env::var_os("XDG_RUNTIME_DIR").is_some()
            && Command::new("systemctl")
                .args(["--user", "is-system-running"])
                .output()
                .map(|o| !o.stdout.is_empty())
                .unwrap_or(false)
    })
}

fn seq() -> u64 {
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

pub fn exists(name: &str) -> bool {
    Command::new("tmux")
        .args(["has-session", "-t", &format!("={name}")])
        .env_remove("TMUX")
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    #[test]
    fn lists_without_panicking() {
        let _ = super::list();
        assert!(!super::exists("bramble-no-such-session-xyz"));
    }
}

/// v20: kill one session by exact name.
pub fn kill(name: &str) -> anyhow::Result<()> {
    if !exists(name) {
        anyhow::bail!("no session {name}");
    }
    let out = Command::new("tmux").env_remove("TMUX").args(["kill-session", "-t", &format!("={name}")]).output()?;
    if !out.status.success() {
        anyhow::bail!("tmux kill-session: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// v20: rename; `to` is cleaned like `create` names. Returns the new name.
pub fn rename(name: &str, to: &str) -> anyhow::Result<String> {
    let to: String = to.trim().chars().map(|c| if c.is_ascii_alphanumeric() || "-_".contains(c) { c } else { '-' }).collect();
    if to.is_empty() {
        anyhow::bail!("empty name");
    }
    if !exists(name) {
        anyhow::bail!("no session {name}");
    }
    if exists(&to) {
        anyhow::bail!("{to} is taken");
    }
    let out = Command::new("tmux").env_remove("TMUX").args(["rename-session", "-t", &format!("={name}"), &to]).output()?;
    if !out.status.success() {
        anyhow::bail!("tmux rename-session: {}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(to)
}

/// v20: kill every session whose active pane's cwd is `dir` or inside it.
pub fn kill_under(dir: &str) -> Vec<String> {
    let dir = dir.trim_end_matches('/');
    let mut killed = vec![];
    let Some(out) = tmux(&["list-sessions", "-F", "#{session_name}\t#{pane_current_path}"]) else { return killed };
    for l in out.lines() {
        let Some((n, p)) = l.split_once('\t') else { continue };
        if p == dir || p.starts_with(&format!("{dir}/")) {
            if kill(n).is_ok() {
                killed.push(n.to_string());
            }
        }
    }
    killed
}
