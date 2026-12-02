//! v12: lead/worker messaging between team agents (herdr's `agent prompt` /
//! `agent read`, done by the server). tmux is the bus: a message is pasted
//! into the target's pane as one bracketed paste + Enter, so Claude/agy see
//! it as a typed prompt. Messages to a busy agent wait until it goes idle,
//! so they never cut into a running turn. Every message is logged per team
//! in ~/.local/share/bramble/comms/<team>.jsonl.

use std::io::Write;
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use anyhow::{bail, Context, Result};
use bramble_proto::{AgentStatus, TeamMessage, TmuxSession};
use parking_lot::Mutex;

/// Messages waiting for their agent to go idle.
static PENDING: LazyLock<Mutex<Vec<TeamMessage>>> = LazyLock::new(Default::default);

/// `alpha-lead` / `alpha-w3` -> `alpha`; anything else is its own team.
pub fn team_of(name: &str) -> String {
    if let Some((t, last)) = name.rsplit_once('-') {
        let is_member = last == "lead"
            || (last.len() > 1
                && last.starts_with('w')
                && last[1..].chars().all(|c| c.is_ascii_digit()));
        if is_member && !t.is_empty() {
            return t.to_string();
        }
    }
    name.to_string()
}

/// Exact session name first, then the short name inside the sender's team
/// (`w2` from `alpha-lead` means `alpha-w2`; `lead` means `alpha-lead`).
pub fn resolve(to: &str, from: &str, live: &[TmuxSession]) -> Option<String> {
    if live.iter().any(|s| s.name == to) {
        return Some(to.to_string());
    }
    let full = format!("{}-{to}", team_of(from));
    live.iter().any(|s| s.name == full).then_some(full)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn log_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default())
        .join(".local/share/bramble/comms")
}

fn log(m: &TeamMessage) {
    let dir = log_dir();
    let _ = crate::private_dir(&dir);
    let safe: String = m
        .team
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .collect();
    use std::os::unix::fs::OpenOptionsExt;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(dir.join(format!("{safe}.jsonl")))
    {
        if let Ok(line) = serde_json::to_string(m) {
            let _ = writeln!(f, "{line}");
        }
    }
}

/// The last `max` messages of a team, oldest first.
pub fn history(team: &str, max: usize) -> Vec<TeamMessage> {
    let safe: String = team
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || "-_.".contains(*c))
        .collect();
    let Ok(s) = std::fs::read_to_string(log_dir().join(format!("{safe}.jsonl"))) else {
        return vec![];
    };
    let all: Vec<TeamMessage> = s
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    all[all.len().saturating_sub(max)..].to_vec()
}

fn wrap(m: &TeamMessage) -> String {
    if m.from.is_empty() || m.from == "you" || m.from == "bramble" {
        m.text.clone()
    } else {
        format!(
            "[message from {} — reply with: bramble prompt {} \"...\"]\n{}",
            m.from, m.from, m.text
        )
    }
}

/// Paste `text` into the pane as one bracketed paste, then press Enter.
pub(crate) fn deliver(target: &str, text: &str) -> Result<()> {
    let buf = format!("bramble-msg-{}", std::process::id());
    let mut c = Command::new("tmux")
        .args(["load-buffer", "-b", &buf, "-"])
        .env_remove("TMUX")
        .stdin(Stdio::piped())
        .spawn()
        .context("tmux load-buffer")?;
    c.stdin
        .take()
        .context("stdin")?
        .write_all(text.as_bytes())?;
    if !c.wait()?.success() {
        bail!("tmux load-buffer failed");
    }
    let t = format!("={target}:");
    let ok = Command::new("tmux")
        .args(["paste-buffer", "-p", "-d", "-b", &buf, "-t", &t])
        .env_remove("TMUX")
        .status()?
        .success();
    if !ok {
        bail!("no tmux session {target}");
    }
    // Give the TUI a moment to take the paste before submitting it.
    std::thread::sleep(std::time::Duration::from_millis(120));
    Command::new("tmux")
        .args(["send-keys", "-t", &t, "Enter"])
        .env_remove("TMUX")
        .status()?;
    Ok(())
}

fn busy(s: &TmuxSession) -> bool {
    // A dialog on screen (NeedsYou) would swallow the paste: wait for the human.
    s.agent.is_some() && matches!(s.status, AgentStatus::Working | AgentStatus::NeedsYou)
}

/// Send now, or queue until the target agent is idle. Returns the logged
/// message (`delivered` says which).
pub fn send(to: &str, text: &str, from: &str, live: &[TmuxSession]) -> Result<TeamMessage> {
    if text.trim().is_empty() {
        bail!("empty message");
    }
    let target = resolve(to, from, live).with_context(|| format!("no tmux session {to:?}"))?;
    let mut m = TeamMessage {
        at: now(),
        team: team_of(&target),
        from: from.to_string(),
        to: target.clone(),
        text: text.to_string(),
        delivered: false,
    };
    let s = live.iter().find(|s| s.name == target);
    if s.is_some_and(busy) {
        PENDING.lock().push(m.clone());
    } else {
        deliver(&target, &wrap(&m))?;
        m.delivered = true;
    }
    log(&m);
    Ok(m)
}

/// Queue a server-written message (team briefings) for a session that is
/// still starting: it goes out once an agent runs there and is idle.
pub fn queue(to: &str, text: &str) {
    let m = TeamMessage {
        at: now(),
        team: team_of(to),
        from: "bramble".into(),
        to: to.to_string(),
        text: text.to_string(),
        delivered: false,
    };
    log(&m);
    PENDING.lock().push(m);
}

fn ready(m: &TeamMessage, live: &[TmuxSession]) -> bool {
    match live.iter().find(|s| s.name == m.to) {
        // Briefings wait for the agent itself to be up and idle.
        Some(s) if m.from == "bramble" => s.agent.is_some() && s.status == AgentStatus::Idle,
        Some(s) => !busy(s),
        None => true,
    }
}

/// Deliver queued messages whose agent is idle now (or gone: dropped).
/// Called from the tmux poll; returns what went out.
pub fn flush(live: &[TmuxSession]) -> Vec<TeamMessage> {
    let ready: Vec<TeamMessage> = {
        let mut p = PENDING.lock();
        if p.is_empty() {
            return vec![];
        }
        // Anything still undeliverable after 10 minutes is dropped.
        let t = now();
        p.retain(|m| t.saturating_sub(m.at) < 600);
        let (ready, wait): (Vec<_>, Vec<_>) = p.drain(..).partition(|m| ready(m, live));
        *p = wait;
        ready
    };
    let mut out = Vec::new();
    for mut m in ready {
        if live.iter().any(|s| s.name == m.to) && deliver(&m.to, &wrap(&m)).is_ok() {
            m.delivered = true;
            m.at = now();
            log(&m);
            out.push(m);
        }
    }
    out
}

/// Recent screen + scrollback of a session: (text, alternate screen on,
/// last non-empty line).
pub fn read(name: &str, lines: u32, ansi: bool) -> Result<(String, bool, String)> {
    let t = format!("={name}:");
    let start = format!("-{}", lines.clamp(1, 10_000));
    let mut args = vec!["capture-pane", "-p", "-J", "-S", &start, "-t", &t];
    if ansi {
        args.push("-e");
    }
    let out = Command::new("tmux")
        .args(&args)
        .env_remove("TMUX")
        .output()?;
    if !out.status.success() {
        bail!("no tmux session {name}");
    }
    let text = String::from_utf8_lossy(&out.stdout).trim_end().to_string();
    let alt = Command::new("tmux")
        .args(["display", "-p", "-t", &t, "#{alternate_on}"])
        .env_remove("TMUX")
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim() == "1")
        .unwrap_or(false);
    let last = text
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .to_string();
    Ok((text, alt, last))
}

/// First message to a team's lead: who its workers are and how to talk.
pub fn lead_brief(lead: &str, workers: &[String]) -> String {
    format!(
        "You are the lead of team `{team}`. Your workers are tmux sessions: {ws}.\n\
         Give each worker one clear, self-contained task:   bramble prompt <worker> \"task...\"\n\
         Check a worker's screen:                           bramble read <worker> [lines]\n\
         Short names work (w1, w2). Messages to a busy worker wait until it is idle. \
         Workers report back to you with bramble prompt {lead} \"...\". \
         Wait for my task before you start.",
        team = team_of(lead),
        ws = if workers.is_empty() {
            "none yet".into()
        } else {
            workers.join(", ")
        },
    )
}

pub fn worker_brief(worker: &str, lead: &str) -> String {
    format!(
        "You are worker `{worker}` in team `{}`. Your lead is `{lead}` and will send you tasks. \
         When a task is done or you are blocked, report with:  bramble prompt lead \"summary...\"  \
         Wait for a task.",
        team_of(worker)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(name: &str) -> TmuxSession {
        TmuxSession {
            name: name.into(),
            windows: 1,
            attached: 0,
            created: 0,
            cwd: String::new(),
            command: "claude".into(),
            agent: None,
            status: AgentStatus::Unknown,
        }
    }

    #[test]
    fn teams_and_short_names() {
        assert_eq!(team_of("alpha-lead"), "alpha");
        assert_eq!(team_of("my-app-w12"), "my-app");
        assert_eq!(team_of("home"), "home");
        assert_eq!(team_of("agentdeck_x-wide"), "agentdeck_x-wide");
        let live = vec![s("alpha-lead"), s("alpha-w1"), s("home")];
        assert_eq!(
            resolve("w1", "alpha-lead", &live).as_deref(),
            Some("alpha-w1")
        );
        assert_eq!(
            resolve("lead", "alpha-w1", &live).as_deref(),
            Some("alpha-lead")
        );
        assert_eq!(resolve("home", "x", &live).as_deref(), Some("home"));
        assert_eq!(resolve("w9", "alpha-lead", &live), None);
    }
}
