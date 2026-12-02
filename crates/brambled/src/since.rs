//! v29 "since you left": what each agent did after a moment. Turns and files
//! come from checkpoints, cost from a usage history sampled every 5 minutes
//! (~/.local/state/bramble/usage-hist.jsonl, 7 days kept).

use bramble_proto::{AgentStatus, SinceItem, TmuxSession};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::PathBuf;

fn hist_path() -> PathBuf {
    std::env::var_os("BRAMBLE_USAGE_HIST").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/bramble/usage-hist.jsonl")
    })
}

fn usd_now() -> HashMap<String, f64> {
    crate::usage::report().sessions.into_iter().map(|s| (s.name, s.usd)).collect()
}

/// Append one sample; drop samples older than 7 days.
pub fn sample() {
    let now = crate::usage::now();
    let line = json!({"ts": now, "usd": usd_now()}).to_string();
    let p = hist_path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let old: Vec<String> = std::fs::read_to_string(&p)
        .unwrap_or_default()
        .lines()
        .filter(|l| serde_json::from_str::<Value>(l).ok().and_then(|v| v["ts"].as_i64()).is_some_and(|t| t > now - 7 * 86400))
        .map(String::from)
        .collect();
    if let Ok(mut f) = std::fs::File::create(&p) {
        for l in old.iter().chain(std::iter::once(&line)) {
            let _ = writeln!(f, "{l}");
        }
    }
}

/// The newest sample at or before `ts` (or the oldest one there is).
fn usd_at(ts: i64) -> HashMap<String, f64> {
    let Ok(f) = std::fs::File::open(hist_path()) else { return HashMap::new() };
    let mut best: Option<Value> = None;
    for l in std::io::BufReader::new(f).lines().map_while(|l| l.ok()) {
        let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
        let t = v["ts"].as_i64().unwrap_or(0);
        if t <= ts || best.is_none() {
            best = Some(v);
        }
        if t > ts {
            break;
        }
    }
    best.and_then(|v| serde_json::from_value(v["usd"].clone()).ok()).unwrap_or_default()
}

pub fn since(ts: i64, tmux: &[TmuxSession]) -> Vec<SinceItem> {
    let then = usd_at(ts);
    let now = usd_now();
    let mut out = vec![];
    for t in tmux {
        let cps: Vec<_> = crate::checkpoints::list(&t.name).into_iter().filter(|c| c.ts >= ts).collect();
        let usd = (now.get(&t.name).copied().unwrap_or(0.0) - then.get(&t.name).copied().unwrap_or(0.0)).max(0.0);
        let waiting = t.status == AgentStatus::NeedsYou;
        if cps.is_empty() && usd < 0.01 && !waiting {
            continue;
        }
        let scr = crate::inbox::screen(&t.name);
        let lines: Vec<&str> = scr.lines().map(|l| l.trim_end()).filter(|l| !l.trim().is_empty()).collect();
        let last_lines = lines[lines.len().saturating_sub(8)..].join("\n");
        out.push(SinceItem {
            tmux: t.name.clone(),
            state: t.status,
            turns: cps.len() as u32,
            files: cps.iter().map(|c| c.files).sum(),
            usd: (usd * 100.0).round() / 100.0,
            last_prompt: cps.last().map(|c| c.prompt.clone()).unwrap_or_default(),
            last_lines,
        });
    }
    // waiting first, then most work
    out.sort_by(|a, b| (b.state == AgentStatus::NeedsYou).cmp(&(a.state == AgentStatus::NeedsYou)).then(b.turns.cmp(&a.turns)));
    out
}
