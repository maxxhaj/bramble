//! v37 reaper: kill tmux sessions nobody is using. Minhaj-authorized (bramble#1).
//! A session goes only if ALL of these hold:
//!   - no client attached
//!   - not protected (rc = Remote Control, names in BRAMBLE_REAP_KEEP)
//!   - every pane is dead, OR every pane is a plain shell with no child process
//!     (so a background job or anything in the foreground keeps it alive)
//!     and the session saw no activity for 2 h (BRAMBLE_REAP_IDLE_MINS)
//! Agents (claude/agy) are never plain shells, so they are never touched.
//! Every kill is written to the audit log.

use bramble_proto::ReapItem;
use std::process::Command;

const SHELLS: &[&str] = &["bash", "zsh", "sh", "fish", "dash"];

fn idle_limit() -> u64 {
    std::env::var("BRAMBLE_REAP_IDLE_MINS").ok().and_then(|v| v.parse().ok()).unwrap_or(120)
}

fn protected(name: &str) -> bool {
    if name == "rc" {
        return true;
    }
    std::env::var("BRAMBLE_REAP_KEEP").unwrap_or_default().split(',').any(|k| !k.is_empty() && k.trim() == name)
}

fn has_children(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children")).map(|s| !s.trim().is_empty()).unwrap_or(true)
}

#[derive(Default)]
struct S {
    attached: u32,
    activity: u64,
    all_dead: bool,
    all_idle_shell: bool,
}

/// What would go now. Pure decision over `tmux list-panes -a` lines.
fn decide(lines: &str, now: u64, child: impl Fn(u32) -> bool) -> Vec<ReapItem> {
    let mut m: std::collections::BTreeMap<String, S> = Default::default();
    for l in lines.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 6 {
            continue;
        }
        let e = m.entry(f[0].to_string()).or_insert(S { all_dead: true, all_idle_shell: true, ..Default::default() });
        e.attached = f[1].parse().unwrap_or(1);
        e.activity = f[2].parse().unwrap_or(now);
        let dead = f[3] == "1";
        let pid: u32 = f[5].parse().unwrap_or(0);
        e.all_dead &= dead;
        e.all_idle_shell &= dead || (SHELLS.contains(&f[4]) && pid > 0 && !child(pid));
    }
    let limit = idle_limit();
    m.into_iter()
        .filter(|(n, s)| s.attached == 0 && !protected(n))
        .filter_map(|(name, s)| {
            let idle = now.saturating_sub(s.activity) / 60;
            if s.all_dead {
                Some(ReapItem { name, why: "dead pane".into(), idle_mins: idle as u32 })
            } else if s.all_idle_shell && idle >= limit {
                Some(ReapItem { name, why: "idle shell".into(), idle_mins: idle as u32 })
            } else {
                None
            }
        })
        .collect()
}

pub fn run(dry_run: bool) -> Vec<ReapItem> {
    let fmt = "#{session_name}\t#{session_attached}\t#{session_activity}\t#{pane_dead}\t#{pane_current_command}\t#{pane_pid}";
    let Ok(o) = Command::new("tmux").env_remove("TMUX").args(["list-panes", "-a", "-F", fmt]).output() else { return vec![] };
    if !o.status.success() {
        return vec![];
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let mut v = decide(&String::from_utf8_lossy(&o.stdout), now, has_children);
    if !dry_run {
        v.retain(|it| {
            let ok = crate::tmux::kill(&it.name).is_ok();
            if ok {
                crate::audit::log("reap", &format!("{} ({}, idle {} min)", it.name, it.why, it.idle_mins));
            }
            ok
        });
    }
    v
}

/// Every 10 minutes.
pub async fn every() {
    loop {
        tokio::time::sleep(std::time::Duration::from_secs(600)).await;
        let _ = tokio::task::spawn_blocking(|| run(false)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::decide;
    const NOW: u64 = 100_000;
    fn line(n: &str, att: u32, act: u64, dead: u8, cmd: &str, pid: u32) -> String {
        format!("{n}\t{att}\t{act}\t{dead}\t{cmd}\t{pid}\n")
    }
    #[test]
    fn rules() {
        let old = NOW - 3 * 3600;
        let s = [
            line("home", 0, old, 0, "bash", 10),           // idle shell → reap
            line("fresh", 0, NOW - 60, 0, "bash", 11),     // recent → keep
            line("seen", 1, old, 0, "bash", 12),           // attached → keep
            line("agent", 0, old, 0, "claude", 13),        // agent → keep
            line("job", 0, old, 0, "bash", 14),            // shell with a child → keep
            line("rc", 0, old, 0, "bash", 15),             // protected → keep
            line("gone", 0, NOW - 60, 1, "bash", 16),      // dead pane → reap even if recent
            line("mixed", 0, old, 0, "bash", 17),
            line("mixed", 0, old, 0, "vim", 18),           // one pane busy → keep
        ]
        .concat();
        let v = decide(&s, NOW, |pid| pid == 14);
        let names: Vec<_> = v.iter().map(|i| (i.name.as_str(), i.why.as_str())).collect();
        assert_eq!(names, vec![("gone", "dead pane"), ("home", "idle shell")]);
    }
}
