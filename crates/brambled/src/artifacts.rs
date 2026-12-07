//! Recent things worth looking at under ~/work: pages, images, PDFs,
//! notebooks, and markdown that agents wrote into out/ or artifacts/.
//! Served read-only by herd-serve on 127.0.0.1:8421 under a fixed token
//! (~/.config/herd/files-token); clients reach it through the port tunnel.

use bramble_proto::Artifact;
use std::path::{Path, PathBuf};
use std::process::Command;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

pub fn base() -> String {
    let tok = std::fs::read_to_string(home().join(".config/herd/files-token")).unwrap_or_default();
    format!("http://127.0.0.1:8421/{}/", tok.trim())
}

/// The artifact-server URL for `path` (absolute or ~/...), which must be an
/// existing, non-hidden file or dir under ~/work. Returns (url, file name).
pub fn url_for(path: &str) -> anyhow::Result<(String, String)> {
    let p = match path.strip_prefix("~/") {
        Some(r) => home().join(r),
        None => PathBuf::from(path),
    };
    let work = home().join("work").canonicalize()?;
    let p = p.canonicalize().map_err(|e| anyhow::anyhow!("{path}: {e}"))?;
    let rel = p.strip_prefix(&work).map_err(|_| anyhow::anyhow!("refused: only files under ~/work can be shown"))?;
    let rel = rel.to_string_lossy().to_string();
    if rel.split('/').any(|c| c.starts_with('.')) {
        anyhow::bail!("refused: hidden path");
    }
    let mut enc = String::new();
    for b in rel.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            enc.push(b as char);
        } else {
            enc.push_str(&format!("%{b:02X}"));
        }
    }
    if p.is_dir() && !enc.is_empty() {
        enc.push('/');
    }
    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    Ok((format!("{}{enc}", base()), name))
}

pub fn kind_of(p: &str) -> Option<&'static str> {
    let ext = Path::new(p).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "html" | "htm" => "html",
        "svg" => "svg",
        "png" | "jpg" | "jpeg" | "webp" | "gif" => "image",
        "pdf" => "pdf",
        "ipynb" => "notebook",
        "md" if p.split('/').any(|c| c == "out" || c == "artifacts") => "markdown",
        _ => return None,
    })
}

/// "<area>/<repo>" for ~/work/<area>/<repo>/..., else the first part.
pub fn project_of(rel: &str) -> String {
    const AREAS: [&str; 6] = ["research", "ml", "projects", "acads", "hack", "sandbox"];
    let mut it = rel.split('/');
    match (it.next(), it.next()) {
        (Some(a), Some(b)) if AREAS.contains(&a) && it.clone().next().is_some() => format!("{a}/{b}"),
        (Some(a), _) => a.to_string(),
        _ => String::new(),
    }
}

pub fn list(days: u16, max: u32) -> Vec<Artifact> {
    let root = home().join("work");
    let fd = if Path::new("/usr/bin/fdfind").exists() { "fdfind" } else { "fd" };
    let mut args: Vec<String> = vec!["--type".into(), "f".into(), "--no-ignore".into(), "--changed-within".into(), format!("{}d", days.clamp(1, 365))];
    for e in ["html", "htm", "svg", "png", "jpg", "jpeg", "webp", "gif", "pdf", "ipynb", "md"] {
        args.extend(["-e".into(), e.into()]);
    }
    // Same skip list as herd-app's file scan: deps, builds, forks, venvs.
    // Plus app source assets (icons, brand art): those are inputs, not outputs.
    for x in ["node_modules", "target", ".venv", "venv", "dist", "build", "forks", "__pycache__", "site-packages", ".git", ".ipynb_checkpoints", "assets", "icons", "static", "public", "res"] {
        args.extend(["-E".into(), x.into()]);
    }
    args.extend(["--max-results".into(), "20000".into(), ".".into()]);
    let Ok(out) = Command::new(fd).current_dir(&root).args(&args).output() else {
        return vec![];
    };
    let mut v: Vec<Artifact> = String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let rel = l.trim_start_matches("./");
            // herd-serve refuses dotted paths (except .wt), so don't list them.
            if rel.split('/').enumerate().any(|(i, c)| c.starts_with('.') && !(i == 0 && c == ".wt")) {
                return None;
            }
            let kind = kind_of(rel)?;
            let m = std::fs::metadata(root.join(rel)).ok()?;
            let mtime = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
            Some(Artifact { rel: rel.to_string(), kind: kind.into(), project: project_of(rel), size: m.len(), mtime })
        })
        .collect();
    v.sort_by(|a, b| b.mtime.cmp(&a.mtime));
    v.truncate(max.clamp(1, 2000) as usize);
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn kinds() {
        assert_eq!(kind_of("a/out/x.HTML"), Some("html"));
        assert_eq!(kind_of("a/out/notes.md"), Some("markdown"));
        assert_eq!(kind_of("a/README.md"), None);
        assert_eq!(kind_of("a/b.rs"), None);
    }
    #[test]
    fn projects() {
        assert_eq!(project_of("herd-vm/out/a.png"), "herd-vm");
        assert_eq!(project_of("ml/foo/out/a.png"), "ml/foo");
        assert_eq!(project_of("ml/a.png"), "ml");
    }
}
