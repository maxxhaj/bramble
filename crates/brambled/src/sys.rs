//! v5 low-level control: processes + signals, systemd units + journal, files.
//! Everything here is blocking; callers run it on `spawn_blocking`.
//!
//! Safety lines (the server enforces them, the UI only asks for confirmation):
//! - signals: only our own uid, never pid 1 or brambled itself; protected
//!   names (remote access + the agent runtime) need `force`.
//! - units: user units only. System units are listed but read-only.
//! - files: read anything we can; write only under $HOME, never ~/.ssh,
//!   atomically, refusing if the file changed since `expect_mtime`.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{bail, Context, Result};
use bramble_proto::{DirEntry, EntryKind, Proc, Sig, Unit, UnitOp, UnitScope};

/// A signal to any of these needs `force`: killing them cuts remote access or
/// every agent at once.
const PROTECTED: &[&str] = &[
    "sshd",
    "tailscaled",
    "tailscale",
    "mosh-server",
    "systemd",
    "dbus-daemon",
    "herdr",
    "brambled",
    "agent-deck",
    "tmux",
];
const READ_CAP: u32 = 8 << 20;

// ---------------------------------------------------------------- processes

/// Keeps last sample's cpu ticks so `cpu` is a rate, like top.
#[derive(Default)]
pub struct ProcSampler {
    prev: HashMap<u32, u64>,
    prev_at: Option<std::time::Instant>,
    users: HashMap<u32, String>,
}

fn clk_tck() -> f64 {
    (unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).max(1) as f64
}
fn page() -> u64 {
    (unsafe { libc::sysconf(libc::_SC_PAGESIZE) }).max(1) as u64
}
fn boot_time() -> i64 {
    fs::read_to_string("/proc/stat")
        .ok()
        .and_then(|s| {
            s.lines()
                .find_map(|l| l.strip_prefix("btime ").and_then(|v| v.trim().parse().ok()))
        })
        .unwrap_or(0)
}
fn users() -> HashMap<u32, String> {
    fs::read_to_string("/etc/passwd")
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let f: Vec<_> = l.split(':').collect();
            Some((f.get(2)?.parse().ok()?, f[0].to_string()))
        })
        .collect()
}
fn me() -> u32 {
    unsafe { libc::getuid() }
}

fn is_protected(comm: &str, cmd: &str) -> bool {
    let first = cmd.split_whitespace().next().unwrap_or("");
    let base = Path::new(first)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    PROTECTED
        .iter()
        .any(|p| comm == *p || base == *p || base.starts_with(&format!("{p}:")))
}

struct Stat {
    comm: String,
    state: char,
    ppid: u32,
    ticks: u64,
    start: u64,
}
fn stat(pid: u32) -> Option<Stat> {
    let s = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // comm is in parens and may hold spaces/parens: split at the LAST ')'.
    let (l, r) = (s.find('(')?, s.rfind(')')?);
    let comm = s[l + 1..r].to_string();
    let f: Vec<&str> = s[r + 2..].split_whitespace().collect();
    // f[0]=state f[1]=ppid … f[11]=utime f[12]=stime … f[19]=starttime
    Some(Stat {
        comm,
        state: f.first()?.chars().next()?,
        ppid: f.get(1)?.parse().ok()?,
        ticks: f.get(11)?.parse::<u64>().ok()? + f.get(12)?.parse::<u64>().ok()?,
        start: f.get(19)?.parse().ok()?,
    })
}

impl ProcSampler {
    pub fn sample(&mut self) -> Vec<Proc> {
        if self.users.is_empty() {
            self.users = users();
        }
        let now = std::time::Instant::now();
        let dt = self
            .prev_at
            .map(|t| now.duration_since(t).as_secs_f64())
            .unwrap_or(0.0);
        let (tck, pg, bt, uid_me, self_pid) =
            (clk_tck(), page(), boot_time(), me(), std::process::id());
        let mut out = Vec::new();
        let mut next = HashMap::new();
        for e in fs::read_dir("/proc").into_iter().flatten().flatten() {
            let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
                continue;
            };
            let Some(st) = stat(pid) else { continue };
            let uid = fs::metadata(e.path()).map(|m| m.uid()).unwrap_or(0);
            let cmdline = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            let command = if cmdline.is_empty() {
                format!("[{}]", st.comm)
            } else {
                String::from_utf8_lossy(&cmdline)
                    .trim_end_matches('\0')
                    .replace('\0', " ")
            };
            let mem = fs::read_to_string(format!("/proc/{pid}/statm"))
                .ok()
                .and_then(|s| s.split_whitespace().nth(1)?.parse::<u64>().ok())
                .unwrap_or(0)
                * pg;
            let cpu = match self.prev.get(&pid) {
                Some(&p) if dt > 0.0 => (st.ticks.saturating_sub(p) as f64 / tck / dt) as f32,
                _ => 0.0,
            };
            next.insert(pid, st.ticks);
            let cwd = fs::read_link(format!("/proc/{pid}/cwd"))
                .map(|p| p.display().to_string())
                .unwrap_or_default();
            out.push(Proc {
                pid,
                ppid: st.ppid,
                user: self
                    .users
                    .get(&uid)
                    .cloned()
                    .unwrap_or_else(|| uid.to_string()),
                cpu,
                mem,
                state: st.state,
                started_at: bt + (st.start as f64 / tck) as i64,
                protected: is_protected(&st.comm, &command),
                locked: uid != uid_me || pid == 1 || pid == self_pid,
                command,
                cwd,
            });
        }
        self.prev = next;
        self.prev_at = Some(now);
        out.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then(b.mem.cmp(&a.mem)));
        out
    }
}

pub fn signal(pid: u32, sig: Sig, force: bool) -> Result<String> {
    let st = stat(pid).with_context(|| format!("no process {pid}"))?;
    let uid = fs::metadata(format!("/proc/{pid}"))
        .map(|m| m.uid())
        .unwrap_or(0);
    if pid == 1 || pid == std::process::id() {
        bail!("refused: {pid} is {} (the server won't signal it)", st.comm);
    }
    if uid != me() {
        bail!("refused: {pid} ({}) belongs to another user", st.comm);
    }
    let cmd =
        String::from_utf8_lossy(&fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default())
            .replace('\0', " ");
    if is_protected(&st.comm, &cmd) && !force {
        bail!(
            "refused: {pid} ({}) is protected; send again with force to do it anyway",
            st.comm
        );
    }
    let (n, name) = match sig {
        Sig::Term => (libc::SIGTERM, "TERM"),
        Sig::Kill => (libc::SIGKILL, "KILL"),
        Sig::Stop => (libc::SIGSTOP, "STOP"),
        Sig::Cont => (libc::SIGCONT, "CONT"),
        Sig::Int => (libc::SIGINT, "INT"),
        Sig::Hup => (libc::SIGHUP, "HUP"),
    };
    if unsafe { libc::kill(pid as i32, n) } != 0 {
        bail!("kill {name} {pid}: {}", std::io::Error::last_os_error());
    }
    Ok(format!("{name} {pid} ({})", st.comm))
}

// ---------------------------------------------------------------- units

fn systemctl(scope: UnitScope) -> Command {
    let mut c = Command::new("systemctl");
    if scope == UnitScope::User {
        c.arg("--user");
    }
    c.arg("--no-pager");
    c
}

fn list_units(scope: UnitScope) -> Vec<Unit> {
    let Ok(out) = systemctl(scope)
        .args([
            "list-units",
            "--all",
            "--type=service,timer,socket",
            "--output=json",
        ])
        .output()
    else {
        return vec![];
    };
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let s = |u: &serde_json::Value, k: &str| {
        u.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string()
    };
    v.as_array()
        .into_iter()
        .flatten()
        .map(|u| Unit {
            name: s(u, "unit"),
            scope,
            description: s(u, "description"),
            load: s(u, "load"),
            active: s(u, "active"),
            sub: s(u, "sub"),
            controllable: scope == UnitScope::User,
        })
        .collect()
}

pub fn units() -> Vec<Unit> {
    let mut v = list_units(UnitScope::User);
    v.extend(list_units(UnitScope::System));
    v
}

fn unit_name_ok(u: &str) -> bool {
    !u.is_empty()
        && !u.starts_with('-')
        && u.chars()
            .all(|c| c.is_ascii_alphanumeric() || "@._-:\\".contains(c))
}

pub fn unit_action(unit: &str, scope: UnitScope, op: UnitOp) -> Result<String> {
    if !unit_name_ok(unit) {
        bail!("bad unit name {unit:?}");
    }
    if scope == UnitScope::System {
        bail!("refused: system units are read-only from bramble (ask Minhaj, then do it over ssh)");
    }
    let verb = match op {
        UnitOp::Start => "start",
        UnitOp::Stop => "stop",
        UnitOp::Restart => "restart",
    };
    if unit.starts_with("brambled") && op != UnitOp::Start {
        bail!("refused: {verb} brambled from inside brambled would cut this connection and every shell");
    }
    let out = systemctl(scope).args([verb, unit]).output()?;
    if !out.status.success() {
        bail!(
            "systemctl --user {verb} {unit}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(format!("{verb} {unit}"))
}

pub fn journal(unit: &str, scope: UnitScope, lines: u16) -> Result<Vec<String>> {
    if !unit_name_ok(unit) {
        bail!("bad unit name {unit:?}");
    }
    let mut c = Command::new("journalctl");
    if scope == UnitScope::User {
        c.arg("--user");
    }
    let n = lines.clamp(1, 2000).to_string();
    let out = c
        .args(["--no-pager", "-q", "-o", "short-iso", "-n", &n, "-u", unit])
        .output()?;
    if !out.status.success() {
        bail!(
            "journalctl: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(str::to_string)
        .collect())
}

// ---------------------------------------------------------------- files

pub fn home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into())
}
/// `~` and relative paths are taken from $HOME.
pub fn expand(p: &str) -> PathBuf {
    if p == "~" {
        home()
    } else if let Some(r) = p.strip_prefix("~/") {
        home().join(r)
    } else if Path::new(p).is_absolute() {
        PathBuf::from(p)
    } else {
        home().join(p)
    }
}
pub fn mtime(m: &fs::Metadata) -> i64 {
    m.mtime()
}

pub fn list_dir(path: &str) -> Result<(String, Vec<DirEntry>)> {
    let p = expand(path);
    let mut v = Vec::new();
    for e in fs::read_dir(&p)
        .with_context(|| format!("list {}", p.display()))?
        .flatten()
    {
        let Ok(m) = e.path().symlink_metadata() else {
            continue;
        };
        let ft = m.file_type();
        let kind = if ft.is_symlink() {
            EntryKind::Link
        } else if ft.is_dir() {
            EntryKind::Dir
        } else if ft.is_file() {
            EntryKind::File
        } else {
            EntryKind::Other
        };
        v.push(DirEntry {
            name: e.file_name().to_string_lossy().into_owned(),
            kind,
            size: m.len(),
            mtime: mtime(&m),
            mode: m.permissions().mode() & 0o7777,
        });
    }
    v.sort_by(|a, b| {
        (b.kind == EntryKind::Dir)
            .cmp(&(a.kind == EntryKind::Dir))
            .then(a.name.cmp(&b.name))
    });
    Ok((p.display().to_string(), v))
}

pub fn read_file(path: &str, max: u32) -> Result<(String, Vec<u8>, u64, i64, bool)> {
    let p = expand(path);
    let f = fs::File::open(&p).with_context(|| format!("open {}", p.display()))?;
    let m = f.metadata()?;
    if m.is_dir() {
        bail!("{} is a directory", p.display());
    }
    let cap = max.clamp(1, READ_CAP) as u64;
    let mut data = Vec::new();
    f.take(cap).read_to_end(&mut data)?;
    let truncated = (data.len() as u64) < m.len();
    Ok((p.display().to_string(), data, m.len(), mtime(&m), truncated))
}

pub fn write_file(path: &str, data: &[u8], expect_mtime: Option<i64>) -> Result<(String, i64)> {
    let p = expand(path);
    let h = home();
    // Judge the real location: resolve the parent (the file may not exist yet).
    let parent = p.parent().context("no parent dir")?;
    let real_parent =
        fs::canonicalize(parent).with_context(|| format!("{} doesn't exist", parent.display()))?;
    let real = real_parent.join(p.file_name().context("no file name")?);
    let real_home = fs::canonicalize(&h).unwrap_or(h);
    if !real.starts_with(&real_home) {
        bail!("refused: writes only go under {}", real_home.display());
    }
    if real.starts_with(real_home.join(".ssh")) {
        bail!("refused: ~/.ssh is never written from bramble");
    }
    let old = fs::metadata(&real).ok();
    if let (Some(want), Some(m)) = (expect_mtime, &old) {
        if mtime(m) != want {
            bail!(
                "refused: {} changed since you opened it; reload it first",
                real.display()
            );
        }
    }
    let tmp = real_parent.join(format!(
        ".{}.bramble-tmp",
        real.file_name().unwrap().to_string_lossy()
    ));
    {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    if let Some(m) = &old {
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(m.permissions().mode()));
    }
    fs::rename(&tmp, &real)?;
    Ok((
        real.display().to_string(),
        fs::metadata(&real).map(|m| mtime(&m)).unwrap_or(0),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn procs_sample_has_self() {
        let mut s = ProcSampler::default();
        let v = s.sample();
        let me = v
            .iter()
            .find(|p| p.pid == std::process::id())
            .expect("self in list");
        assert!(me.locked);
        assert!(v.iter().any(|p| p.pid == 1 && p.locked));
    }

    #[test]
    fn protected_names() {
        assert!(is_protected("sshd", "sshd: herd@pts/0"));
        assert!(is_protected("x", "/usr/sbin/tailscaled --state=x"));
        assert!(!is_protected("bash", "bash -l"));
    }

    #[test]
    fn signal_refusals() {
        assert!(signal(1, Sig::Term, true).is_err());
        assert!(signal(std::process::id(), Sig::Term, true).is_err());
    }

    #[test]
    fn write_rules() {
        assert!(write_file("/etc/bramble-test", b"x", None).is_err());
        assert!(write_file("~/.ssh/bramble-test", b"x", None).is_err());
        let p = "~/.cache/bramble-write-test";
        fs::create_dir_all(home().join(".cache")).unwrap();
        let (_, t) = write_file(p, b"one", None).unwrap();
        assert!(write_file(p, b"two", Some(t - 10)).is_err());
        write_file(p, b"two", Some(t)).unwrap();
        let (_, d, size, _, tr) = read_file(p, 2).unwrap();
        assert_eq!((d.as_slice(), size, tr), (&b"tw"[..], 3, true));
        fs::remove_file(home().join(".cache/bramble-write-test")).unwrap();
    }

    #[test]
    fn unit_rules() {
        assert!(unit_action("ssh.service", UnitScope::System, UnitOp::Restart).is_err());
        assert!(unit_action("--all", UnitScope::User, UnitOp::Stop).is_err());
        assert!(unit_action("brambled.service", UnitScope::User, UnitOp::Restart).is_err());
    }
}
