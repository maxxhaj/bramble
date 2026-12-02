//! v29 audit log: one JSON line per security-relevant action (policy edits,
//! auto-answers, device role changes, revokes, pairing) in
//! ~/.local/state/bramble/audit.jsonl (BRAMBLE_AUDIT overrides the file).

use bramble_proto::AuditEntry;
use parking_lot::Mutex;
use std::io::{BufRead, Write};
use std::path::PathBuf;

static LOCK: Mutex<()> = Mutex::new(());

fn path() -> PathBuf {
    std::env::var_os("BRAMBLE_AUDIT").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/bramble/audit.jsonl")
    })
}

/// Log an action by the server itself.
pub fn log(action: &str, detail: &str) {
    log_by("", action, detail)
}

/// Log an action taken by a paired device (its id).
pub fn log_by(device: &str, action: &str, detail: &str) {
    let e = AuditEntry { ts: crate::usage::now(), device: device.into(), action: action.into(), detail: detail.into() };
    let _g = LOCK.lock();
    let p = path();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&p) {
        let _ = writeln!(f, "{}", serde_json::to_string(&e).unwrap_or_default());
    }
    // keep the file bounded: past 4 MB keep the newest half
    if std::fs::metadata(&p).map(|m| m.len() > 4 << 20).unwrap_or(false) {
        if let Ok(s) = std::fs::read_to_string(&p) {
            let lines: Vec<&str> = s.lines().collect();
            let keep = lines[lines.len() / 2..].join("\n") + "\n";
            let _ = std::fs::write(&p, keep);
        }
    }
}

/// Newest first, entries older than `before` (0 = now), at most `limit`.
pub fn read(before: i64, limit: u32) -> Vec<AuditEntry> {
    let _g = LOCK.lock();
    let Ok(f) = std::fs::File::open(path()) else { return vec![] };
    let mut v: Vec<AuditEntry> = std::io::BufReader::new(f)
        .lines()
        .map_while(|l| l.ok())
        .filter_map(|l| serde_json::from_str(&l).ok())
        .filter(|e: &AuditEntry| before == 0 || e.ts < before)
        .collect();
    v.reverse();
    v.truncate(limit.clamp(1, 1000) as usize);
    v
}

#[cfg(test)]
mod t {
    #[test]
    fn roundtrip() {
        let p = std::env::temp_dir().join(format!("bramble-audit-{}.jsonl", std::process::id()));
        std::env::set_var("BRAMBLE_AUDIT", &p);
        super::log("a", "one");
        super::log_by("dev1", "b", "two");
        let v = super::read(0, 10);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].action, "b");
        assert_eq!(v[0].device, "dev1");
        std::fs::remove_file(&p).ok();
    }
}
