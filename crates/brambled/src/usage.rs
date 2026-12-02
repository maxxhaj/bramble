//! Token + list-price usage from Claude Code transcripts
//! (`<config dir>/projects/<slug>/<session>.jsonl`, subagents under
//! `<session>/subagents/*.jsonl`). Files are read incrementally: each
//! scan only parses bytes appended since the last one.

use bramble_proto::{AccountUsage, SessionUsage, Tokens, UsageReport};
use parking_lot::Mutex;
use std::collections::{HashMap, HashSet};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const H5: i64 = 5 * 3600;
const D7: i64 = 7 * 86400;

#[derive(Clone, Copy)]
struct Turn {
    ts: i64,
    t: Tokens,
    usd: f64,
}

#[derive(Default)]
struct FileState {
    off: u64,
    account: String,
    /// Parent session id (subagent files count toward their parent).
    sid: String,
    cwd: String,
    model: String,
    turns: Vec<Turn>,
    total: Tokens,
    usd: f64,
    context: u64,
    last: i64,
    seen: HashSet<String>,
}

fn cache() -> &'static Mutex<HashMap<PathBuf, FileState>> {
    static C: OnceLock<Mutex<HashMap<PathBuf, FileState>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// USD per million tokens: (input, output, cache read). Cache writes are
/// 1.25x input (5 min) or 2x input (1 h).
pub fn price(model: &str) -> (f64, f64, f64) {
    let m = model.trim_start_matches("claude-");
    let (i, o, r) = match () {
        _ if m.starts_with("fable-5-2") || m.starts_with("mythos-5-2") => (8.0, 40.0, Some(0.20)),
        _ if m.starts_with("fable") || m.starts_with("mythos") => (10.0, 50.0, None),
        _ if m.starts_with("opus-5-5") => (4.0, 20.0, Some(0.20)),
        _ if m.starts_with("opus-4-5") || m.starts_with("opus-4-6") || m.starts_with("opus-4-7") || m.starts_with("opus-4-8") || m.starts_with("opus-5") => (5.0, 25.0, None),
        _ if m.starts_with("opus") => (15.0, 75.0, None),
        _ if m.starts_with("sonnet-5-5") => (2.0, 10.0, Some(0.10)),
        _ if m.starts_with("sonnet-5") => (2.0, 10.0, None),
        _ if m.starts_with("sonnet") => (3.0, 15.0, None),
        _ if m.starts_with("haiku-5-5") => (0.10, 0.50, None),
        _ if m.starts_with("haiku-4") => (1.0, 5.0, None),
        _ if m.starts_with("haiku") => (0.80, 4.0, None),
        _ => (0.0, 0.0, Some(0.0)),
    };
    (i, o, r.unwrap_or(i * 0.1))
}

fn cost(model: &str, u: &serde_json::Value) -> (Tokens, f64) {
    let g = |k: &str| u.get(k).and_then(|v| v.as_u64()).unwrap_or(0);
    let t = Tokens {
        input: g("input_tokens"),
        output: g("output_tokens"),
        cache_read: g("cache_read_input_tokens"),
        cache_write: g("cache_creation_input_tokens"),
    };
    let (pi, po, pr) = price(model);
    let w1h = u.pointer("/cache_creation/ephemeral_1h_input_tokens").and_then(|v| v.as_u64()).unwrap_or(0).min(t.cache_write);
    let w5m = t.cache_write - w1h;
    let usd = (t.input as f64 * pi + t.output as f64 * po + t.cache_read as f64 * pr + w5m as f64 * pi * 1.25 + w1h as f64 * pi * 2.0) / 1e6;
    (t, usd)
}

fn add(a: &mut Tokens, b: &Tokens) {
    a.input += b.input;
    a.output += b.output;
    a.cache_read += b.cache_read;
    a.cache_write += b.cache_write;
}

/// "2026-12-01T07:21:38.835Z" -> unix seconds (UTC only).
pub fn parse_ts(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 19 {
        return None;
    }
    let n = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, mo, d, h, mi, se) = (n(0..4)?, n(5..7)?, n(8..10)?, n(11..13)?, n(14..16)?, n(17..19)?);
    // days from civil (Howard Hinnant)
    let y2 = if mo <= 2 { y - 1 } else { y };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let mp = (mo + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + mi * 60 + se)
}

/// Parse complete lines appended since `st.off`.
fn feed(path: &Path, st: &mut FileState, cut: i64) {
    let Ok(mut f) = std::fs::File::open(path) else { return };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return };
    if len < st.off {
        // truncated / rewritten: start over
        let (account, sid) = (std::mem::take(&mut st.account), std::mem::take(&mut st.sid));
        *st = FileState { account, sid, ..Default::default() };
    }
    if len == st.off || f.seek(SeekFrom::Start(st.off)).is_err() {
        return;
    }
    let mut buf = Vec::with_capacity((len - st.off) as usize);
    if f.take(len - st.off).read_to_end(&mut buf).is_err() {
        return;
    }
    let Some(end) = buf.iter().rposition(|&c| c == b'\n') else { return };
    st.off += end as u64 + 1;
    for line in buf[..end].split(|&c| c == b'\n') {
        // cheap filter before JSON
        if !line.windows(8).any(|w| w == b"\"usage\":") {
            continue;
        }
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(line) else { continue };
        if v.get("type").and_then(|t| t.as_str()) != Some("assistant") {
            continue;
        }
        let Some(m) = v.get("message") else { continue };
        let Some(u) = m.get("usage") else { continue };
        // one API response is split over several lines that repeat its usage
        let key = v.get("requestId").or_else(|| m.get("id")).and_then(|x| x.as_str()).unwrap_or("").to_string();
        if !key.is_empty() && !st.seen.insert(key) {
            continue;
        }
        let model = m.get("model").and_then(|x| x.as_str()).unwrap_or("");
        if model.starts_with('<') {
            continue; // "<synthetic>"
        }
        let ts = v.get("timestamp").and_then(|x| x.as_str()).and_then(parse_ts).unwrap_or(0);
        let (t, usd) = cost(model, u);
        add(&mut st.total, &t);
        st.usd += usd;
        st.model = model.to_string();
        st.context = t.input + t.cache_read + t.cache_write;
        st.last = st.last.max(ts);
        if st.cwd.is_empty() {
            if let Some(c) = v.get("cwd").and_then(|x| x.as_str()) {
                st.cwd = c.to_string();
            }
        }
        if ts >= cut {
            st.turns.push(Turn { ts, t, usd });
        }
    }
    st.turns.retain(|t| t.ts >= cut);
}

/// Transcript files touched in the last 7 days, per account slot.
fn files(now: i64) -> Vec<(String, String, PathBuf)> {
    let fresh = |p: &Path| {
        p.metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .is_some_and(|d| d.as_secs() as i64 >= now - D7)
    };
    let mut v = vec![];
    for id in crate::accounts::ids() {
        let Ok(projects) = std::fs::read_dir(crate::accounts::dir(&id).join("projects")) else { continue };
        for proj in projects.flatten() {
            let Ok(rd) = std::fs::read_dir(proj.path()) else { continue };
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x == "jsonl") {
                    if fresh(&p) {
                        let sid = p.file_stem().unwrap().to_string_lossy().into_owned();
                        v.push((id.clone(), sid, p));
                    }
                } else if p.is_dir() {
                    let sid = p.file_name().unwrap().to_string_lossy().into_owned();
                    if let Ok(sub) = std::fs::read_dir(p.join("subagents")) {
                        for s in sub.flatten() {
                            let sp = s.path();
                            if sp.extension().is_some_and(|x| x == "jsonl") && fresh(&sp) {
                                v.push((id.clone(), sid.clone(), sp));
                            }
                        }
                    }
                }
            }
        }
    }
    v
}

pub fn now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// Blocking: reads files. Call from spawn_blocking.
pub fn report() -> UsageReport {
    let now = now();
    let cut = now - D7;
    let list = files(now);
    let mut c = cache().lock();
    let keep: HashSet<&PathBuf> = list.iter().map(|(_, _, p)| p).collect();
    c.retain(|p, _| keep.contains(p));
    for (acct, sid, p) in &list {
        let st = c.entry(p.clone()).or_insert_with(|| FileState { account: acct.clone(), sid: sid.clone(), ..Default::default() });
        feed(p, st, cut);
    }

    // sessions: merge subagent files into their parent
    struct S {
        account: String,
        cwd: String,
        model: String,
        total: Tokens,
        w5h: Tokens,
        usd: f64,
        context: u64,
        last: i64,
        main_last: i64,
    }
    let mut ses: HashMap<(String, String), S> = HashMap::new();
    let mut accts: HashMap<String, AccountUsage> = HashMap::new();
    let mut oldest5: HashMap<String, i64> = HashMap::new();
    for (p, st) in c.iter() {
        let is_main = p.file_stem().map(|s| s.to_string_lossy() == st.sid).unwrap_or(false);
        let s = ses.entry((st.account.clone(), st.sid.clone())).or_insert_with(|| S {
            account: st.account.clone(),
            cwd: String::new(),
            model: String::new(),
            total: Tokens::default(),
            w5h: Tokens::default(),
            usd: 0.0,
            context: 0,
            last: 0,
            main_last: -1,
        });
        add(&mut s.total, &st.total);
        s.usd += st.usd;
        s.last = s.last.max(st.last);
        if is_main || s.cwd.is_empty() {
            if !st.cwd.is_empty() {
                s.cwd = st.cwd.clone();
            }
        }
        if is_main && st.last > s.main_last {
            s.main_last = st.last;
            s.model = st.model.clone();
            s.context = st.context;
        } else if s.model.is_empty() {
            s.model = st.model.clone();
        }
        let a = accts.entry(st.account.clone()).or_insert_with(|| AccountUsage {
            id: st.account.clone(),
            w5h: Tokens::default(),
            d7: Tokens::default(),
            usd_5h: 0.0,
            usd_7d: 0.0,
            window_ends: None,
            limited_until: None,
        });
        for t in &st.turns {
            add(&mut a.d7, &t.t);
            a.usd_7d += t.usd;
            if t.ts >= now - H5 {
                add(&mut a.w5h, &t.t);
                add(&mut s.w5h, &t.t);
                a.usd_5h += t.usd;
                let o = oldest5.entry(st.account.clone()).or_insert(t.ts);
                *o = (*o).min(t.ts);
            }
        }
    }
    drop(c);

    // live tmux sessions: name the newest transcript per (account, cwd)
    let live = crate::accounts::live();
    let mut named: HashMap<(String, String), String> = HashMap::new();
    let mut by_place: HashMap<(String, String), ((String, String), i64)> = HashMap::new();
    for (k, s) in &ses {
        let place = (s.account.clone(), s.cwd.clone());
        let e = by_place.entry(place).or_insert((k.clone(), s.last));
        if s.last > e.1 {
            *e = (k.clone(), s.last);
        }
    }
    for l in &live {
        if let Some((k, _)) = by_place.get(&(l.account.clone(), l.cwd.clone())) {
            named.insert(k.clone(), l.tmux.clone());
        }
        if crate::accounts::limited(&l.tmux) {
            if let Some(a) = accts.get_mut(&l.account) {
                a.limited_until = Some(0);
            }
        }
    }

    let mut accounts: Vec<AccountUsage> = crate::accounts::ids()
        .into_iter()
        .map(|id| {
            let mut a = accts.remove(&id).unwrap_or(AccountUsage {
                id: id.clone(),
                w5h: Tokens::default(),
                d7: Tokens::default(),
                usd_5h: 0.0,
                usd_7d: 0.0,
                window_ends: None,
                limited_until: None,
            });
            a.window_ends = oldest5.get(&id).map(|t| t + H5);
            a
        })
        .collect();
    accounts.sort_by(|a, b| (a.id != "default", &a.id).cmp(&(b.id != "default", &b.id)));

    let mut sessions: Vec<SessionUsage> = ses
        .into_iter()
        .filter(|(_, s)| s.last >= cut)
        .map(|(k, s)| SessionUsage {
            name: named.get(&k).cloned().unwrap_or_else(|| k.1.chars().take(8).collect()),
            account: s.account,
            cwd: s.cwd,
            model: s.model,
            total: s.total,
            w5h: s.w5h,
            usd: (s.usd * 100.0).round() / 100.0,
            context: s.context,
            last: s.last,
        })
        .collect();
    sessions.sort_by(|a, b| b.last.cmp(&a.last));
    sessions.truncate(60);
    for a in &mut accounts {
        a.usd_5h = (a.usd_5h * 100.0).round() / 100.0;
        a.usd_7d = (a.usd_7d * 100.0).round() / 100.0;
    }
    UsageReport { ts: now, accounts, sessions }
}

#[cfg(test)]
mod t {
    use super::*;
    #[test]
    fn ts() {
        assert_eq!(parse_ts("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_ts("2026-12-01T07:21:38.835Z"), Some(1796109698));
        assert_eq!(parse_ts("2000-03-01T00:00:00Z"), Some(951868800));
    }
    #[test]
    fn prices() {
        assert_eq!(price("claude-opus-5-5"), (4.0, 20.0, 0.20));
        assert!((price("claude-sonnet-4-6").2 - 0.30).abs() < 1e-9);
        assert_eq!(price("claude-fable-5-2"), (8.0, 40.0, 0.20));
        let u = serde_json::json!({"input_tokens":1_000_000,"output_tokens":1_000_000,"cache_read_input_tokens":1_000_000,
            "cache_creation_input_tokens":2_000_000,"cache_creation":{"ephemeral_1h_input_tokens":1_000_000}});
        let (t, usd) = cost("claude-opus-5-5", &u);
        assert_eq!(t.cache_write, 2_000_000);
        // 4 + 20 + 0.2 + 5 (5m) + 8 (1h)
        assert!((usd - 37.2).abs() < 1e-9, "{usd}");
    }
    #[test]
    fn incremental_dedupe() {
        let d = std::env::temp_dir().join(format!("bramble-usage-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("s.jsonl");
        let line = |rid: &str, out: u64| {
            format!("{{\"type\":\"assistant\",\"requestId\":\"{rid}\",\"timestamp\":\"2026-12-01T07:21:38Z\",\"cwd\":\"/w\",\"message\":{{\"model\":\"claude-opus-5-5\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":{out}}}}}}}\n")
        };
        std::fs::write(&p, line("a", 5) + &line("a", 5) + "{\"type\":\"user\"}\n").unwrap();
        let mut st = FileState::default();
        feed(&p, &mut st, 0);
        assert_eq!(st.total.output, 5);
        assert_eq!(st.cwd, "/w");
        // partial line is not consumed until it ends
        let mut f = std::fs::OpenOptions::new().append(true).open(&p).unwrap();
        use std::io::Write;
        let l = line("b", 7);
        f.write_all(&l.as_bytes()[..20]).unwrap();
        feed(&p, &mut st, 0);
        assert_eq!(st.total.output, 5);
        f.write_all(&l.as_bytes()[20..]).unwrap();
        feed(&p, &mut st, 0);
        assert_eq!(st.total.output, 12);
        assert_eq!(st.turns.len(), 2);
        std::fs::remove_dir_all(&d).ok();
    }
}
