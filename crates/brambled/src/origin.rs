//! v38: who started each task — Minhaj (an app or the CLI), a Claude app/chat through bramble-drive, or the scheduler.
//! Kept beside tasks.json in task-origins.json; TaskInfo stays as it is so older clients keep decoding.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Mutex;

use bramble_proto::TaskOrigin;

fn path() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state/bramble/task-origins.json")
}

fn map() -> &'static Mutex<BTreeMap<u32, String>> {
    static M: std::sync::OnceLock<Mutex<BTreeMap<u32, String>>> = std::sync::OnceLock::new();
    M.get_or_init(|| Mutex::new(std::fs::read(path()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()))
}

/// Plain label for the connection's Hello device name.
pub fn label(device: &str) -> &'static str {
    match device {
        "drive (connector)" => "Claude chat",
        "drive" => "Claude app",
        "scheduler" => "schedule",
        _ => "Minhaj",
    }
}

pub fn set(task: u32, by: &str) {
    let mut m = map().lock().unwrap();
    m.insert(task, by.to_string());
    if let Ok(b) = serde_json::to_vec(&*m) {
        let _ = std::fs::write(path(), b);
    }
}

pub fn all() -> Vec<TaskOrigin> {
    map().lock().unwrap().iter().map(|(t, b)| TaskOrigin { task: *t, by: b.clone() }).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn labels() {
        assert_eq!(super::label("drive (connector)"), "Claude chat");
        assert_eq!(super::label("drive"), "Claude app");
        assert_eq!(super::label("minhaj-mac"), "Minhaj");
    }
}
