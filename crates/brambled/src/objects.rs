//! The live objects of the Field besides sessions: machine vitals, git repos,
//! listening ports, and the shared card layout. Polled cheaply and broadcast
//! only when they change.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use bramble_proto::{Card, Machine, Port, Repo, ServerMsg};
use parking_lot::Mutex;
use tokio::sync::broadcast;

#[derive(Default)]
pub struct World {
    pub machine: Mutex<Machine>,
    pub repos: Mutex<Vec<Repo>>,
    pub ports: Mutex<Vec<Port>>,
    pub layout: Mutex<Vec<Card>>,
    pub tmux: Mutex<Vec<bramble_proto::TmuxSession>>,
}

impl World {
    pub fn load() -> Self {
        let w = World::default();
        if let Ok(s) = std::fs::read_to_string(layout_path()) {
            if let Ok(cards) = serde_json::from_str(&s) {
                *w.layout.lock() = cards;
            }
        }
        w
    }

    /// Everything a newly connected device needs to draw the Field.
    pub fn snapshot(&self) -> Vec<ServerMsg> {
        vec![
            ServerMsg::Machine(self.machine.lock().clone()),
            ServerMsg::Repos(self.repos.lock().clone()),
            ServerMsg::Ports(self.ports.lock().clone()),
            ServerMsg::Layout(self.layout.lock().clone()),
        ]
    }

    pub fn set_layout(&self, cards: Vec<Card>) {
        let path = layout_path();
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        if let Ok(s) = serde_json::to_string(&cards) {
            let tmp = path.with_extension("tmp");
            if std::fs::write(&tmp, s).is_ok() {
                let _ = std::fs::rename(tmp, &path);
            }
        }
        *self.layout.lock() = cards;
    }
}

fn layout_path() -> PathBuf {
    let base = std::env::var("XDG_STATE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/state")
        });
    base.join("bramble/layout.json")
}

/// Poll forever: machine every 2 s, ports every 3 s, repos every 15 s.
pub async fn run(hub: std::sync::Arc<crate::Hub>, events: broadcast::Sender<ServerMsg>) {
    let world = &hub.world;
    let mut cpu = CpuSampler::default();
    let mut tick: u64 = 0;
    loop {
        let sessions: Vec<_> = hub.sessions.lock().values().cloned().collect();
        let mut any = false;
        for s in sessions {
            any |= s.detect_status();
        }
        if any {
            let _ = events.send(ServerMsg::Sessions(hub.list()));
        }
        if tick % 2 == 0 {
            let m = machine(&mut cpu);
            let changed = {
                let mut cur = world.machine.lock();
                let differs = significantly_different(&cur, &m);
                if differs {
                    *cur = m.clone();
                }
                differs
            };
            if changed {
                let _ = events.send(ServerMsg::Machine(m));
            }
        }
        if tick % 2 == 1 {
            let t = tokio::task::spawn_blocking(crate::tmux::list)
                .await
                .unwrap_or_default();
            {
                let live = t.clone();
                let sent = tokio::task::spawn_blocking(move || crate::comms::flush(&live))
                    .await
                    .unwrap_or_default();
                for m in sent {
                    let _ = events.send(ServerMsg::TeamMsg(m));
                }
            }
            if *world.tmux.lock() != t {
                let prev = std::mem::replace(&mut *world.tmux.lock(), t.clone());
                for n in crate::power::notifications(&prev, &t) {
                    let _ = events.send(n);
                }
                {
                    // inbox + checkpoints capture panes / run git: off the loop
                    let (p2, t2) = (prev.clone(), t.clone());
                    let ev = events.clone();
                    tokio::task::spawn_blocking(move || {
                        // v33 receipt: a new checkpoint = the agent picked up a prompt.
                        for cp in crate::checkpoints::on_change(&p2, &t2) {
                            let _ = ev.send(ServerMsg::Heard { tmux: cp.tmux, checkpoint: cp.id, prompt: cp.prompt, at: cp.ts.max(0) as u64 });
                        }
                        crate::inbox::on_change(&p2, &t2);
                        crate::rec::ensure(&t2.iter().map(|x| x.name.clone()).collect::<Vec<_>>());
                    });
                }
                let _ = events.send(ServerMsg::Tmux(t));
            }
        }
        if tick % 3 == 0 {
            let p = tokio::task::spawn_blocking(ports).await.unwrap_or_default();
            if *world.ports.lock() != p {
                *world.ports.lock() = p.clone();
                let _ = events.send(ServerMsg::Ports(p));
            }
        }
        if tick % 15 == 0 {
            let r = tokio::task::spawn_blocking(repos).await.unwrap_or_default();
            if *world.repos.lock() != r {
                *world.repos.lock() = r.clone();
                let _ = events.send(ServerMsg::Repos(r));
            }
        }
        tick += 1;
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

fn significantly_different(a: &Machine, b: &Machine) -> bool {
    (a.cpu - b.cpu).abs() > 0.02
        || (a.load1 - b.load1).abs() > 0.05
        || a.mem_used.abs_diff(b.mem_used) > b.mem_total / 200
        || a.disk_used.abs_diff(b.disk_used) > 64 << 20
        || a.host != b.host
}

// ---------- machine ----------

#[derive(Default)]
struct CpuSampler {
    last: Option<(u64, u64)>,
}

impl CpuSampler {
    fn sample(&mut self) -> f32 {
        let Ok(s) = std::fs::read_to_string("/proc/stat") else {
            return 0.0;
        };
        let Some(line) = s.lines().next() else {
            return 0.0;
        };
        let v: Vec<u64> = line
            .split_whitespace()
            .skip(1)
            .filter_map(|x| x.parse().ok())
            .collect();
        if v.len() < 5 {
            return 0.0;
        }
        let idle = v[3] + v[4];
        let total: u64 = v.iter().sum();
        let r = match self.last {
            Some((pi, pt)) if total > pt => 1.0 - (idle - pi) as f32 / (total - pt) as f32,
            _ => 0.0,
        };
        self.last = Some((idle, total));
        r.clamp(0.0, 1.0)
    }
}

fn machine(cpu: &mut CpuSampler) -> Machine {
    let mut m = Machine {
        host: crate::hostname(),
        cpu: cpu.sample(),
        ..Default::default()
    };
    m.cores = std::thread::available_parallelism()
        .map(|n| n.get() as u16)
        .unwrap_or(1);
    if let Ok(s) = std::fs::read_to_string("/proc/loadavg") {
        m.load1 = s
            .split_whitespace()
            .next()
            .and_then(|x| x.parse().ok())
            .unwrap_or(0.0);
    }
    if let Ok(s) = std::fs::read_to_string("/proc/meminfo") {
        let kb = |key: &str| -> u64 {
            s.lines()
                .find(|l| l.starts_with(key))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|x| x.parse::<u64>().ok())
                .unwrap_or(0)
                * 1024
        };
        m.mem_total = kb("MemTotal:");
        m.mem_used = m.mem_total.saturating_sub(kb("MemAvailable:"));
    }
    if let Ok(s) = std::fs::read_to_string("/proc/uptime") {
        m.uptime_s = s
            .split('.')
            .next()
            .and_then(|x| x.parse().ok())
            .unwrap_or(0);
    }
    let home = std::env::var("HOME").unwrap_or("/".into());
    if let Ok(c) = std::ffi::CString::new(home) {
        let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
        if unsafe { libc::statvfs(c.as_ptr(), &mut st) } == 0 {
            let f = st.f_frsize as u64;
            m.disk_total = st.f_blocks as u64 * f;
            m.disk_used = (st.f_blocks - st.f_bfree) as u64 * f;
        }
    }
    m
}

// ---------- ports ----------

/// Listening TCP sockets owned by this user, from /proc (no `ss` needed).
fn ports() -> Vec<Port> {
    use std::collections::{BTreeMap, HashMap};
    let uid = unsafe { libc::getuid() };
    // inode -> (port, local_only)
    let mut socks: HashMap<u64, (u16, bool)> = HashMap::new();
    for (file, v6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
        let Ok(s) = std::fs::read_to_string(file) else {
            continue;
        };
        for l in s.lines().skip(1) {
            let f: Vec<&str> = l.split_whitespace().collect();
            if f.len() < 10 || f[3] != "0A" || f[7].parse::<u32>().ok() != Some(uid) {
                continue;
            }
            let Some((addr, port)) = f[1].split_once(':') else {
                continue;
            };
            let Ok(port) = u16::from_str_radix(port, 16) else {
                continue;
            };
            let local = if v6 {
                addr == "00000000000000000000000001000000"
            } else {
                addr.ends_with("7F") // 127.x.x.x, little-endian hex
            };
            if let Ok(inode) = f[9].parse::<u64>() {
                socks.insert(inode, (port, local));
            }
        }
    }
    // inode -> pid, by walking our own processes' fds
    let mut owner: HashMap<u64, u32> = HashMap::new();
    if let Ok(rd) = std::fs::read_dir("/proc") {
        for e in rd.flatten() {
            let Ok(pid) = e.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let Ok(fds) = std::fs::read_dir(e.path().join("fd")) else {
                continue;
            };
            for fd in fds.flatten() {
                if let Ok(t) = std::fs::read_link(fd.path()) {
                    let t = t.to_string_lossy();
                    if let Some(n) = t.strip_prefix("socket:[").and_then(|x| x.strip_suffix(']')) {
                        if let Ok(n) = n.parse() {
                            if socks.contains_key(&n) {
                                owner.insert(n, pid);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut by_port: BTreeMap<u16, Port> = BTreeMap::new();
    for (inode, (port, local)) in socks {
        let pid = owner.get(&inode).copied();
        let (process, cwd) = pid
            .map(|p| {
                let comm = std::fs::read_to_string(format!("/proc/{p}/comm"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                let cwd = std::fs::read_link(format!("/proc/{p}/cwd"))
                    .map(|c| c.to_string_lossy().into_owned())
                    .unwrap_or_default();
                (comm, cwd)
            })
            .unwrap_or_default();
        let e = by_port.entry(port).or_insert(Port {
            port,
            local_only: local,
            pid,
            process,
            cwd,
        });
        e.local_only &= local;
    }
    by_port.into_values().collect()
}

// ---------- repos ----------

fn repos() -> Vec<Repo> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let root = std::env::var("BRAMBLE_REPOS")
        .map(PathBuf::from)
        .unwrap_or(home.join("work"));
    let mut found = Vec::new();
    find_repos(&root, 0, &mut found);
    let mut out: Vec<Repo> = found.iter().filter_map(|p| repo(p)).collect();
    out.sort_by(|a, b| b.last_commit_at.cmp(&a.last_commit_at));
    out
}

fn find_repos(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
    if depth > 2 || out.len() > 200 {
        return;
    }
    if dir.join(".git").exists() {
        out.push(dir.to_path_buf());
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.flatten() {
        let name = e.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name == "node_modules" || name == "target" {
            continue;
        }
        if e.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            find_repos(&e.path(), depth + 1, out);
        }
    }
}

fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let o = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .output()
        .ok()?;
    o.status
        .success()
        .then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
}

fn repo(dir: &Path) -> Option<Repo> {
    let status = git(dir, &["status", "--porcelain=v2", "--branch"])?;
    let mut r = Repo {
        path: dir.to_string_lossy().into_owned(),
        name: dir.file_name()?.to_string_lossy().into_owned(),
        branch: String::new(),
        dirty: 0,
        ahead: 0,
        behind: 0,
        last_commit: String::new(),
        last_commit_at: 0,
    };
    for l in status.lines() {
        if let Some(b) = l.strip_prefix("# branch.head ") {
            r.branch = b.to_string();
        } else if let Some(ab) = l.strip_prefix("# branch.ab ") {
            let mut it = ab.split_whitespace();
            r.ahead = it
                .next()
                .and_then(|x| x.trim_start_matches('+').parse().ok())
                .unwrap_or(0);
            r.behind = it
                .next()
                .and_then(|x| x.trim_start_matches('-').parse().ok())
                .unwrap_or(0);
        } else if !l.starts_with('#') {
            r.dirty += 1;
        }
    }
    if let Some(log) = git(dir, &["log", "-1", "--format=%ct%x09%s"]) {
        if let Some((t, s)) = log.split_once('\t') {
            r.last_commit_at = t.parse().unwrap_or(0);
            r.last_commit = s.to_string();
        }
    }
    Some(r)
}
