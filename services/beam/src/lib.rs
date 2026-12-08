//! The beam+ext service: the drop folder every screen shares (~/beam) and the
//! extension library (~/.config/bramble/ext/<name>/ext.toml). Both read-only
//! listings here. Stage 1 of docs/SERVICES.md: a library crate linked into
//! brambled; depends on bramble-proto only.

use bramble_proto::{BeamFile, ExtFile};
use std::path::PathBuf;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

// ---- extension library ----

pub fn ext_dir() -> PathBuf {
    std::env::var_os("BRAMBLE_EXT_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".config/bramble/ext"))
}

/// Every `<name>/ext.toml` (max 256 KiB each), sorted by name. Read-only.
pub fn ext_list() -> Vec<ExtFile> {
    let mut v = vec![];
    let Ok(rd) = std::fs::read_dir(ext_dir()) else { return v };
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue;
        }
        let f = e.path().join("ext.toml");
        match std::fs::metadata(&f) {
            Ok(m) if m.is_file() && m.len() <= 256 * 1024 => {}
            _ => continue,
        }
        if let Ok(toml) = std::fs::read_to_string(&f) {
            v.push(ExtFile { name, toml });
        }
    }
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v
}

// ---- beam: a drop folder shared by every screen ----

pub fn beam_dir() -> PathBuf {
    std::env::var_os("BRAMBLE_BEAM_DIR").map(PathBuf::from).unwrap_or_else(|| home().join("beam"))
}

/// Visible files in ~/beam (created if missing), newest first, max 200.
pub fn beam_list() -> (String, Vec<BeamFile>) {
    let d = beam_dir();
    let _ = std::fs::create_dir_all(&d);
    let mut v = vec![];
    if let Ok(rd) = std::fs::read_dir(&d) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let Ok(m) = e.metadata() else { continue };
            if !m.is_file() {
                continue;
            }
            let mtime = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0);
            v.push(BeamFile { name, size: m.len(), mtime });
        }
    }
    v.sort_by(|a, b| b.mtime.cmp(&a.mtime).then(a.name.cmp(&b.name)));
    v.truncate(200);
    (d.to_string_lossy().into_owned(), v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beam_and_ext_listings() {
        let d = std::env::temp_dir().join(format!("bramble-beam-{}", std::process::id()));
        std::env::set_var("BRAMBLE_BEAM_DIR", d.join("beam"));
        std::env::set_var("BRAMBLE_EXT_DIR", d.join("ext"));
        let (dir, v) = beam_list();
        assert!(v.is_empty() && dir.ends_with("beam"));
        std::fs::write(d.join("beam/a.txt"), "hi").unwrap();
        std::fs::write(d.join("beam/.hidden"), "x").unwrap();
        let (_, v) = beam_list();
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].name.as_str(), v[0].size), ("a.txt", 2));

        assert!(ext_list().is_empty());
        std::fs::create_dir_all(d.join("ext/zz")).unwrap();
        std::fs::create_dir_all(d.join("ext/aa")).unwrap();
        std::fs::create_dir_all(d.join("ext/no-manifest")).unwrap();
        std::fs::write(d.join("ext/zz/ext.toml"), "name = 'zz'").unwrap();
        std::fs::write(d.join("ext/aa/ext.toml"), "name = 'aa'").unwrap();
        let e = ext_list();
        assert_eq!(e.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["aa", "zz"]);
        let _ = std::fs::remove_dir_all(&d);
    }
}
