//! v36 vault: Minhaj's secrets in ~/work/herd-vm/secrets (sops + age, one file
//! per module), the same files the `herd-secret` CLI uses. Values are decrypted
//! only on VaultGet and go only to the asking client; nothing here logs them.

use anyhow::{bail, ensure, Context, Result};
use bramble_proto::VaultModule;
use serde_json::Value;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn dir() -> PathBuf {
    std::env::var("HERD_SECRETS").map(PathBuf::from).unwrap_or_else(|_| bramble_scheduler::home().join("work/herd-vm/secrets"))
}

fn ok_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !s.starts_with('.')
}

/// (name, group, path) for every *.enc.* under the vault, at most one level deep.
fn files() -> Vec<(String, String, PathBuf)> {
    let d = dir();
    let mut out = vec![];
    let mut scan = |p: &Path, group: &str| {
        let Ok(rd) = std::fs::read_dir(p) else { return };
        for e in rd.flatten() {
            let f = e.file_name().to_string_lossy().to_string();
            if let Some(i) = f.find(".enc.") {
                if e.path().is_file() {
                    let name = f[..i].to_string();
                    let g = if group.is_empty() { name.clone() } else { group.to_string() };
                    out.push((name, g, e.path()));
                }
            }
        }
    };
    scan(&d, "");
    if let Ok(rd) = std::fs::read_dir(&d) {
        for e in rd.flatten() {
            if e.path().is_dir() {
                scan(&e.path(), &e.file_name().to_string_lossy());
            }
        }
    }
    out.sort_by(|a, b| (&a.1, a.0.to_lowercase()).cmp(&(&b.1, b.0.to_lowercase())));
    out
}

fn find(module: &str) -> Result<PathBuf> {
    files().into_iter().find(|f| f.0 == module).map(|f| f.2).with_context(|| format!("no vault module {module}"))
}

fn decrypt(p: &Path) -> Result<Value> {
    let o = Command::new("sops").args(["-d", "--output-type", "json"]).arg(p).stdin(Stdio::null()).output().context("sops")?;
    ensure!(o.status.success(), "sops could not open {}", p.file_name().unwrap_or_default().to_string_lossy());
    Ok(serde_json::from_slice(&o.stdout)?)
}

fn flat(v: &Value, pre: &str, out: &mut Vec<String>) {
    if let Value::Object(m) = v {
        for (k, x) in m {
            if k == "sops" && pre.is_empty() {
                continue;
            }
            let key = if pre.is_empty() { k.clone() } else { format!("{pre}.{k}") };
            if x.is_object() { flat(x, &key, out) } else { out.push(key) }
        }
    }
}

pub fn list() -> Vec<VaultModule> {
    files()
        .into_iter()
        .map(|(name, group, p)| {
            let mut keys = vec![];
            if let Ok(v) = decrypt(&p) {
                flat(&v, "", &mut keys);
            }
            VaultModule { name, group, keys }
        })
        .collect()
}

pub fn get(module: &str, key: &str) -> Result<String> {
    let v = decrypt(&find(module)?)?;
    let mut cur = &v;
    for part in key.split('.') {
        cur = cur.get(part).with_context(|| format!("no key {key} in {module}"))?;
    }
    Ok(match cur {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    })
}

fn path_expr(key: &str) -> String {
    key.split('.').map(|p| format!("[{}]", serde_json::to_string(p).unwrap())).collect()
}

fn ok_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 128 && key.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-'))
}

pub fn set(module: &str, key: &str, value: &str) -> Result<()> {
    ensure!(ok_name(module), "module names: letters, digits, . _ -");
    ensure!(ok_key(key), "key names: letters, digits, _ - (dots for nested yaml)");
    match find(module) {
        Ok(p) => {
            let o = Command::new("sops").current_dir(dir().parent().unwrap_or(Path::new("/"))).arg("set").arg(&p).arg(path_expr(key)).arg(serde_json::to_string(value)?).stdin(Stdio::null()).output()?;
            if !o.status.success() {
                bail!("sops set failed: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
            }
        }
        Err(_) => {
            ensure!(!key.contains('.'), "new modules are flat KEY=value");
            ensure!(!value.contains('\n'), "multi-line values: add the key, then use herd-secret edit");
            let d = dir().join("local");
            std::fs::create_dir_all(&d)?;
            let p = d.join(format!("{module}.enc.env"));
            // run from the repo so sops finds herd-vm/.sops.yaml (creation rules)
            let mut c = Command::new("sops")
                .current_dir(dir().parent().unwrap_or(Path::new("/")))
                .args(["-e", "--input-type", "dotenv", "--output-type", "dotenv", "--filename-override"])
                .arg(&p)
                .arg("/dev/stdin")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            c.stdin.take().unwrap().write_all(format!("{key}={value}\n").as_bytes())?;
            let o = c.wait_with_output()?;
            ensure!(o.status.success(), "sops could not encrypt");
            std::fs::write(&p, o.stdout)?;
        }
    }
    Ok(())
}

pub fn delete(module: &str, key: &str) -> Result<()> {
    ensure!(ok_key(key), "bad key name");
    let p = find(module)?;
    let o = Command::new("sops").arg("unset").arg(&p).arg(path_expr(key)).stdin(Stdio::null()).output()?;
    ensure!(o.status.success(), "sops unset failed: {}", String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn names() {
        assert!(super::ok_name("PostMortem") && super::ok_name("SkillIssue.ai"));
        assert!(!super::ok_name("../x") && !super::ok_name("a/b") && !super::ok_name(""));
        assert!(super::ok_key("mesh.my_mesh_ip") && !super::ok_key("a..b") && !super::ok_key("x\"]"));
        assert_eq!(super::path_expr("a.b"), "[\"a\"][\"b\"]");
    }
}
