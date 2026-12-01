//! v22: the runnable tasks of a project (Zed tasks.json + the usual build
//! files), and git blame.

use std::path::{Path, PathBuf};

use anyhow::{bail, Context, Result};
use bramble_proto::{BlameLine, ProjectTask};
use serde_json::Value;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

fn dir_under_home(root: &str) -> Result<PathBuf> {
    let p = match root.strip_prefix("~/") {
        Some(r) => home().join(r),
        None => PathBuf::from(root),
    };
    let real = std::fs::canonicalize(&p).with_context(|| format!("{root}"))?;
    let h = std::fs::canonicalize(home()).unwrap_or_else(|_| home());
    if !real.is_dir() || !real.starts_with(&h) {
        bail!("refused: {root} is not a folder under $HOME");
    }
    Ok(real)
}

/// Shell-quote one word.
fn q(s: &str) -> String {
    if !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_./=:@%+,".contains(c)) {
        s.to_string()
    } else {
        format!("'{}'", s.replace('\'', "'\\''"))
    }
}

/// JSON with comments and trailing commas (what Zed writes) → JSON.
pub fn jsonc(src: &str) -> String {
    let (mut out, mut it) = (String::with_capacity(src.len()), src.chars().peekable());
    let mut in_str = false;
    while let Some(c) = it.next() {
        if in_str {
            out.push(c);
            if c == '\\' {
                if let Some(n) = it.next() {
                    out.push(n);
                }
            } else if c == '"' {
                in_str = false;
            }
            continue;
        }
        match c {
            '"' => {
                in_str = true;
                out.push(c);
            }
            '/' if it.peek() == Some(&'/') => {
                while let Some(&n) = it.peek() {
                    if n == '\n' {
                        break;
                    }
                    it.next();
                }
            }
            '/' if it.peek() == Some(&'*') => {
                it.next();
                let mut prev = ' ';
                for n in it.by_ref() {
                    if prev == '*' && n == '/' {
                        break;
                    }
                    prev = n;
                }
            }
            _ => out.push(c),
        }
    }
    // Trailing commas: drop a ',' whose next non-space char closes a list/object.
    let b: Vec<char> = out.chars().collect();
    let mut res = String::with_capacity(b.len());
    let mut in_str = false;
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if in_str {
            res.push(c);
            if c == '\\' && i + 1 < b.len() {
                res.push(b[i + 1]);
                i += 1;
            } else if c == '"' {
                in_str = false;
            }
        } else if c == '"' {
            in_str = true;
            res.push(c);
        } else if c == ',' {
            let mut j = i + 1;
            while j < b.len() && b[j].is_whitespace() {
                j += 1;
            }
            if !(j < b.len() && (b[j] == '}' || b[j] == ']')) {
                res.push(c);
            }
        } else {
            res.push(c);
        }
        i += 1;
    }
    res
}

fn zed(root: &Path, out: &mut Vec<ProjectTask>) {
    let Ok(src) = std::fs::read_to_string(root.join(".zed/tasks.json")) else { return };
    let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&jsonc(&src)) else { return };
    let rs = root.to_string_lossy().to_string();
    let sub = |s: &str| s.replace("$ZED_WORKTREE_ROOT", &rs).replace("${ZED_WORKTREE_ROOT}", &rs);
    for t in a {
        let Some(cmd) = t.get("command").and_then(Value::as_str) else { continue };
        let mut line = sub(cmd);
        if let Some(args) = t.get("args").and_then(Value::as_array) {
            for a in args.iter().filter_map(Value::as_str) {
                line.push(' ');
                line.push_str(&q(&sub(a)));
            }
        }
        if let Some(env) = t.get("env").and_then(Value::as_object) {
            let pre: Vec<String> = env.iter().filter_map(|(k, v)| v.as_str().map(|v| format!("{k}={}", q(&sub(v))))).collect();
            if !pre.is_empty() {
                line = format!("env {} {line}", pre.join(" "));
            }
        }
        let cwd = t.get("cwd").and_then(Value::as_str).map(sub).unwrap_or_else(|| rs.clone());
        let label = t.get("label").and_then(Value::as_str).unwrap_or(cmd).to_string();
        out.push(ProjectTask { label, command: line, cwd, source: "zed".into() });
    }
}

fn simple(root: &Path, out: &mut Vec<ProjectTask>) {
    let rs = root.to_string_lossy().to_string();
    let mut add = |label: String, command: String, source: &str| {
        out.push(ProjectTask { label, command, cwd: rs.clone(), source: source.into() });
    };
    if let Ok(src) = std::fs::read_to_string(root.join("package.json")) {
        if let Ok(v) = serde_json::from_str::<Value>(&src) {
            let pm = if root.join("pnpm-lock.yaml").exists() {
                "pnpm"
            } else if root.join("yarn.lock").exists() {
                "yarn"
            } else if root.join("bun.lockb").exists() || root.join("bun.lock").exists() {
                "bun"
            } else {
                "npm"
            };
            if let Some(o) = v.get("scripts").and_then(Value::as_object) {
                for k in o.keys() {
                    add(format!("{pm} {k}"), format!("{pm} run {}", q(k)), "npm");
                }
            }
        }
    }
    if root.join("Cargo.toml").exists() {
        for c in ["build", "test", "run", "clippy", "check"] {
            add(format!("cargo {c}"), format!("cargo {c}"), "cargo");
        }
    }
    if let Ok(src) = std::fs::read_to_string(root.join("Makefile")) {
        let mut seen = std::collections::HashSet::new();
        for l in src.lines() {
            let Some((t, rest)) = l.split_once(':') else { continue };
            if rest.starts_with('=') || t.is_empty() || t.starts_with(['.', '\t', ' ', '#']) {
                continue;
            }
            if t.chars().all(|c| c.is_ascii_alphanumeric() || "-_/".contains(c)) && seen.insert(t.to_string()) {
                add(format!("make {t}"), format!("make {t}"), "make");
            }
        }
    }
    if let Ok(src) = std::fs::read_to_string(root.join("justfile")).or_else(|_| std::fs::read_to_string(root.join("Justfile"))) {
        for l in src.lines() {
            let Some((head, _)) = l.split_once(':') else { continue };
            let name = head.split_whitespace().next().unwrap_or("");
            if !l.starts_with([' ', '\t', '#']) && !l.contains(":=") && !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) {
                add(format!("just {name}"), format!("just {name}"), "just");
            }
        }
    }
    let py = root.join("pyproject.toml").exists() || root.join("pytest.ini").exists() || root.join("setup.py").exists();
    if py && (root.join("tests").is_dir() || root.join("test").is_dir() || root.join("pytest.ini").exists()) {
        add("pytest".into(), "python -m pytest -q".into(), "pytest");
    }
}

pub fn list(root: &str) -> Result<(String, Vec<ProjectTask>)> {
    let r = dir_under_home(root)?;
    let mut out = Vec::new();
    zed(&r, &mut out);
    simple(&r, &mut out);
    Ok((r.to_string_lossy().into(), out))
}

pub fn blame(repo: &str, path: &str) -> Result<Vec<BlameLine>> {
    let root = crate::gitops::root(repo)?;
    if path.starts_with('/') || path.split('/').any(|c| c == "..") {
        bail!("bad path {path}");
    }
    let out = std::process::Command::new("git")
        .args(["blame", "--porcelain", "HEAD", "--", path])
        .current_dir(&root)
        .output()
        .context("run git")?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(parse_porcelain(&String::from_utf8_lossy(&out.stdout)))
}

/// `git blame --porcelain`: a header per line; commit info only the first
/// time a commit appears.
pub fn parse_porcelain(s: &str) -> Vec<BlameLine> {
    use std::collections::HashMap;
    let mut info: HashMap<String, (String, i64, String)> = HashMap::new();
    let mut lines = Vec::new();
    let mut cur = String::new();
    for l in s.lines() {
        if let Some(_content) = l.strip_prefix('\t') {
            let (a, t, sm) = info.get(&cur).cloned().unwrap_or_default();
            lines.push(BlameLine { commit: cur.chars().take(8).collect(), author: a, time: t, summary: sm });
            continue;
        }
        let mut it = l.splitn(2, ' ');
        let (k, v) = (it.next().unwrap_or(""), it.next().unwrap_or(""));
        if k.len() == 40 && k.chars().all(|c| c.is_ascii_hexdigit()) {
            cur = k.to_string();
            info.entry(cur.clone()).or_default();
            continue;
        }
        let e = info.entry(cur.clone()).or_default();
        match k {
            "author" => e.0 = v.to_string(),
            "author-time" => e.1 = v.parse().unwrap_or(0),
            "summary" => e.2 = v.to_string(),
            _ => {}
        }
    }
    lines
}

#[cfg(test)]
mod t {
    #[test]
    fn jsonc_strips() {
        let s = r#"[ // tasks
  { "label": "a // not a comment", /* x */ "command": "echo", "args": ["hi",], },
]"#;
        let v: serde_json::Value = serde_json::from_str(&super::jsonc(s)).unwrap();
        assert_eq!(v[0]["label"], "a // not a comment");
        assert_eq!(v[0]["args"][0], "hi");
    }
}
