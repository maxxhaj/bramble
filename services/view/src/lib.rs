//! bramble-view: the viewer service (docs/SERVICES.md stage 1, v37).
//! - `snap`: PNG screenshot of a page via a headless Chromium (Playwright's
//!   chrome-headless-shell or a system chromium), one at a time, 30 s cap.
//! - `Seen`: remembers which artifacts were already announced, so the daemon's
//!   poll can broadcast only new ones (ArtifactNew).
//! Serving files stays with herd-serve (8421) until this crate takes it over.

use anyhow::{bail, ensure, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

/// A headless Chromium binary, or None.
pub fn browser() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("BRAMBLE_CHROME") {
        return Some(PathBuf::from(p));
    }
    let pw = home().join(".cache/ms-playwright");
    if let Ok(rd) = std::fs::read_dir(&pw) {
        let mut dirs: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for d in dirs.iter().rev() {
            let n = d.file_name().unwrap_or_default().to_string_lossy().to_string();
            for rel in ["chrome-linux/headless_shell", "chrome-headless-shell-linux64/chrome-headless-shell", "chrome-linux/chrome", "chrome-linux64/chrome"] {
                if n.starts_with("chromium") && d.join(rel).is_file() {
                    return Some(d.join(rel));
                }
            }
            if n.starts_with("chromium_headless_shell") {
                if let Ok(sub) = std::fs::read_dir(d) {
                    for s in sub.flatten() {
                        let b = s.path().join("chrome-headless-shell");
                        if b.is_file() {
                            return Some(b);
                        }
                    }
                }
            }
        }
    }
    ["/usr/bin/chromium", "/usr/bin/chromium-browser", "/usr/bin/google-chrome"].iter().map(PathBuf::from).find(|p| p.is_file())
}

/// "8080" → http://127.0.0.1:8080/ ; http(s) URLs pass through; anything else refused.
pub fn target_url(t: &str) -> Result<String> {
    let t = t.trim();
    if let Ok(port) = t.trim_start_matches(':').parse::<u16>() {
        ensure!(port > 0, "port 0");
        return Ok(format!("http://127.0.0.1:{port}/"));
    }
    ensure!(t.starts_with("http://") || t.starts_with("https://"), "give a port number or an http(s) URL");
    ensure!(!t.chars().any(|c| c.is_whitespace() || c.is_control()), "bad URL");
    Ok(t.to_string())
}

/// Screenshot `target` at width×height. Returns PNG bytes.
pub fn snap(target: &str, width: u32, height: u32) -> Result<Vec<u8>> {
    let url = target_url(target)?;
    let bin = browser().context("no headless Chromium found (npx playwright install chromium-headless-shell)")?;
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
    let dir = std::env::temp_dir().join(format!("bramble-snap-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let out = dir.join("shot.png");
    let _ = std::fs::remove_file(&out);
    let mut child = Command::new(&bin)
        .args([
            "--headless",
            "--no-sandbox",
            "--disable-gpu",
            "--hide-scrollbars",
            &format!("--user-data-dir={}", dir.join("profile").display()),
            &format!("--window-size={width},{height}"),
            "--virtual-time-budget=4000",
            &format!("--screenshot={}", out.display()),
            &url,
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("start {}", bin.display()))?;
    let t0 = Instant::now();
    loop {
        if let Some(st) = child.try_wait()? {
            ensure!(st.success() || out.is_file(), "browser exited with {st}");
            break;
        }
        if t0.elapsed() > Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            bail!("timed out after 30 s");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let png = std::fs::read(&out).context("no screenshot written")?;
    let _ = std::fs::remove_dir_all(&dir);
    ensure!(png.starts_with(b"\x89PNG"), "not a PNG");
    Ok(png)
}

/// Which artifacts were already announced: (rel, mtime) keys, persisted in a small file.
pub struct Seen {
    path: PathBuf,
    keys: std::collections::HashSet<String>,
    primed: bool,
}

impl Seen {
    pub fn open(path: &Path) -> Seen {
        let keys: std::collections::HashSet<String> =
            std::fs::read_to_string(path).unwrap_or_default().lines().map(str::to_string).collect();
        Seen { path: path.to_path_buf(), primed: !keys.is_empty(), keys }
    }
    /// Keep only the new items from this scan (rel, mtime) and remember all of them.
    /// The very first scan ever only primes (no flood of "new" on first start).
    pub fn fresh<'a, T>(&mut self, items: &'a [T], key: impl Fn(&T) -> String) -> Vec<&'a T> {
        let mut new = vec![];
        let mut now = std::collections::HashSet::new();
        for it in items {
            let k = key(it);
            if self.primed && !self.keys.contains(&k) {
                new.push(it);
            }
            now.insert(k);
        }
        self.primed = true;
        if now != self.keys {
            self.keys = now;
            let mut v: Vec<&String> = self.keys.iter().collect();
            v.sort();
            let _ = std::fs::write(&self.path, v.into_iter().map(|s| format!("{s}\n")).collect::<String>());
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn targets() {
        assert_eq!(target_url("8421").unwrap(), "http://127.0.0.1:8421/");
        assert_eq!(target_url(":3000").unwrap(), "http://127.0.0.1:3000/");
        assert!(target_url("file:///etc/passwd").is_err());
        assert!(target_url("javascript:1").is_err());
        assert!(target_url("http://x y").is_err());
    }
    #[test]
    fn seen() {
        let p = std::env::temp_dir().join(format!("seen-{}", std::process::id()));
        let _ = std::fs::remove_file(&p);
        let mut s = Seen::open(&p);
        let a = vec!["a@1".to_string(), "b@1".to_string()];
        assert!(s.fresh(&a, |x| x.clone()).is_empty()); // first scan primes
        let b = vec!["a@1".to_string(), "b@2".to_string(), "c@1".to_string()];
        assert_eq!(s.fresh(&b, |x| x.clone()), vec![&b[1], &b[2]]);
        let mut s2 = Seen::open(&p); // persisted
        assert!(s2.fresh(&b, |x| x.clone()).is_empty());
        let _ = std::fs::remove_file(&p);
    }
}
