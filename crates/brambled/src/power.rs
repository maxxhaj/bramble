//! v9: one-shot commands, disk usage, timers, network, agent notifications.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{Duration, Instant};

use anyhow::{bail, Result};
use bramble_proto::{AgentStatus, Conn, Net, ServerMsg, Timer, TmuxSession};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::sync::{mpsc, oneshot};

fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}
fn expand(p: &str) -> PathBuf {
    if p.is_empty() || p == "~" {
        home()
    } else if let Some(r) = p.strip_prefix("~/") {
        home().join(r)
    } else if p.starts_with('/') {
        PathBuf::from(p)
    } else {
        home().join(p)
    }
}

// ---------------------------------------------------------------- exec

const EXEC_CAP: usize = 16 << 20;

pub fn kill_group(pgid: i32) {
    let me = unsafe { libc::getpgrp() };
    if pgid > 1 && pgid != me {
        unsafe { libc::kill(-pgid, libc::SIGKILL) };
    }
}

async fn pump(mut r: impl AsyncRead + Unpin, id: u32, stderr: bool, tx: mpsc::Sender<ServerMsg>) {
    let mut buf = vec![0u8; 16384];
    let mut total = 0usize;
    loop {
        match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                total += n;
                if total > EXEC_CAP {
                    continue; // keep draining so the child doesn't block, stop sending
                }
                if tx
                    .send(ServerMsg::ExecOut {
                        id,
                        data: buf[..n].to_vec(),
                        stderr,
                    })
                    .await
                    .is_err()
                {
                    break;
                }
            }
        }
    }
}

/// Run `bash -lc cmd` in its own process group, stream output, end with
/// ExecDone. The group id goes out on `pgid_tx` so ExecKill can stop it.
pub async fn exec(
    id: u32,
    cwd: String,
    cmd: String,
    timeout_s: u32,
    tx: mpsc::Sender<ServerMsg>,
    pgid_tx: oneshot::Sender<i32>,
) {
    let t = Duration::from_secs(if timeout_s == 0 {
        300
    } else {
        timeout_s.min(3600)
    } as u64);
    let mut c = tokio::process::Command::new("bash");
    c.args(["-lc", &cmd])
        .current_dir(expand(&cwd))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .kill_on_drop(true);
    let mut child = match c.spawn() {
        Ok(ch) => ch,
        Err(e) => {
            let _ = tx
                .send(ServerMsg::ExecOut {
                    id,
                    data: format!("exec: {e}\n").into_bytes(),
                    stderr: true,
                })
                .await;
            let _ = tx
                .send(ServerMsg::ExecDone {
                    id,
                    code: None,
                    timed_out: false,
                })
                .await;
            return;
        }
    };
    let pgid = child.id().unwrap_or(0) as i32;
    let _ = pgid_tx.send(pgid);
    let a = tokio::spawn(pump(child.stdout.take().unwrap(), id, false, tx.clone()));
    let b = tokio::spawn(pump(child.stderr.take().unwrap(), id, true, tx.clone()));
    let (code, timed_out) = match tokio::time::timeout(t, child.wait()).await {
        Ok(Ok(st)) => (st.code(), false),
        Ok(Err(_)) => (None, false),
        Err(_) => {
            kill_group(pgid);
            let _ = child.wait().await;
            (None, true)
        }
    };
    // Background children may hold the pipes open; don't wait forever.
    let _ = tokio::time::timeout(Duration::from_secs(2), async {
        let _ = a.await;
        let _ = b.await;
    })
    .await;
    let _ = tx
        .send(ServerMsg::ExecDone {
            id,
            code,
            timed_out,
        })
        .await;
}

// ---------------------------------------------------------------- disk

/// `du -x` limited to `depth`, niced, 120 s cap. Biggest first.
pub fn disk_usage(path: &str, depth: u8) -> Result<(String, Vec<(String, u64)>, u32)> {
    let p = expand(path);
    if !p.is_dir() {
        bail!("{} is not a directory", p.display());
    }
    let d = depth.clamp(1, 4).to_string();
    let out = std::process::Command::new("timeout")
        .args([
            "120", "nice", "-n", "15", "ionice", "-c3", "du", "-x", "-b", "-d", &d,
        ])
        .arg(&p)
        .stdin(Stdio::null())
        .output()?;
    if out.status.code() == Some(124) {
        bail!(
            "du took over 2 minutes on {}; try a smaller folder",
            p.display()
        );
    }
    let errors = String::from_utf8_lossy(&out.stderr).lines().count() as u32;
    let mut v: Vec<(String, u64)> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let (n, path) = l.split_once('\t')?;
            Some((path.to_string(), n.parse().ok()?))
        })
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1));
    Ok((p.display().to_string(), v, errors))
}

// ---------------------------------------------------------------- timers

pub fn timers() -> (Vec<Timer>, Vec<String>) {
    let out = std::process::Command::new("systemctl")
        .args([
            "--user",
            "--no-pager",
            "list-timers",
            "--all",
            "--output=json",
        ])
        .output();
    let v: serde_json::Value = out
        .ok()
        .and_then(|o| serde_json::from_slice(&o.stdout).ok())
        .unwrap_or_default();
    let us = |x: Option<&serde_json::Value>| {
        x.and_then(|v| v.as_i64())
            .map(|u| u / 1_000_000)
            .unwrap_or(0)
    };
    let mut timers: Vec<Timer> = v
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let unit = t.get("unit")?.as_str()?.to_string();
            Some(Timer {
                activates: t
                    .get("activates")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .to_string(),
                next: us(t.get("next")),
                last: us(t.get("last")),
                enabled: false,
                active: false,
                unit,
            })
        })
        .collect();
    for t in &mut timers {
        let q = |verb: &str| {
            std::process::Command::new("systemctl")
                .args(["--user", verb, &t.unit])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false)
        };
        t.enabled = q("is-enabled");
        t.active = q("is-active");
    }
    let cron = std::process::Command::new("crontab")
        .arg("-l")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .lines()
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    (timers, cron)
}

pub fn timer_toggle(unit: &str, on: bool) -> Result<String> {
    if !unit.ends_with(".timer")
        || unit.starts_with('-')
        || !unit
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-:".contains(c))
    {
        bail!("bad timer name {unit:?}");
    }
    let verb = if on { "enable" } else { "disable" };
    let out = std::process::Command::new("systemctl")
        .args(["--user", verb, "--now", unit])
        .output()?;
    if !out.status.success() {
        bail!(
            "systemctl --user {verb} --now {unit}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(format!("{verb} {unit}"))
}

// ---------------------------------------------------------------- net

#[derive(Default)]
pub struct NetSampler {
    prev: Option<(Instant, u64, u64)>,
}

fn net_bytes() -> (u64, u64) {
    let s = std::fs::read_to_string("/proc/net/dev").unwrap_or_default();
    let (mut rx, mut tx) = (0, 0);
    for l in s.lines().skip(2) {
        let Some((name, rest)) = l.split_once(':') else {
            continue;
        };
        if name.trim() == "lo" {
            continue;
        }
        let f: Vec<u64> = rest
            .split_whitespace()
            .filter_map(|x| x.parse().ok())
            .collect();
        if f.len() >= 9 {
            rx += f[0];
            tx += f[8];
        }
    }
    (rx, tx)
}

pub fn parse_ss(text: &str) -> Vec<Conn> {
    text.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 6 {
                return None;
            }
            let users = f.get(6).copied().unwrap_or("");
            // users:(("sshd",pid=123,fd=4))
            let process = users.split('"').nth(1).unwrap_or("").to_string();
            let pid = users
                .split("pid=")
                .nth(1)
                .and_then(|r| r.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
            Some(Conn {
                proto: f[0].into(),
                state: f[1].into(),
                local: f[4].into(),
                remote: f[5].into(),
                pid,
                process,
            })
        })
        .collect()
}

impl NetSampler {
    pub fn sample(&mut self) -> Net {
        let (rx, tx) = net_bytes();
        let now = Instant::now();
        let (rx_bps, tx_bps) = match self.prev {
            Some((t, prx, ptx)) => {
                let dt = now.duration_since(t).as_secs_f64().max(0.001);
                (
                    (rx.saturating_sub(prx) as f64 / dt) as u64,
                    (tx.saturating_sub(ptx) as f64 / dt) as u64,
                )
            }
            None => (0, 0),
        };
        self.prev = Some((now, rx, tx));
        let ss = std::process::Command::new("ss")
            .args(["-tunapH"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
            .unwrap_or_default();
        Net {
            rx_bps,
            tx_bps,
            conns: parse_ss(&ss),
        }
    }
}

// ---------------------------------------------------------------- notify

/// Compare two Tmux snapshots: an agent that went Working -> Idle finished,
/// anything that newly NeedsYou wants Minhaj.
pub fn notifications(prev: &[TmuxSession], next: &[TmuxSession]) -> Vec<ServerMsg> {
    let before: HashMap<&str, AgentStatus> =
        prev.iter().map(|t| (t.name.as_str(), t.status)).collect();
    let mut out = Vec::new();
    for t in next.iter().filter(|t| t.agent.is_some()) {
        let Some(&was) = before.get(t.name.as_str()) else {
            continue;
        };
        let kind = t.agent.map(|k| format!("{k:?}")).unwrap_or_default();
        let place = std::path::Path::new(&t.cwd)
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let msg = match (was, t.status) {
            (a, AgentStatus::NeedsYou) if a != AgentStatus::NeedsYou => {
                Some(format!("{kind} needs you"))
            }
            (AgentStatus::Working, AgentStatus::Idle) => Some(format!("{kind} finished")),
            _ => None,
        };
        if let Some(title) = msg {
            out.push(ServerMsg::Notify {
                title,
                body: format!("{place} · {}", t.name),
                tmux: Some(t.name.clone()),
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ss_parse() {
        let v = parse_ss("tcp ESTAB 0 0 10.0.0.73:22 1.2.3.4:5555 users:((\"sshd\",pid=42,fd=4))\nudp UNCONN 0 0 0.0.0.0:60001 0.0.0.0:*\n");
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].pid, v[0].process.as_str()), (Some(42), "sshd"));
        assert_eq!(v[1].pid, None);
    }

    #[test]
    fn du_home_cache() {
        let (_, v, _) = disk_usage("~/.cargo", 1).unwrap();
        assert!(!v.is_empty() && v[0].1 >= v.last().unwrap().1);
    }
}
