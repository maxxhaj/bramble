//! v26: Claude accounts, Orca-style. A slot is a CLAUDE_CONFIG_DIR, the same
//! ones herd-account makes (ADR 034): `default` = ~/.claude, `<id>` =
//! ~/.claude-<id>. Labels live in ~/.config/bramble/accounts.json. Secrets
//! stay in the slot dirs; clients only ever see labels, emails, plans.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use bramble_proto::AccountInfo;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()))
}

pub fn valid_id(id: &str) -> bool {
    id == "default"
        || (!id.is_empty()
            && id.len() <= 24
            && id.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'))
}

pub fn dir(id: &str) -> PathBuf {
    if id.is_empty() || id == "default" {
        home().join(".claude")
    } else {
        home().join(format!(".claude-{id}"))
    }
}

/// `.claude.json` (account profile) sits inside a slot dir, except for the
/// default slot where claude keeps it at ~/.claude.json.
fn profile(id: &str) -> PathBuf {
    if id == "default" {
        home().join(".claude.json")
    } else {
        dir(id).join(".claude.json")
    }
}

fn labels_path() -> PathBuf {
    home().join(".config/bramble/accounts.json")
}

fn labels() -> BTreeMap<String, String> {
    std::fs::read(labels_path())
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

pub fn set_label(id: &str, label: &str) -> Result<String> {
    if !valid_id(id) || !dir(id).is_dir() {
        bail!("no account {id}");
    }
    let mut m = labels();
    let l = label.trim().chars().take(40).collect::<String>();
    if l.is_empty() {
        m.remove(id);
    } else {
        m.insert(id.into(), l);
    }
    let p = labels_path();
    std::fs::create_dir_all(p.parent().unwrap())?;
    std::fs::write(&p, serde_json::to_vec_pretty(&m)?)?;
    Ok(format!("renamed {id}"))
}

pub(crate) fn ids() -> Vec<String> {
    let mut v = vec!["default".to_string()];
    if let Ok(rd) = std::fs::read_dir(home()) {
        let mut extra: Vec<String> = rd
            .flatten()
            .filter(|e| e.path().is_dir())
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.strip_prefix(".claude-").map(str::to_string)
            })
            .filter(|n| valid_id(n))
            .collect();
        extra.sort();
        v.extend(extra);
    }
    v
}

pub(crate) fn tmux(args: &[&str]) -> Option<String> {
    let out = Command::new("tmux").args(args).env_remove("TMUX").output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

fn children(pid: u32) -> Vec<u32> {
    std::fs::read_to_string(format!("/proc/{pid}/task/{pid}/children"))
        .unwrap_or_default()
        .split_whitespace()
        .filter_map(|s| s.parse().ok())
        .collect()
}

fn is_claude(pid: u32) -> bool {
    let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    cmd.split(|b| *b == 0)
        .take(2)
        .any(|a| {
            let a = String::from_utf8_lossy(a);
            let base = a.rsplit('/').next().unwrap_or("");
            base == "claude" || a.ends_with("claude-code/cli.js")
        })
}

/// The claude process under a tmux pane, breadth-first, a few levels deep.
fn claude_pid(pane: u32) -> Option<u32> {
    let mut q = vec![pane];
    for _ in 0..4 {
        if let Some(p) = q.iter().copied().find(|p| is_claude(*p)) {
            return Some(p);
        }
        q = q.into_iter().flat_map(children).collect();
    }
    None
}

fn env_of(pid: u32, key: &str) -> Option<String> {
    let b = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let pre = format!("{key}=");
    b.split(|c| *c == 0)
        .map(|e| String::from_utf8_lossy(e).into_owned())
        .find_map(|e| e.strip_prefix(&pre).map(str::to_string))
}

/// Slot id of a config dir path.
fn id_of_dir(d: &str) -> String {
    let p = Path::new(d.trim_end_matches('/'));
    match p.file_name().map(|n| n.to_string_lossy().into_owned()) {
        Some(n) if n == ".claude" => "default".into(),
        Some(n) => n.strip_prefix(".claude-").unwrap_or("default").to_string(),
        None => "default".into(),
    }
}

pub(crate) struct Live {
    pub tmux: String,
    pub pid: u32,
    pub account: String,
    pub cwd: String,
}

/// Every tmux session running claude, with the slot it uses.
pub(crate) fn live() -> Vec<Live> {
    let Some(out) = tmux(&["list-panes", "-a", "-F", "#{session_name}\t#{pane_pid}\t#{pane_current_path}"]) else {
        return vec![];
    };
    let mut v = vec![];
    for l in out.lines() {
        let f: Vec<&str> = l.split('\t').collect();
        if f.len() < 3 {
            continue;
        }
        let Ok(pane) = f[1].parse() else { continue };
        let Some(pid) = claude_pid(pane) else { continue };
        let account = env_of(pid, "CLAUDE_CONFIG_DIR").map(|d| id_of_dir(&d)).unwrap_or_else(|| "default".into());
        let cwd = std::fs::read_link(format!("/proc/{pid}/cwd"))
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| f[2].to_string());
        v.push(Live { tmux: f[0].to_string(), pid, account, cwd });
    }
    v
}

pub(crate) fn limited(tmux_name: &str) -> bool {
    tmux(&["capture-pane", "-p", "-J", "-t", &format!("={tmux_name}"), "-S", "-15"])
        .map(|t| crate::agents::is_limit_text(&t))
        .unwrap_or(false)
}

pub fn list() -> Vec<AccountInfo> {
    let labels = labels();
    let live = live();
    ids()
        .into_iter()
        .map(|id| {
            let prof: serde_json::Value = std::fs::read(profile(&id))
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default();
            let oa = &prof["oauthAccount"];
            let s = |k: &str| oa[k].as_str().filter(|v| !v.is_empty()).map(str::to_string);
            let sessions: Vec<String> = live.iter().filter(|l| l.account == id).map(|l| l.tmux.clone()).collect();
            AccountInfo {
                label: labels.get(&id).cloned().unwrap_or_else(|| id.clone()),
                kind: "claude".into(),
                email: s("emailAddress"),
                plan: s("seatTier").or_else(|| s("userRateLimitTier")).or_else(|| s("billingType")),
                logged_in: dir(&id).join(".credentials.json").exists(),
                limited: sessions.iter().any(|t| limited(t)),
                sessions,
                id,
            }
        })
        .collect()
}

pub fn create(id: &str) -> Result<()> {
    if !valid_id(id) || id == "default" {
        bail!("account id: lowercase letters, digits, -, up to 24");
    }
    let d = dir(id);
    if d.exists() {
        bail!("account {id} exists already");
    }
    std::fs::create_dir_all(&d)?;
    Ok(())
}

/// Rename the slot dir aside; nothing is deleted.
pub fn remove(id: &str) -> Result<String> {
    if id == "default" || !valid_id(id) {
        bail!("the default account can't be removed");
    }
    if live().iter().any(|l| l.account == id) {
        bail!("{id} still has claude sessions running; switch them first");
    }
    let d = dir(id);
    if !d.is_dir() {
        bail!("no account {id}");
    }
    let ts = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
    let to = home().join(format!(".claude-{id}.removed-{ts}"));
    std::fs::rename(&d, &to)?;
    Ok(format!("removed {id} (kept as {})", to.display()))
}

pub(crate) fn env_for(id: &str) -> Vec<(String, String)> {
    if id.is_empty() || id == "default" {
        vec![]
    } else {
        vec![("CLAUDE_CONFIG_DIR".into(), dir(id).to_string_lossy().into_owned())]
    }
}

/// `NewTmux` under a slot.
pub fn new_tmux(name: &str, cwd: &str, cmd: &[String], account: &str) -> Result<String> {
    if !valid_id(account) && !account.is_empty() {
        bail!("bad account {account}");
    }
    if !account.is_empty() && account != "default" && !dir(account).is_dir() {
        bail!("no account {account}");
    }
    crate::tmux::create_env(name, cwd, cmd, &env_for(account))
}

/// Starts `claude` under the slot in tmux `login-<id>`. A logged-in slot
/// gets `/login` typed; a fresh one shows claude's own first-run login.
/// Calls `url` once with the OAuth link it prints (within 3 min).
pub fn login(id: &str, url: impl FnOnce(String) + Send + 'static) -> Result<String> {
    if !valid_id(id) || !dir(id).is_dir() {
        bail!("no account {id}");
    }
    let name = format!("login-{id}");
    let _ = tmux(&["kill-session", "-t", &format!("={name}")]);
    let fresh = !profile(id).exists();
    let t = crate::tmux::create_env(&name, "", &["claude".to_string()], &env_for(id))?;
    let tn = t.clone();
    std::thread::spawn(move || {
        let tgt = format!("={tn}");
        if !fresh {
            std::thread::sleep(std::time::Duration::from_secs(4));
            let _ = tmux(&["send-keys", "-t", &tgt, "-l", "/login"]);
            let _ = tmux(&["send-keys", "-t", &tgt, "Enter"]);
        }
        for _ in 0..180 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            let Some(txt) = tmux(&["capture-pane", "-p", "-J", "-t", &tgt, "-S", "-200"]) else { return };
            if let Some(u) = find_url(&txt) {
                url(u);
                return;
            }
        }
    });
    Ok(t)
}

fn find_url(t: &str) -> Option<String> {
    // claude wraps the link over several rows; capture -J joins wrapped lines,
    // but a hard-wrapped one needs the rows glued while they look like a URL.
    let lines: Vec<&str> = t.lines().map(str::trim).collect();
    for (i, l) in lines.iter().enumerate() {
        if let Some(p) = l.find("https://") {
            let mut u = l[p..].split_whitespace().next().unwrap_or("").to_string();
            for n in &lines[i + 1..] {
                if n.is_empty() || n.contains(' ') || n.starts_with("http") {
                    break;
                }
                u.push_str(n);
            }
            if u.contains("oauth") || u.contains("claude.ai") || u.contains("anthropic.com") {
                return Some(u);
            }
        }
    }
    None
}

/// Claude's project folder name for a cwd: every non-alphanumeric char → '-'.
pub(crate) fn slug(cwd: &str) -> String {
    cwd.chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

pub(crate) fn newest_jsonl(d: &Path) -> Option<(String, PathBuf)> {
    std::fs::read_dir(d)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .max_by_key(|(m, _)| *m)
        .map(|(_, p)| (p.file_stem().unwrap().to_string_lossy().into_owned(), p))
}

/// Move a running claude tmux session to another slot, same window and cwd.
pub fn switch(tmux_name: &str, to: &str) -> Result<String> {
    if !valid_id(to) || !dir(to).is_dir() {
        bail!("no account {to}");
    }
    if !dir(to).join(".credentials.json").exists() {
        bail!("{to} isn't logged in yet");
    }
    let l = live()
        .into_iter()
        .find(|l| l.tmux == tmux_name)
        .with_context(|| format!("{tmux_name} isn't running claude"))?;
    if l.account == to {
        bail!("{tmux_name} already uses {to}");
    }
    let s = slug(&l.cwd);
    let tgt = format!("={tmux_name}");
    if let Some((sid, src)) = newest_jsonl(&dir(&l.account).join("projects").join(&s)) {
        let dst = dir(to).join("projects").join(&s);
        std::fs::create_dir_all(&dst)?;
        std::fs::copy(&src, dst.join(format!("{sid}.jsonl")))?;
        let mut args: Vec<String> = vec!["respawn-pane".into(), "-k".into(), "-t".into(), tgt, "-c".into(), l.cwd.clone()];
        for (k, v) in env_for(to) {
            args.extend(["-e".into(), format!("{k}={v}")]);
        }
        if to == "default" {
            // respawn inherits the server env; make sure an old slot doesn't stick
            args.extend(["-e".into(), format!("CLAUDE_CONFIG_DIR={}", dir("default").display())]);
        }
        args.extend(["claude".into(), "--resume".into(), sid.clone()]);
        let a: Vec<&str> = args.iter().map(String::as_str).collect();
        tmux(&a).with_context(|| "tmux respawn-pane failed")?;
        let _ = l.pid;
        return Ok(format!("{tmux_name} resumed {sid} on {to}"));
    }
    // No transcript: fresh session on `to` with a handoff prompt.
    let screen = tmux(&["capture-pane", "-p", "-J", "-t", &tgt, "-S", "-60"]).unwrap_or_default();
    let git = Command::new("git")
        .args(["status", "-sb"])
        .current_dir(&l.cwd)
        .output()
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let prompt = format!(
        "You're taking over from another Claude session (account {}) in this folder. Its last screen:\n\n{}\n\ngit status:\n{}\nPick up the work where it left off. Start by saying in two lines what you think it was doing.",
        l.account,
        screen.trim(),
        git.trim()
    );
    let n = crate::tmux::create_env(&format!("{tmux_name}-{to}"), &l.cwd, &["claude".to_string(), prompt], &env_for(to))?;
    Ok(format!("no transcript found; started {n} on {to} with a handoff"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_and_slugs() {
        assert!(valid_id("work-2"));
        assert!(!valid_id("../x"));
        assert!(!valid_id("Work"));
        assert_eq!(slug("/home/herd/work/bramble"), "-home-herd-work-bramble");
        assert_eq!(id_of_dir("/home/h/.claude-x/"), "x");
        assert_eq!(id_of_dir("/home/h/.claude"), "default");
    }
    #[test]
    fn url_over_rows() {
        let t = "Browser didn't open? Use the url below:\n\nhttps://claude.ai/oauth/authorize?code=true&client_id=abc\n&redirect=xyz\n\nPaste code here:";
        assert_eq!(find_url(t).unwrap(), "https://claude.ai/oauth/authorize?code=true&client_id=abc&redirect=xyz");
    }
}
