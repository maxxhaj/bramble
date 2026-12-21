//! brambled: owns agent terminals on the VM and streams their *state* to
//! clients. `brambled serve` runs the daemon; `brambled bridge` pipes the
//! protocol over stdio, so `ssh bramble brambled bridge` is a transport that
//! works anywhere ssh does (campus :443 included).

mod agents;
mod apps;
mod prs;
mod projtasks;
mod artifacts;
mod comms;
mod gitops;
mod lsp;
mod objects;
mod power;
mod quic;
mod session;
mod sys;
mod tasks;
mod tmux;
mod accounts;
mod worktrees;
mod usage;
mod inbox;
mod checkpoints;
mod policy;
mod audit;
mod rec;
mod since;
mod push;
mod knife;
mod mesh;
mod vault;
mod reap;
mod project;
mod origin;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use bramble_proto::{
    read_msg, write_msg, AgentKind, ClientMsg, Member, Cursor, Frame, Role, Row, ServerMsg, SessionId,
    MIN_VERSION, VERSION,
};
use parking_lot::Mutex;
use session::Session;
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

/// Minimum gap between frames to one client for one session (~60 fps cap).
const FRAME_GAP: Duration = Duration::from_millis(16);
/// Wait this long after a change before snapshotting, so one write burst is one frame.
const GATHER: Duration = Duration::from_millis(1);

#[derive(Default)]
pub struct Hub {
    pub world: objects::World,
    pub sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    next_id: Mutex<SessionId>,
    pub runs: agents::Runs,
    pub tasks: tasks::Tasks,
    pub cards: knife::Cards,
    pub schedule: knife::Schedule,
    pub prompts: knife::Prompts,
    pub rails: knife::Rails,
    /// Who sets each terminal's size: (client id, device name). See TakeSize.
    pub size_owner: Mutex<HashMap<SessionId, (u64, String)>>,
    next_client: AtomicU64,
    /// Spawn sessions run in a tmux session of their own (so a brambled
    /// restart can't kill them); Kill on one ends that tmux session.
    pub owned: Mutex<HashMap<SessionId, String>>,
    pub clients: AtomicU64,
}

impl Hub {
    pub fn list(&self) -> Vec<bramble_proto::SessionInfo> {
        let mut v: Vec<_> = self.sessions.lock().values().map(|s| s.info()).collect();
        v.sort_by_key(|i| i.id);
        v
    }
    fn get(&self, id: SessionId) -> Option<Arc<Session>> {
        self.sessions.lock().get(&id).cloned()
    }
}

pub fn socket_path() -> PathBuf {
    if let Ok(p) = std::env::var("BRAMBLE_SOCKET") {
        return p.into();
    }
    match std::env::var("XDG_RUNTIME_DIR") {
        Ok(d) => PathBuf::from(d).join("brambled.sock"),
        Err(_) => PathBuf::from(format!(
            "/tmp/brambled-{}.sock",
            std::env::var("USER").unwrap_or_default()
        )),
    }
}

/// What a view-only device may send: reads and watches, nothing that types,
/// spawns, writes or changes settings.
fn read_only(m: &ClientMsg) -> bool {
    // variant name off the serde form: "Unit" or {"Name": ...}
    let v = serde_json::to_value(m).unwrap_or_default();
    let name = match &v {
        serde_json::Value::String(s) => s.as_str(),
        serde_json::Value::Object(o) => o.keys().next().map(|k| k.as_str()).unwrap_or(""),
        _ => "",
    };
    const OK: &[&str] = &[
        "Hello", "Subscribe", "Unsubscribe", "ListSessions", "Ping", "OpenRun", "CloseRun", "GetDiff", "Watch",
        "GetJournal", "ListDir", "ReadFile", "GitStatus", "GitDiff", "Search", "DiskUsage", "GetTimers", "WatchNet",
        "TmuxRead", "TeamLog", "GetAccounts", "Artifacts", "ReadChunk", "Tail", "TailStop", "Prs", "PrGet", "GetState",
        "Worktrees", "WatchFiles", "ProjectTasks", "Blame", "AttachTmuxView", "WatchAccounts", "WatchInbox",
        "ListCheckpoints", "WatchUsage", "GetPolicy", "SuggestRules", "ListRecordings", "Replay", "ReplayStop", "Since",
        "ListDevices", "GetAudit", "ClipGet", "GetPush", "SetPush", "TestPush", "ExtList", "BeamList", "ListSchedules",
    ];
    OK.contains(&name)
}

#[tokio::main]
async fn main() -> Result<()> {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "serve" => serve().await,
        "bridge" => bridge().await,
        // tmux pipe-pane target: `brambled rec DIR NAME` records stdin
        "rec" => {
            let a: Vec<String> = std::env::args().collect();
            rec::record(std::path::Path::new(a.get(2).map(|s| s.as_str()).unwrap_or(".")), a.get(3).map(|s| s.as_str()).unwrap_or(""))
        }
        // QUIC identity: print this server's endpoint id / list or pair devices.
        "id" => {
            println!("{}", quic::server_id()?);
            Ok(())
        }
        "devices" => {
            for (id, name) in quic::devices() {
                println!("{id} {name}");
            }
            Ok(())
        }
        "pair-qr" => {
            let t = quic::new_token()?;
            let link = format!("bramble://pair?server={}&token={t}", quic::server_id()?);
            let q = qrcode::QrCode::new(link.as_bytes())?;
            println!(
                "{}",
                q.render::<qrcode::render::unicode::Dense1x2>()
                    .quiet_zone(true)
                    .build()
            );
            println!("{link}\nScan with the bramble app within 10 minutes (one use).");
            Ok(())
        }
        "unpair" => {
            let Some(id) = std::env::args().nth(2) else {
                anyhow::bail!("usage: brambled unpair <device-endpoint-id|name>")
            };
            println!("removed {}", quic::unpair(&id)?);
            Ok(())
        }
        "pair" => {
            let a: Vec<String> = std::env::args().skip(2).collect();
            let Some(id) = a.first() else {
                anyhow::bail!("usage: brambled pair <device-endpoint-id> [name]")
            };
            quic::pair(id, &a[1..].join(" "))?;
            println!("paired {id}");
            Ok(())
        }
        _ => {
            eprintln!("usage: brambled serve | bridge | id | devices | pair <id> [name]");
            std::process::exit(2);
        }
    }
}

async fn bridge() -> Result<()> {
    let path = socket_path();
    let sock = UnixStream::connect(&path)
        .await
        .with_context(|| format!("connect {}", path.display()))?;
    let (mut sr, mut sw) = sock.into_split();
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    tokio::select! {
        r = tokio::io::copy(&mut stdin, &mut sw) => { r?; }
        r = tokio::io::copy(&mut sr, &mut stdout) => { r?; }
    }
    Ok(())
}

/// Create `p` (and parents) and make it 0700: state dirs hold device ids,
/// keys and team messages.
pub fn private_dir(p: &std::path::Path) -> Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(p)?;
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

/// Atomically replace `p` with a 0600 file.
pub fn write_private(p: &std::path::Path, data: &[u8]) -> Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let tmp = p.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(&tmp, p)?;
    Ok(())
}

/// Tighten state left by older versions (dirs were 0775, files 0664).
fn harden_state() {
    use std::os::unix::fs::PermissionsExt;
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default());
    for d in [
        home.join(".config/bramble"),
        home.join(".local/share/bramble"),
    ] {
        let Ok(it) = walk(&d) else { continue };
        for (p, is_dir) in it {
            let _ = std::fs::set_permissions(
                &p,
                std::fs::Permissions::from_mode(if is_dir { 0o700 } else { 0o600 }),
            );
        }
    }
}

fn walk(d: &std::path::Path) -> std::io::Result<Vec<(std::path::PathBuf, bool)>> {
    let mut out = vec![(d.to_path_buf(), true)];
    for e in std::fs::read_dir(d)? {
        let e = e?;
        let ft = e.file_type()?;
        if ft.is_dir() {
            out.extend(walk(&e.path())?);
        } else if ft.is_file() {
            out.push((e.path(), false));
        }
    }
    Ok(out)
}

async fn serve() -> Result<()> {
    harden_state();
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("bind {}", path.display()))?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    eprintln!(
        "brambled {} listening on {}",
        env!("CARGO_PKG_VERSION"),
        path.display()
    );
    let hub = Arc::new(Hub {
        world: objects::World::load(),
        sessions: Default::default(),
        next_id: Default::default(),
        runs: Default::default(),
        tasks: tasks::Tasks::load(),
        cards: knife::Cards::load(),
        schedule: knife::Schedule::load(),
        prompts: knife::Prompts::load(),
        rails: knife::Rails::load(),
        size_owner: Default::default(),
        next_client: AtomicU64::new(1),
        owned: Default::default(),
        clients: AtomicU64::new(0),
    });
    // Streaming agent text sends many small events; keep room for bursts.
    let (events, _) = broadcast::channel::<ServerMsg>(1024);
    // Runs outlive brambled (own scopes): reattach to the ones still going.
    hub.runs.load(events.clone());
    // "since you left": sample per-session cost every 5 min
    tokio::spawn(async {
        loop {
            let _ = tokio::task::spawn_blocking(since::sample).await;
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    });
    {
        // Task states follow their agents; diff stats follow the worktree.
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let h = hub.clone();
                let changed = tokio::task::spawn_blocking(move || h.tasks.refresh(&h.runs.list()))
                    .await
                    .unwrap_or(false);
                if changed {
                    let _ = events.send(ServerMsg::Tasks(hub.tasks.snapshot()));
                }
            }
        });
    }
    {
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move { objects::run(hub, events).await });
    }
    {
        // v33 night scheduler: fires due jobs with nobody connected.
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(15)).await;
                // Rails: re-send standing rules after /clear or a new agent session.
                let h = hub.clone();
                if let Ok(again) = tokio::task::spawn_blocking(move || h.rails.due()).await {
                    for (tmux, text) in again {
                        crate::comms::queue(&tmux, &text);
                    }
                }
                let due = hub.schedule.due();
                if due.is_empty() {
                    continue;
                }
                for s in due {
                    fire(&hub, &events, s).await;
                }
                let _ = events.send(ServerMsg::Schedules(hub.schedule.list()));
            }
        });
    }
    {
        // v33 beam: announce changes in ~/beam.
        let events = events.clone();
        tokio::spawn(async move {
            let mut last = None;
            loop {
                if let Ok((dir, files)) = tokio::task::spawn_blocking(knife::beam_list).await {
                    let sig: Vec<(String, u64, u64)> = files.iter().map(|f| (f.name.clone(), f.size, f.mtime)).collect();
                    if last.as_ref().is_some_and(|l| *l != sig) {
                        let _ = events.send(ServerMsg::Beam { dir, files });
                    }
                    last = Some(sig);
                }
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        });
    }
    {
        // Runs that hit a usage limit continue on the next logged-in account.
        let (ltx, mut lrx) = mpsc::unbounded_channel();
        let _ = agents::LIMITS.set(ltx);
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            while let Some(run) = lrx.recv().await {
                let (h, ev) = (hub.clone(), events.clone());
                match tokio::task::spawn_blocking(move || h.runs.switch_account(run, None, ev))
                    .await
                {
                    Ok(Ok((new, acct))) => {
                        follow_move(&hub, run, new.id());
                        let _ = events.send(ServerMsg::Notify {
                            title: "Usage limit: switched account".into(),
                            body: format!("Run {run} continues as run {} on {acct}", new.id()),
                            tmux: None,
                        });
                        let _ = events.send(ServerMsg::RunMoved {
                            from: run,
                            to: new.id(),
                            reason: format!("usage limit, now on {acct}"),
                        });
                    }
                    Ok(Err(e)) => {
                        if let Some(r) = hub.runs.get(run) {
                            r.note(format!(
                                "Usage limit hit and no account to switch to: {e:#}"
                            ));
                        }
                        let _ = events.send(ServerMsg::Notify {
                            title: "Usage limit hit".into(),
                            body: format!("Run {run}: {e:#}"),
                            tmux: None,
                        });
                    }
                    Err(_) => {}
                }
            }
        });
    }
    {
        // v25 Health every 5 s.
        let (hub, events) = (hub.clone(), events.clone());
        let started = std::time::Instant::now();
        tokio::spawn(async move {
            let cores = std::thread::available_parallelism().map(|n| n.get() as u32).unwrap_or(1);
            loop {
                tokio::time::sleep(Duration::from_secs(5)).await;
                let load1 = std::fs::read_to_string("/proc/loadavg")
                    .ok()
                    .and_then(|s| s.split_whitespace().next().and_then(|v| v.parse().ok()))
                    .unwrap_or(0.0);
                let sessions = hub.world.tmux.lock().len() as u32 + hub.runs.list().iter().filter(|r| r.alive).count() as u32;
                let _ = events.send(ServerMsg::Health {
                    uptime_s: started.elapsed().as_secs(),
                    load1,
                    cores,
                    sessions,
                    clients: hub.clients.load(Ordering::Relaxed) as u32,
                });
            }
        });
    }
    {
        // v25 Bye: tell clients before we go; sessions and runs live on.
        let events = events.clone();
        tokio::spawn(async move {
            use tokio::signal::unix::{signal, SignalKind};
            let (Ok(mut term), Ok(mut int)) = (signal(SignalKind::terminate()), signal(SignalKind::interrupt())) else {
                return;
            };
            tokio::select! { _ = term.recv() => {}, _ = int.recv() => {} }
            let _ = events.send(ServerMsg::Bye { reason: "restarting".into() });
            // Let the writers flush the Bye out.
            tokio::time::sleep(Duration::from_millis(300)).await;
            std::process::exit(0);
        });
    }
    {
        // v35 Pip Mesh: handoffs become cards, mail becomes a notification
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(mesh::watch(hub, events));
    }
    // v37 reaper: idle plain shells and dead panes, every 10 min
    tokio::spawn(reap::every());
    {
        // v37 viewer: announce new artifacts (out/, artifacts/ pages, images, PDFs...) once a minute
        let events = events.clone();
        tokio::spawn(async move {
            let mut seen = bramble_view::Seen::open(&bramble_scheduler::state("artifacts-seen.txt"));
            loop {
                let items = tokio::task::spawn_blocking(|| artifacts::list(1, 300)).await.unwrap_or_default();
                for a in seen.fresh(&items, |a| format!("{}@{}", a.rel, a.mtime)).into_iter().take(5) {
                    let _ = events.send(ServerMsg::ArtifactNew { project: a.project.clone(), rel: a.rel.clone(), kind: a.kind.clone(), mtime: a.mtime });
                }
                tokio::time::sleep(Duration::from_secs(60)).await;
            }
        });
    }
    if std::env::var_os("BRAMBLE_NO_QUIC").is_none() {
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            if let Err(e) = quic::run(hub, events).await {
                eprintln!("quic disabled: {e:#}");
            }
        });
    }
    loop {
        let (stream, _) = listener.accept().await?;
        let (r, w) = stream.into_split();
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            if let Err(e) = client(hub, events, r, w, None).await {
                eprintln!("client ended: {e:#}");
            }
        });
    }
}

/// Serve one client over any byte stream (unix socket now, QUIC later).
pub(crate) async fn client<R, W>(
    hub: Arc<Hub>,
    events: broadcast::Sender<ServerMsg>,
    mut r: R,
    mut w: W,
    peer: Option<String>,
) -> Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    // Small bound: if the network is slow, frame tasks block and re-render
    // the *latest* screen afterwards instead of queueing stale ones.
    let (tx, mut rx) = mpsc::channel::<ServerMsg>(4);
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if write_msg(&mut w, &m).await.is_err() {
                break;
            }
        }
    });
    let mut ev = events.subscribe();
    let etx = tx.clone();
    // Runs this client has open: only their blocks are forwarded.
    let open: Arc<Mutex<HashSet<u32>>> = Default::default();
    let open_fwd = open.clone();
    let me = hub.next_client.fetch_add(1, Ordering::Relaxed);
    hub.clients.fetch_add(1, Ordering::Relaxed);
    struct Gone(Arc<Hub>);
    impl Drop for Gone {
        fn drop(&mut self) {
            self.0.clients.fetch_sub(1, Ordering::Relaxed);
        }
    }
    let _gone = Gone(hub.clone());
    // Newer messages only go to clients whose Hello version can decode them.
    let ver = Arc::new(AtomicU16::new(0));
    let ver_fwd = ver.clone();
    let mut device = String::from("?");
    let mut watcher: Option<JoinHandle<()>> = None;
    let mut acct_watch: Option<JoinHandle<()>> = None;
    let mut inbox_watch: Option<JoinHandle<()>> = None;
    let mut replay_next: u32 = 0;
    let mut replays: std::collections::HashMap<u32, std::sync::Arc<std::sync::atomic::AtomicBool>> = Default::default();
    let mut usage_watch: Option<JoinHandle<()>> = None;
    let mut net_watch: Option<JoinHandle<()>> = None;
    let mut lsps: HashMap<u32, mpsc::Sender<Vec<u8>>> = HashMap::new();
    // v15 log tails: id -> follower task, aborted on TailStop or disconnect.
    let mut tails: HashMap<u32, tokio::task::JoinHandle<()>> = HashMap::new();
    // v20: worktree watcher for this client (Worktrees{repo:""}), aborted on disconnect.
    let mut wt_watch: Option<tokio::task::JoinHandle<()>> = None;
    let mut file_watch: Option<tokio::task::JoinHandle<()>> = None;
    // v9 Exec: id -> process group, so ExecKill can stop it.
    let execs: Arc<Mutex<HashMap<u32, i32>>> = Arc::new(Mutex::new(HashMap::new()));
    let hub_fwd = hub.clone();
    let event_fwd = tokio::spawn(async move {
        loop {
            let m = match ev.recv().await {
                Ok(m) => m,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            if matches!(m, ServerMsg::Tmux(_)) && ver_fwd.load(Ordering::Relaxed) < 6 {
                continue;
            }
            if matches!(m, ServerMsg::TeamMsg(_)) && ver_fwd.load(Ordering::Relaxed) < 12 {
                continue;
            }
            if matches!(m, ServerMsg::Clip { .. }) && ver_fwd.load(Ordering::Relaxed) < 15 {
                continue;
            }
            if matches!(m, ServerMsg::Worktrees { .. }) && ver_fwd.load(Ordering::Relaxed) < 20 {
                continue;
            }
            if matches!(m, ServerMsg::State { .. }) && ver_fwd.load(Ordering::Relaxed) < 19 {
                continue;
            }
            if matches!(m, ServerMsg::RunMoved { .. }) && ver_fwd.load(Ordering::Relaxed) < 11 {
                continue;
            }
            if matches!(
                m,
                ServerMsg::Ext { .. }
                    | ServerMsg::TaskExtras(_)
                    | ServerMsg::Beam { .. }
                    | ServerMsg::Card(_)
                    | ServerMsg::CardAnswered { .. }
                    | ServerMsg::Schedules(_)
                    | ServerMsg::Rails(_)
                    | ServerMsg::Heard { .. }
            ) && ver_fwd.load(Ordering::Relaxed) < 33
            {
                continue;
            }
            if matches!(m, ServerMsg::ScheduleDone(_)) && ver_fwd.load(Ordering::Relaxed) < 34 {
                continue;
            }
            if matches!(m, ServerMsg::Mesh(_)) && ver_fwd.load(Ordering::Relaxed) < 35 {
                continue;
            }
            if matches!(m, ServerMsg::Auto { .. }) && ver_fwd.load(Ordering::Relaxed) < 41 {
                continue;
            }
            if matches!(m, ServerMsg::RunModes(_) | ServerMsg::ModeSet { .. }) && ver_fwd.load(Ordering::Relaxed) < 40 {
                continue;
            }
            if matches!(m, ServerMsg::TaskOrigins(_)) && ver_fwd.load(Ordering::Relaxed) < 38 {
                continue;
            }
            if matches!(m, ServerMsg::ArtifactNew { .. }) && ver_fwd.load(Ordering::Relaxed) < 37 {
                continue;
            }
            // v32 Show: older clients that know Jupyter (v15+) open the same page through it.
            let m = match m {
                ServerMsg::Show { port, url, .. } if ver_fwd.load(Ordering::Relaxed) < 32 => {
                    if ver_fwd.load(Ordering::Relaxed) < 15 {
                        continue;
                    }
                    ServerMsg::Jupyter { port, url }
                }
                m => m,
            };
            if matches!(m, ServerMsg::Notify { .. }) && ver_fwd.load(Ordering::Relaxed) < 9 {
                continue;
            }
            if matches!(m, ServerMsg::Bye { .. } | ServerMsg::Health { .. })
                && ver_fwd.load(Ordering::Relaxed) < 25
            {
                continue;
            }
            if let ServerMsg::Block { run, .. } = &m {
                if !open_fwd.lock().contains(run) {
                    continue;
                }
            }
            // Broadcast carries the new owner's id in `device` as "id\tname";
            // each client gets its own `you`.
            let m = match m {
                ServerMsg::SizeOwner {
                    session, device, ..
                } => {
                    if ver_fwd.load(Ordering::Relaxed) < 5 {
                        continue;
                    }
                    let (id, name) = device.split_once('\t').unwrap_or(("0", &device));
                    ServerMsg::SizeOwner {
                        session,
                        you: id.parse::<u64>().ok() == Some(me),
                        device: name.to_string(),
                    }
                }
                m => m,
            };
            let tasks_sent = matches!(m, ServerMsg::Tasks(_));
            if etx.send(m).await.is_err() {
                break;
            }
            if tasks_sent && ver_fwd.load(Ordering::Relaxed) >= 33 {
                let x = hub_fwd.prompts.extras(&hub_fwd.tasks.snapshot(), &hub_fwd.runs.list());
                if etx.send(ServerMsg::TaskExtras(x)).await.is_err() {
                    break;
                }
            }
        }
    });

    let mut subs: HashMap<SessionId, (JoinHandle<()>, watch::Sender<u32>)> = HashMap::new();
    let result = async {
        while let Some(msg) = read_msg::<_, ClientMsg>(&mut r).await? {
            if let Some(d) = &peer {
                if !read_only(&msg) && quic::is_view_only(d) {
                    tx.send(ServerMsg::Error("this device is view-only".into())).await?;
                    continue;
                }
            }
            // v39: NewTask is NewTaskWith without a model
            let msg = match msg {
                ClientMsg::NewTask { repo, title, prompt, kind } => ClientMsg::NewTaskWith { repo, title, prompt, kind, model: None },
                m => m,
            };
            match msg {
                ClientMsg::Hello {
                    version, device: d, ..
                } => {
                    tx.send(ServerMsg::Welcome {
                        version: VERSION,
                        server: hostname(),
                    })
                    .await?;
                    if !(MIN_VERSION..=VERSION).contains(&version) {
                        tx.send(ServerMsg::Error(format!(
                            "protocol {version} not in {MIN_VERSION}..={VERSION}"
                        )))
                        .await?;
                    }
                    ver.store(version, Ordering::Relaxed);
                    if version >= 27 {
                        tx.send(ServerMsg::Addrs(quic::direct_addrs())).await?;
                    }
                    device = d;
                    tx.send(ServerMsg::Sessions(hub.list())).await?;
                    for m in hub.world.snapshot() {
                        tx.send(m).await?;
                    }
                    tx.send(ServerMsg::Runs(hub.runs.list())).await?;
                    tx.send(ServerMsg::Tasks(hub.tasks.snapshot())).await?;
                    if version >= 38 {
                        tx.send(ServerMsg::TaskOrigins(origin::all())).await?;
                    }
                    if version >= 40 {
                        tx.send(ServerMsg::RunModes(run_modes(&hub))).await?;
                    }
                    if version >= 41 {
                        tx.send(auto_msg()).await?;
                    }
                    if version >= 33 {
                        tx.send(ServerMsg::TaskExtras(hub.prompts.extras(&hub.tasks.snapshot(), &hub.runs.list()))).await?;
                        for c in hub.cards.open() {
                            tx.send(ServerMsg::Card(c)).await?;
                        }
                        tx.send(ServerMsg::Rails(hub.rails.list())).await?;
                    }
                    if version >= 6 {
                        let t = hub.world.tmux.lock().clone();
                        let t = if t.is_empty() {
                            tokio::task::spawn_blocking(tmux::list).await?
                        } else {
                            t
                        };
                        tx.send(ServerMsg::Tmux(t)).await?;
                    }
                }
                ClientMsg::GitStatus { repo } => {
                    match tokio::task::spawn_blocking(move || gitops::status(&repo)).await? {
                        Ok(g) => tx.send(ServerMsg::Git(g)).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::GitDiff { repo, path, staged } => {
                    let (r, p) = (repo.clone(), path.clone());
                    match tokio::task::spawn_blocking(move || gitops::diff(&r, &p, staged)).await? {
                        Ok(diff) => {
                            tx.send(ServerMsg::GitDiff {
                                repo,
                                path,
                                staged,
                                diff,
                            })
                            .await?
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::GitAct { repo, op } => {
                    let r = repo.clone();
                    let res = tokio::task::spawn_blocking(move || gitops::act(&r, op)).await?;
                    tx.send(done_or_err(res)).await?;
                    if let Ok(g) =
                        tokio::task::spawn_blocking(move || gitops::status(&repo)).await?
                    {
                        tx.send(ServerMsg::Git(g)).await?;
                    }
                }
                ClientMsg::Search {
                    root,
                    query,
                    content,
                    max,
                } => {
                    let q = query.clone();
                    match tokio::task::spawn_blocking(move || {
                        gitops::search(&root, &q, content, max)
                    })
                    .await?
                    {
                        Ok((root, hits, truncated)) => {
                            tx.send(ServerMsg::SearchResults {
                                root,
                                query,
                                hits,
                                truncated,
                            })
                            .await?
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::NewTeam { name, cwd, lead, workers } => {
                    let seat = |kind| Member { kind, model: String::new(), cwd: String::new() };
                    let (lead, workers) = (seat(lead), workers.into_iter().map(seat).collect());
                    new_team(&hub, &events, &tx, name, cwd, lead, workers).await?;
                }
                ClientMsg::NewTeam2 { name, cwd, lead, workers } => {
                    new_team(&hub, &events, &tx, name, cwd, lead, workers).await?;
                }
                ClientMsg::NewTmux { name, cwd, cmd } => {
                    let name =
                        match tokio::task::spawn_blocking(move || tmux::create(&name, &cwd, &cmd))
                            .await?
                        {
                            Ok(n) => n,
                            Err(e) => {
                                tx.send(ServerMsg::Error(format!("{e:#}"))).await?;
                                continue;
                            }
                        };
                    let t = tokio::task::spawn_blocking(tmux::list).await?;
                    *hub.world.tmux.lock() = t.clone();
                    let _ = events.send(ServerMsg::Tmux(t));
                    attach_tmux(&hub, &events, &tx, name, false).await?;
                }
                ClientMsg::AttachTmuxView { name, ignore_size } => {
                    let n = name.clone();
                    if !tokio::task::spawn_blocking(move || tmux::exists(&n)).await? {
                        tx.send(ServerMsg::Error(format!("no tmux session {name}")))
                            .await?;
                        continue;
                    }
                    attach_tmux(&hub, &events, &tx, name, ignore_size).await?;
                }
                ClientMsg::AttachTmux { name } => {
                    let n = name.clone();
                    if !tokio::task::spawn_blocking(move || tmux::exists(&n)).await? {
                        tx.send(ServerMsg::Error(format!("no tmux session {name}")))
                            .await?;
                        continue;
                    }
                    attach_tmux(&hub, &events, &tx, name, false).await?;
                }
                ClientMsg::StartRun {
                    kind,
                    cwd,
                    prompt,
                    task,
                    model,
                } => {
                    let role = if task.is_some() {
                        Role::Worker
                    } else {
                        Role::Solo
                    };
                    let model = agents::clean_model(model);
                    match hub
                        .runs
                        .start(kind, role, cwd, prompt, task, model, events.clone())
                    {
                        Ok(run) => {
                            let id = run.id();
                            if let Some(t) = task {
                                hub.tasks.attach_run(t, id);
                                let _ = events.send(ServerMsg::Tasks(hub.tasks.snapshot()));
                            }
                            open.lock().insert(id);
                            tx.send(ServerMsg::Transcript {
                                run: id,
                                start: 0,
                                blocks: run.transcript(0),
                            })
                            .await?;
                            tx.send(ServerMsg::RunStarted { run: id }).await?;
                        }
                        Err(e) => {
                            tx.send(ServerMsg::Error(format!("start agent: {e:#}")))
                                .await?
                        }
                    }
                }
                ClientMsg::OpenRun { run } => match hub.runs.get(run) {
                    Some(r) => {
                        open.lock().insert(run);
                        tx.send(ServerMsg::Transcript {
                            run,
                            start: 0,
                            blocks: r.transcript(0),
                        })
                        .await?;
                    }
                    None => tx.send(ServerMsg::Error(format!("no run {run}"))).await?,
                },
                ClientMsg::CloseRun { run } => {
                    open.lock().remove(&run);
                }
                ClientMsg::Prompt { run, text } => {
                    if let Some(r) = hub.runs.get(run) {
                        let info = r.info.lock().clone();
                        if !info.alive && info.role == Role::Lead && info.task.is_some() {
                            // A lead whose process exited would swallow the message and sit Idle
                            // forever; start a fresh lead in the same worktree with the brief.
                            match revive_lead(&hub, &r, &text, &events) {
                                Ok(id) => tx.send(ServerMsg::RunStarted { run: id }).await?,
                                Err(e) => tx.send(ServerMsg::Error(format!("revive lead: {e:#}"))).await?,
                            }
                        } else {
                            r.prompt(text);
                        }
                    }
                }
                ClientMsg::Answer { run, block, option } => {
                    if let Some(r) = hub.runs.get(run) {
                        r.answer(block, option);
                    }
                }
                ClientMsg::Interrupt { run } => {
                    if let Some(r) = hub.runs.get(run) {
                        r.interrupt();
                    }
                }
                ClientMsg::SetMode { run, mode } => {
                    let r = match hub.runs.get(run) { Some(r) => r.set_mode(&mode), None => Err(anyhow::anyhow!("no run {run}")) };
                    let (ok, msg) = match r { Ok(()) => (true, String::new()), Err(e) => (false, format!("{e:#}")) };
                    if ok {
                        let _ = events.send(ServerMsg::RunModes(run_modes(&hub)));
                    }
                    tx.send(ServerMsg::ModeSet { run, mode, ok, msg }).await?;
                }
                ClientMsg::SetAuto { run, on } => {
                    agents::auto::set(run, on);
                    for i in hub.runs.list().into_iter().filter(|i| i.alive) {
                        if let Some(r) = hub.runs.get(i.id) {
                            r.auto_answer_open();
                        }
                    }
                    let _ = events.send(auto_msg());
                }
                ClientMsg::StopRun { run } => {
                    if let Some(r) = hub.runs.get(run) {
                        r.stop();
                    }
                }
                ClientMsg::NewTask { .. } => unreachable!("normalized to NewTaskWith above"),
                ClientMsg::NewTaskWith { repo, title, prompt, kind, model } => {
                    match new_task(&hub, &events, repo, title, prompt, kind, origin::label(&device), agents::clean_model(model)).await {
                    Ok(run) => {
                        let id = run.id();
                        open.lock().insert(id);
                        tx.send(ServerMsg::Transcript {
                            run: id,
                            start: 0,
                            blocks: run.transcript(0),
                        })
                        .await?;
                        tx.send(ServerMsg::RunStarted { run: id }).await?;
                    }
                    Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::GetDiff { task } => {
                    let h = hub.clone();
                    match tokio::task::spawn_blocking(move || h.tasks.diff(task)).await? {
                        Ok(files) => tx.send(ServerMsg::TaskDiff { task, files }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("diff: {e:#}"))).await?,
                    }
                }
                ClientMsg::Review { task, notes } => {
                    let lead = hub
                        .tasks
                        .get(task)
                        .and_then(|t| t.runs.first().copied())
                        .and_then(|r| hub.runs.get(r));
                    match lead {
                        Some(r) => r.prompt(tasks::review_prompt(&notes)),
                        None => tx.send(ServerMsg::Error("task has no lead".into())).await?,
                    }
                }
                ClientMsg::TaskAction { task, action } => {
                    let h = hub.clone();
                    match tokio::task::spawn_blocking(move || h.tasks.action(task, action)).await? {
                        Ok(_) => {
                            let _ = events.send(ServerMsg::Tasks(hub.tasks.snapshot()));
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::SetLayout(cards) => {
                    hub.world.set_layout(cards.clone());
                    let _ = events.send(ServerMsg::Layout(cards));
                }
                ClientMsg::ListSessions => tx.send(ServerMsg::Sessions(hub.list())).await?,
                ClientMsg::Spawn { name, cwd, cmd } => {
                    // Never a bare PTY child: it would die with brambled.
                    // A detached tmux session holds the program; we attach.
                    let base = if name.is_empty() { "shell".to_string() } else { name };
                    let dir = cwd.unwrap_or_default();
                    match tokio::task::spawn_blocking(move || tmux::create(&base, &dir, &cmd)).await? {
                        Ok(t) => {
                            let l = tokio::task::spawn_blocking(tmux::list).await?;
                            *hub.world.tmux.lock() = l.clone();
                            let _ = events.send(ServerMsg::Tmux(l));
                            if let Some(id) = attach_tmux(&hub, &events, &tx, t.clone(), false).await? {
                                hub.owned.lock().insert(id, t);
                            }
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("spawn: {e:#}"))).await?,
                    }
                }
                ClientMsg::Subscribe { session } => match hub.get(session) {
                    Some(s) => {
                        let (stx, srx) = watch::channel(0u32);
                        let task = tokio::spawn(stream_frames(s, tx.clone(), srx));
                        if let Some((old, _)) = subs.insert(session, (task, stx)) {
                            old.abort();
                        }
                    }
                    None => {
                        tx.send(ServerMsg::Error(format!("no session {session}")))
                            .await?
                    }
                },
                ClientMsg::Unsubscribe { session } => {
                    if let Some((h, _)) = subs.remove(&session) {
                        h.abort();
                    }
                }
                ClientMsg::Input { session, data } => {
                    if let Some(s) = hub.get(session) {
                        s.write(data);
                    }
                }
                ClientMsg::Resize {
                    session,
                    cols,
                    rows,
                } => {
                    if let Some(s) = hub.get(session) {
                        // Size-owner rule: the first client to size a terminal
                        // owns it until it leaves or another one sends TakeSize.
                        // Everyone else gets frames at the owner's size.
                        let claimed = {
                            let mut o = hub.size_owner.lock();
                            match o.get(&session) {
                                Some((id, _)) if *id != me => None,
                                Some(_) => Some(false),
                                None => {
                                    o.insert(session, (me, device.clone()));
                                    Some(true)
                                }
                            }
                        };
                        if let Some(new) = claimed {
                            s.resize(cols, rows);
                            if new {
                                let _ = events.send(ServerMsg::SizeOwner {
                                    session,
                                    you: false,
                                    device: format!("{me}\t{device}"),
                                });
                            }
                        }
                    }
                }
                ClientMsg::TakeSize { session } => {
                    if hub.get(session).is_some() {
                        hub.size_owner.lock().insert(session, (me, device.clone()));
                        let _ = events.send(ServerMsg::SizeOwner {
                            session,
                            you: false,
                            device: format!("{me}\t{device}"),
                        });
                    }
                }
                ClientMsg::Exec {
                    id,
                    cwd,
                    cmd,
                    timeout_s,
                } => {
                    let (ptx, prx) = tokio::sync::oneshot::channel();
                    let ex = execs.clone();
                    tokio::spawn(async move {
                        if let Ok(g) = prx.await {
                            ex.lock().insert(id, g);
                        }
                    });
                    let ex2 = execs.clone();
                    let tx3 = tx.clone();
                    tokio::spawn(async move {
                        power::exec(id, cwd, cmd, timeout_s, tx3, ptx).await;
                        ex2.lock().remove(&id);
                    });
                }
                ClientMsg::ExecKill { id } => {
                    let g = execs.lock().remove(&id);
                    match g {
                        Some(g) => {
                            power::kill_group(g);
                            tx.send(ServerMsg::Done {
                                what: format!("killed exec {id}"),
                            })
                            .await?;
                        }
                        None => {
                            tx.send(ServerMsg::Error(format!("no running exec {id}")))
                                .await?
                        }
                    }
                }
                ClientMsg::DiskUsage { path, depth } => {
                    match tokio::task::spawn_blocking(move || power::disk_usage(&path, depth))
                        .await?
                    {
                        Ok((path, entries, errors)) => {
                            tx.send(ServerMsg::DiskUsage {
                                path,
                                entries,
                                errors,
                            })
                            .await?
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::GetTimers => {
                    let (timers, crontab) = tokio::task::spawn_blocking(power::timers).await?;
                    tx.send(ServerMsg::Timers { timers, crontab }).await?;
                }
                ClientMsg::TimerToggle { unit, on } => {
                    let r =
                        tokio::task::spawn_blocking(move || power::timer_toggle(&unit, on)).await?;
                    tx.send(done_or_err(r)).await?;
                }
                ClientMsg::LspStart { id, root, server } => {
                    match lsp::start(id, &root, &server, tx.clone()) {
                        Ok(s) => {
                            lsps.insert(id, s);
                        }
                        Err(e) => {
                            tx.send(ServerMsg::Error(format!("lsp {id}: {e:#}")))
                                .await?
                        }
                    }
                }
                ClientMsg::LspIn { id, data } => {
                    let ok = match lsps.get(&id) {
                        Some(s) => s.send(data).await.is_ok(),
                        None => false,
                    };
                    if !ok {
                        lsps.remove(&id);
                        tx.send(ServerMsg::Error(format!("lsp {id} is not running")))
                            .await?;
                    }
                }
                // Only meaningful as the first QUIC frame (see quic.rs).
                ClientMsg::Pair { .. } => {}
                ClientMsg::LspStop { id } => {
                    lsps.remove(&id);
                }
                ClientMsg::TmuxPrompt { name, text, from } => {
                    let live = hub.world.tmux.lock().clone();
                    let from = from.unwrap_or_else(|| "you".into());
                    match tokio::task::spawn_blocking(move || {
                        comms::send(&name, &text, &from, &live)
                    })
                    .await?
                    {
                        Ok(m) => {
                            let _ = events.send(ServerMsg::TeamMsg(m));
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("prompt: {e:#}"))).await?,
                    }
                }
                ClientMsg::TmuxRead { name, lines, ansi } => {
                    let n = name.clone();
                    match tokio::task::spawn_blocking(move || comms::read(&n, lines, ansi)).await? {
                        Ok((text, alt_screen, status_line)) => {
                            tx.send(ServerMsg::TmuxHistory {
                                name,
                                text,
                                alt_screen,
                                status_line,
                            })
                            .await?
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("read: {e:#}"))).await?,
                    }
                }
                ClientMsg::Artifacts { days, max } => {
                    let items = tokio::task::spawn_blocking(move || artifacts::list(days, max)).await?;
                    tx.send(ServerMsg::Artifacts { base: artifacts::base(), items }).await?;
                }
                ClientMsg::ReadChunk { path, offset, len } => {
                    let p = path.clone();
                    let m = tokio::task::spawn_blocking(move || apps::read_chunk(&p, offset, len)).await?;
                    let v = ver.load(Ordering::Relaxed);
                    tx.send(m.unwrap_or_else(|e| chunk_err(v, path, format!("download: {e:#}")))).await?;
                }
                ClientMsg::WriteChunk { path, offset, data, last } => {
                    let p = path.clone();
                    match tokio::task::spawn_blocking(move || apps::write_chunk(&p, offset, &data, last)).await? {
                        Ok((full, received, mtime)) => {
                            tx.send(ServerMsg::ChunkAck { path: path.clone(), received }).await?;
                            if let Some(mtime) = mtime {
                                tx.send(ServerMsg::Wrote { path: full, mtime }).await?;
                            }
                        }
                        Err(e) => tx.send(chunk_err(ver.load(Ordering::Relaxed), path, format!("upload: {e:#}"))).await?,
                    }
                }
                ClientMsg::ClipSet { text } => {
                    let t = text.clone();
                    match tokio::task::spawn_blocking(move || apps::clip_set(&t)).await? {
                        Ok(()) => {
                            let _ = events.send(ServerMsg::Clip { text, from: device.clone() });
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("clip: {e:#}"))).await?,
                    }
                }
                ClientMsg::ClipGet => {
                    let text = tokio::task::spawn_blocking(apps::clip_get).await?;
                    tx.send(ServerMsg::Clip { text, from: String::new() }).await?;
                }
                ClientMsg::Http { id, method, url, headers, body, timeout_ms } => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let _ = tx.send(apps::http(id, method, url, headers, body, timeout_ms).await).await;
                    });
                }
                ClientMsg::DbQuery { id, db, sql, max_rows } => {
                    let tx = tx.clone();
                    tokio::spawn(async move {
                        let t0 = std::time::Instant::now();
                        let r = apps::db_query(db, sql, max_rows).await;
                        let ms = t0.elapsed().as_millis() as u32;
                        let m = match r {
                            Ok(t) => ServerMsg::DbResult { id, columns: t.columns, rows: t.rows, affected: t.affected, truncated: t.truncated, ms, error: None },
                            Err(e) => ServerMsg::DbResult { id, columns: vec![], rows: vec![], affected: 0, truncated: false, ms, error: Some(format!("{e:#}")) },
                        };
                        let _ = tx.send(m).await;
                    });
                }
                ClientMsg::Tail { id, source, lines } => {
                    if let Some(h) = tails.remove(&id) {
                        h.abort();
                    }
                    match apps::tail(id, &source, lines, tx.clone()) {
                        Ok(h) => {
                            tails.insert(id, h);
                        }
                        Err(e) => tx.send(ServerMsg::TailEnd { id, error: Some(format!("{e:#}")) }).await?,
                    }
                }
                ClientMsg::ProjectTasks { root } => {
                    match tokio::task::spawn_blocking(move || projtasks::list(&root)).await? {
                        Ok((root, items)) => tx.send(ServerMsg::ProjectTasks { root, items }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("tasks: {e:#}"))).await?,
                    }
                }
                ClientMsg::WatchAccounts(on) => {
                    if let Some(h) = acct_watch.take() {
                        h.abort();
                    }
                    if on {
                        acct_watch = Some(tokio::spawn(watch_accounts(tx.clone())));
                    }
                }
                ClientMsg::WatchInbox(on) => {
                    if let Some(h) = inbox_watch.take() {
                        h.abort();
                    }
                    if on {
                        inbox_watch = Some(tokio::spawn(watch_inbox(tx.clone())));
                    }
                }
                ClientMsg::InboxReply { id, text } => {
                    let r = tokio::task::spawn_blocking(move || inbox::reply(id, &text)).await?;
                    tx.send(done_or_err(r)).await?;
                }
                ClientMsg::InboxDismiss { id } => {
                    tokio::task::spawn_blocking(move || inbox::dismiss(id)).await?;
                }
                ClientMsg::ListCheckpoints { tmux: name } => {
                    let n2 = name.clone();
                    let list = tokio::task::spawn_blocking(move || checkpoints::list(&n2)).await?;
                    tx.send(ServerMsg::Checkpoints { tmux: name, list }).await?;
                }
                ClientMsg::RestoreCheckpoint { id, code, chat } => {
                    let r = tokio::task::spawn_blocking(move || checkpoints::restore(id, code, chat)).await?;
                    tx.send(match r {
                        Ok(msg) => ServerMsg::CheckpointDone { ok: true, msg },
                        Err(e) => ServerMsg::CheckpointDone { ok: false, msg: format!("{e:#}") },
                    })
                    .await?;
                }
                ClientMsg::GetPolicy { scope } => {
                    let p = tokio::task::spawn_blocking(move || policy::get(&scope)).await?;
                    tx.send(ServerMsg::Policy(p)).await?;
                }
                ClientMsg::SetPolicy(p) => {
                    let r = tokio::task::spawn_blocking(move || policy::set(&p)).await?;
                    tx.send(match r {
                        Ok(p) => ServerMsg::Policy(p),
                        Err(e) => ServerMsg::Error(format!("policy: {e:#}")),
                    })
                    .await?;
                }
                ClientMsg::SuggestRules { scope } => {
                    let s2 = scope.clone();
                    let rules = tokio::task::spawn_blocking(move || policy::suggest(&s2)).await?;
                    tx.send(ServerMsg::RuleSuggestions { scope, rules }).await?;
                }
                ClientMsg::GetPush => {
                    let me = peer.clone().unwrap_or_else(|| "local".into());
                    tx.send(ServerMsg::Push(push::get(&me))).await?;
                }
                ClientMsg::SetPush(c) => {
                    let me = peer.clone().unwrap_or_else(|| "local".into());
                    tx.send(match push::set(&me, c) {
                        Ok(c) => ServerMsg::Push(c),
                        Err(e) => ServerMsg::Error(format!("push: {e:#}")),
                    })
                    .await?;
                }
                ClientMsg::TestPush => {
                    let me = peer.clone().unwrap_or_else(|| "local".into());
                    let (ok, msg) = push::test(&me).await;
                    tx.send(ServerMsg::PushResult { ok, msg }).await?;
                }
                ClientMsg::GetAudit { before, limit } => {
                    let v = tokio::task::spawn_blocking(move || audit::read(before, limit)).await?;
                    tx.send(ServerMsg::Audit(v)).await?;
                }
                ClientMsg::ListRecordings => {
                    let v = tokio::task::spawn_blocking(rec::list).await?;
                    tx.send(ServerMsg::Recordings(v)).await?;
                }
                ClientMsg::Replay { tmux, from, to, speed } => {
                    let rv = ver.load(Ordering::Relaxed);
                    replay_next += 1;
                    let stream = replay_next;
                    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
                    replays.retain(|_, s: &mut std::sync::Arc<std::sync::atomic::AtomicBool>| std::sync::Arc::strong_count(s) > 1);
                    replays.insert(stream, stop.clone());
                    let t2 = tx.clone();
                    tokio::spawn(async move {
                        if let Err(e) = rec::replay(t2.clone(), stream, tmux, from, to, speed, stop, rv >= 31).await {
                            let _ = t2.send(ServerMsg::Error(format!("replay: {e:#}"))).await;
                            let _ = t2.send(ServerMsg::ReplayEnd { stream }).await;
                        }
                    });
                }
                ClientMsg::ReplayStop { stream } => {
                    if let Some(s) = replays.remove(&stream) {
                        s.store(true, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                ClientMsg::Since { ts } => {
                    let t = hub.world.tmux.lock().clone();
                    let items = tokio::task::spawn_blocking(move || since::since(ts, &t)).await?;
                    tx.send(ServerMsg::Since { ts, items }).await?;
                }
                ClientMsg::ListDevices => {
                    let me = peer.clone().unwrap_or_default();
                    tx.send(ServerMsg::Devices(quic::list_devices(&me))).await?;
                }
                ClientMsg::SetRole { id, role } => {
                    let who = peer.as_deref().map(quic::name_of).unwrap_or_else(|| "local".into());
                    match quic::set_role(&id, role) {
                        Ok(()) => {
                            audit::log_by(&who, "role", &format!("{} → {role:?}", quic::name_of(&id)));
                            tx.send(ServerMsg::Devices(quic::list_devices(peer.as_deref().unwrap_or("")))).await?;
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::RevokeDevice { id } => {
                    let who = peer.as_deref().map(quic::name_of).unwrap_or_else(|| "local".into());
                    let name = quic::name_of(&id);
                    match quic::revoke(&id) {
                        Ok(_) => {
                            audit::log_by(&who, "revoke", &name);
                            tx.send(ServerMsg::Devices(quic::list_devices(peer.as_deref().unwrap_or("")))).await?;
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::WatchUsage(on) => {
                    if let Some(h) = usage_watch.take() {
                        h.abort();
                    }
                    if on {
                        usage_watch = Some(tokio::spawn(watch_usage(tx.clone())));
                    }
                }
                ClientMsg::AccountAdd { id, label } => {
                    let t2 = tx.clone();
                    let r = tokio::task::spawn_blocking(move || -> Result<String> {
                        accounts::create(&id)?;
                        if !label.trim().is_empty() {
                            accounts::set_label(&id, &label)?;
                        }
                        let i2 = id.clone();
                        let t = accounts::login(&id, move |url| {
                            let _ = t2.blocking_send(ServerMsg::AccountLoginUrl { id: i2.clone(), url, tmux: format!("login-{i2}") });
                        })?;
                        Ok(format!("added {id}; log in in tmux {t}"))
                    })
                    .await?;
                    send_acct(&tx, &hub, &events, r).await?;
                }
                ClientMsg::AccountLogin { id } => {
                    let t2 = tx.clone();
                    let r = tokio::task::spawn_blocking(move || {
                        let i2 = id.clone();
                        accounts::login(&id, move |url| {
                            let _ = t2.blocking_send(ServerMsg::AccountLoginUrl { id: i2.clone(), url, tmux: format!("login-{i2}") });
                        })
                        .map(|t| format!("log in in tmux {t}"))
                    })
                    .await?;
                    send_acct(&tx, &hub, &events, r).await?;
                }
                ClientMsg::AccountLabel { id, label } => {
                    let r = tokio::task::spawn_blocking(move || accounts::set_label(&id, &label)).await?;
                    send_acct(&tx, &hub, &events, r).await?;
                }
                ClientMsg::AccountRemove { id } => {
                    let r = tokio::task::spawn_blocking(move || accounts::remove(&id)).await?;
                    send_acct(&tx, &hub, &events, r).await?;
                }
                ClientMsg::AccountSwitch { tmux: name, to } => {
                    let r = tokio::task::spawn_blocking(move || accounts::switch(&name, &to)).await?;
                    send_acct(&tx, &hub, &events, r).await?;
                }
                ClientMsg::NewTmuxAs { name, cwd, cmd, account } => {
                    let r = tokio::task::spawn_blocking(move || accounts::new_tmux(&name, &cwd, &cmd, &account)).await?;
                    match r {
                        Ok(name) => {
                            let t = tokio::task::spawn_blocking(tmux::list).await?;
                            *hub.world.tmux.lock() = t.clone();
                            let _ = events.send(ServerMsg::Tmux(t));
                            attach_tmux(&hub, &events, &tx, name, false).await?;
                        }
                        Err(e) => tx.send(ServerMsg::AccountDone { ok: false, msg: format!("{e:#}") }).await?,
                    }
                }
                ClientMsg::PairLink => {
                    let r = quic::new_token().and_then(|t| Ok(format!("bramble://pair?server={}&token={t}", quic::server_id()?)));
                    match &r {
                        Ok(_) => eprintln!("pair: minted a phone link (expires in 10 min)"),
                        Err(e) => eprintln!("pair: link failed: {e:#}"),
                    }
                    tx.send(match r {
                        Ok(link) => ServerMsg::PairLink { link, expires: now_s() + 600 },
                        Err(e) => ServerMsg::Error(format!("pair link: {e:#}")),
                    })
                    .await?;
                }
                ClientMsg::Blame { repo, path } => {
                    let (r, p) = (repo.clone(), path.clone());
                    match tokio::task::spawn_blocking(move || projtasks::blame(&r, &p)).await? {
                        Ok(lines) => tx.send(ServerMsg::Blame { repo, path, lines }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("blame {path}: {e:#}"))).await?,
                    }
                }
                ClientMsg::WatchFiles { paths } => {
                    if let Some(h) = file_watch.take() {
                        h.abort();
                    }
                    match apps::watch(paths, tx.clone()) {
                        Ok(h) => file_watch = h,
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::TailStop { id } => {
                    if let Some(h) = tails.remove(&id) {
                        h.abort();
                    }
                }
                ClientMsg::Prs { repo } => {
                    let r = repo.clone();
                    match tokio::task::spawn_blocking(move || prs::list(&r)).await? {
                        Ok(items) => tx.send(ServerMsg::Prs { repo, items }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("prs: {e:#}"))).await?,
                    }
                }
                ClientMsg::PrGet { repo, number } => {
                    let r = repo.clone();
                    match tokio::task::spawn_blocking(move || prs::get(&r, number)).await? {
                        Ok(d) => {
                            tx.send(ServerMsg::PrDetail {
                                repo,
                                pr: d.pr,
                                body: d.body,
                                diff: d.diff,
                                diff_truncated: d.diff_truncated,
                                checks: d.checks,
                                comments: d.comments,
                            })
                            .await?
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("pr {number}: {e:#}"))).await?,
                    }
                }
                ClientMsg::PrAct { repo, number, action } => {
                    let r = repo.clone();
                    let res = tokio::task::spawn_blocking(move || prs::act(&r, number, action)).await?;
                    let (ok, msg) = match res {
                        Ok(m) => (true, m),
                        Err(e) => (false, format!("{e:#}")),
                    };
                    tx.send(ServerMsg::PrDone { repo, number, ok, msg }).await?;
                }
                ClientMsg::PutState { key, data, shared } => {
                    let (k, d, dev) = (key.clone(), data.clone(), device.clone());
                    match tokio::task::spawn_blocking(move || apps::state_put(&k, &d, shared, &dev)).await? {
                        Ok(()) => {
                            let m = ServerMsg::State { key, shared, data: (!data.is_empty()).then_some(data), from: device.clone() };
                            if shared {
                                let _ = events.send(m);
                            } else {
                                tx.send(m).await?;
                            }
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("state: {e:#}"))).await?,
                    }
                }
                ClientMsg::KillTmux { name } => {
                    let n = name.clone();
                    let r = tokio::task::spawn_blocking(move || tmux::kill(&n)).await?;
                    let (ok, msg) = match r { Ok(()) => (true, String::new()), Err(e) => (false, format!("{e:#}")) };
                    if ok {
                        let t = tokio::task::spawn_blocking(tmux::list).await?;
                        *hub.world.tmux.lock() = t.clone();
                        let _ = events.send(ServerMsg::Tmux(t));
                    }
                    tx.send(ServerMsg::TmuxDone { name, ok, msg }).await?;
                }
                ClientMsg::RenameTmux { name, to } => {
                    let n = name.clone();
                    let r = tokio::task::spawn_blocking(move || tmux::rename(&n, &to)).await?;
                    let (ok, msg) = match r { Ok(new) => (true, new), Err(e) => (false, format!("{e:#}")) };
                    if ok {
                        let t = tokio::task::spawn_blocking(tmux::list).await?;
                        *hub.world.tmux.lock() = t.clone();
                        let _ = events.send(ServerMsg::Tmux(t));
                    }
                    tx.send(ServerMsg::TmuxDone { name, ok, msg }).await?;
                }
                ClientMsg::Worktrees { repo } => {
                    if repo.is_empty() {
                        let repos = tokio::task::spawn_blocking(worktrees::all).await?;
                        tx.send(ServerMsg::Worktrees { all: true, repos: repos.clone() }).await?;
                        // Keep this client current: re-scan every 10 s, send on change.
                        if wt_watch.is_none() {
                            let tx2 = tx.clone();
                            wt_watch = Some(tokio::spawn(async move {
                                let mut last = repos;
                                loop {
                                    tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                                    let Ok(now) = tokio::task::spawn_blocking(worktrees::all).await else { break };
                                    if now != last {
                                        if tx2.send(ServerMsg::Worktrees { all: true, repos: now.clone() }).await.is_err() {
                                            break;
                                        }
                                        last = now;
                                    }
                                }
                            }));
                        }
                    } else {
                        let r = tokio::task::spawn_blocking(move || worktrees::root(&repo).and_then(|p| worktrees::list(&p))).await?;
                        match r {
                            Ok(t) => tx.send(ServerMsg::Worktrees { all: false, repos: vec![t] }).await?,
                            Err(e) => tx.send(ServerMsg::Error(format!("worktrees: {e:#}"))).await?,
                        }
                    }
                }
                ClientMsg::WorktreeAdd { repo, name, base } => {
                    let rp = repo.clone();
                    let r = tokio::task::spawn_blocking(move || worktrees::add(&rp, &name, &base)).await?;
                    let (ok, path, msg) = match r { Ok(p) => (true, p, String::new()), Err(e) => (false, String::new(), format!("{e:#}")) };
                    tx.send(ServerMsg::WorktreeDone { repo, path, ok, msg }).await?;
                }
                ClientMsg::WorktreeRemove { repo, path, force } => {
                    let (rp, pp) = (repo.clone(), path.clone());
                    let r = tokio::task::spawn_blocking(move || worktrees::remove(&rp, &pp, force)).await?;
                    let (ok, msg) = match r { Ok(m) => (true, m), Err(e) => (false, format!("{e:#}")) };
                    if ok {
                        let t = tokio::task::spawn_blocking(tmux::list).await?;
                        *hub.world.tmux.lock() = t.clone();
                        let _ = events.send(ServerMsg::Tmux(t));
                    }
                    tx.send(ServerMsg::WorktreeDone { repo, path, ok, msg }).await?;
                }
                ClientMsg::GetState { key, shared } => {
                    let (k, dev) = (key.clone(), device.clone());
                    match tokio::task::spawn_blocking(move || apps::state_get(&k, shared, &dev)).await? {
                        Ok((data, from)) => tx.send(ServerMsg::State { key, shared, data, from }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("state: {e:#}"))).await?,
                    }
                }
                ClientMsg::ExtList => {
                    let exts = tokio::task::spawn_blocking(knife::ext_list).await?;
                    tx.send(ServerMsg::Ext { exts }).await?;
                }
                ClientMsg::CheckpointBranch { id, name } => {
                    let r = tokio::task::spawn_blocking(move || checkpoints::branch(id, &name)).await?;
                    tx.send(match r {
                        Ok(msg) => ServerMsg::CheckpointDone { ok: true, msg },
                        Err(e) => ServerMsg::CheckpointDone { ok: false, msg: format!("{e:#}") },
                    })
                    .await?;
                }
                ClientMsg::BeamList => {
                    let (dir, files) = tokio::task::spawn_blocking(knife::beam_list).await?;
                    tx.send(ServerMsg::Beam { dir, files }).await?;
                }
                ClientMsg::PostCard(mut c) => {
                    // A diff card with no files: the server reads `git diff HEAD` of its dir.
                    if let bramble_proto::CardBody::Diff { dir, files, .. } = &mut c.body {
                        if files.is_empty() {
                            let d = dir.clone();
                            let got = tokio::task::spawn_blocking(move || {
                                tasks::git(std::path::Path::new(&d), &["diff", "HEAD", "--no-color", "--no-ext-diff"])
                            })
                            .await?;
                            match got {
                                Ok(text) if text.len() <= 2 << 20 => *files = tasks::parse_diff(&text),
                                Ok(_) => {
                                    tx.send(ServerMsg::Error("card: diff over 2 MiB".into())).await?;
                                    continue;
                                }
                                Err(e) => {
                                    tx.send(ServerMsg::Error(format!("card: {e:#}"))).await?;
                                    continue;
                                }
                            }
                        }
                    }
                    let c = hub.cards.post(c);
                    let _ = events.send(ServerMsg::Card(c.clone()));
                    let _ = events.send(ServerMsg::Notify {
                        title: format!("{} asks", c.from),
                        body: c.title.clone(),
                        tmux: None,
                    });
                }
                ClientMsg::CardAnswer { id, answer } => match hub.cards.answer(id) {
                    Ok(_) => {
                        let _ = events.send(ServerMsg::CardAnswered { id, answer: answer.clone(), by: device.clone() });
                        let events = events.clone();
                        tokio::spawn(async move {
                            if let Some(note) = mesh::answered(id, &answer).await {
                                let _ = events.send(ServerMsg::Notify { title: "mesh".into(), body: note, tmux: None });
                                let _ = events.send(ServerMsg::Mesh(mesh::view()));
                            }
                        });
                    }
                    Err(e) => tx.send(ServerMsg::Error(format!("card: {e:#}"))).await?,
                },
                ClientMsg::Schedule { at, job } => match hub.schedule.add(at, job, &device) {
                    Ok(_) => {
                        let _ = events.send(ServerMsg::Schedules(hub.schedule.list()));
                    }
                    Err(e) => tx.send(ServerMsg::Error(format!("schedule: {e:#}"))).await?,
                },
                ClientMsg::Unschedule { id } => match hub.schedule.remove(id) {
                    Ok(_) => {
                        let _ = events.send(ServerMsg::Schedules(hub.schedule.list()));
                    }
                    Err(e) => tx.send(ServerMsg::Error(format!("schedule: {e:#}"))).await?,
                },
                ClientMsg::ListSchedules => tx.send(ServerMsg::Schedules(hub.schedule.list())).await?,
                ClientMsg::ListDone => tx.send(ServerMsg::JobsDone(hub.schedule.done())).await?,
                ClientMsg::Mesh => tx.send(ServerMsg::Mesh(tokio::task::spawn_blocking(mesh::view).await?)).await?,
                ClientMsg::MeshSend { peer, text, kind, context, task } => match mesh::send(&peer, &text, &kind, &context, &task).await {
                    Ok(()) => {
                        let _ = events.send(ServerMsg::Mesh(mesh::view()));
                    }
                    Err(e) => tx.send(ServerMsg::Error(format!("mesh: {e:#}"))).await?,
                },
                // v36 vault: answered only to this client, never broadcast or logged.
                ClientMsg::Reap { dry_run } => {
                    let v = tokio::task::spawn_blocking(move || reap::run(dry_run)).await.unwrap_or_default();
                    tx.send(ServerMsg::Reaped(v)).await?;
                }
                ClientMsg::ProjectNew { name, git } => match tokio::task::spawn_blocking(move || project::new(&name, git)).await? {
                    Ok(path) => tx.send(ServerMsg::ProjectDone { path }).await?,
                    Err(e) => tx.send(ServerMsg::Error(format!("project: {e:#}"))).await?,
                },
                ClientMsg::MeshInvite => match tokio::task::spawn_blocking(mesh::invite).await? {
                    Ok(code) => tx.send(ServerMsg::MeshCode { code }).await?,
                    Err(e) => tx.send(ServerMsg::Error(format!("mesh: {e:#}"))).await?,
                },
                ClientMsg::MeshJoin { code } => {
                    match tokio::task::spawn_blocking(move || mesh::join(&code)).await? {
                        Ok(note) => tx.send(ServerMsg::Notify { title: "mesh".into(), body: note, tmux: None }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("mesh join: {e:#}"))).await?,
                    }
                    tx.send(ServerMsg::Mesh(mesh::view())).await?;
                }
                ClientMsg::MeshLeave { peer } => {
                    match tokio::task::spawn_blocking(move || mesh::leave(&peer)).await? {
                        Ok(note) => tx.send(ServerMsg::Notify { title: "mesh".into(), body: note, tmux: None }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("mesh leave: {e:#}"))).await?,
                    }
                    tx.send(ServerMsg::Mesh(mesh::view())).await?;
                }
                ClientMsg::Snap { target } => {
                    let t = target.clone();
                    match tokio::task::spawn_blocking(move || bramble_view::snap(&t, 1280, 800)).await? {
                        Ok(png) => tx.send(ServerMsg::SnapPng { target, png }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("snap: {e:#}"))).await?,
                    }
                }
                ClientMsg::VaultList => {
                    let v = tokio::task::spawn_blocking(vault::list).await.unwrap_or_default();
                    tx.send(ServerMsg::Vault(v)).await?;
                }
                ClientMsg::VaultGet { module, key } => {
                    let (m, k) = (module.clone(), key.clone());
                    match tokio::task::spawn_blocking(move || vault::get(&m, &k)).await? {
                        Ok(value) => tx.send(ServerMsg::VaultValue { module, key, value }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("vault: {e:#}"))).await?,
                    }
                }
                ClientMsg::VaultSet { module, key, value } => {
                    match tokio::task::spawn_blocking(move || vault::set(&module, &key, &value)).await? {
                        Ok(()) => tx.send(ServerMsg::Vault(tokio::task::spawn_blocking(vault::list).await.unwrap_or_default())).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("vault: {e:#}"))).await?,
                    }
                }
                ClientMsg::VaultDelete { module, key } => {
                    match tokio::task::spawn_blocking(move || vault::delete(&module, &key)).await? {
                        Ok(()) => tx.send(ServerMsg::Vault(tokio::task::spawn_blocking(vault::list).await.unwrap_or_default())).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("vault: {e:#}"))).await?,
                    }
                }
                ClientMsg::Digest { since } => {
                    let tasks = hub.tasks.snapshot();
                    let needs: Vec<String> = hub
                        .world
                        .tmux
                        .lock()
                        .iter()
                        .filter(|t| t.agent.is_some() && t.status == bramble_proto::AgentStatus::NeedsYou)
                        .map(|t| t.name.clone())
                        .collect();
                    let (done, pending, cards) = (hub.schedule.done(), hub.schedule.list().len(), hub.cards.open().len());
                    let d = tokio::task::spawn_blocking(move || knife::digest(since, &tasks, &done, pending, cards, needs)).await?;
                    tx.send(ServerMsg::Digest(d)).await?
                }
                ClientMsg::SetRails { tmux, rules } => {
                    if tmux.trim().is_empty() {
                        tx.send(ServerMsg::Error("rails: no tmux session".into())).await?;
                        continue;
                    }
                    if let Some(text) = hub.rails.set(&tmux, rules) {
                        // from "bramble": plain text, delivered once the agent is idle
                        crate::comms::queue(&tmux, &text);
                    }
                    let _ = events.send(ServerMsg::Rails(hub.rails.list()));
                }
                ClientMsg::Show { path } => match tokio::task::spawn_blocking(move || artifacts::url_for(&path)).await? {
                    Ok((url, title)) => {
                        let _ = events.send(ServerMsg::Show { port: 8421, url, title });
                    }
                    Err(e) => tx.send(ServerMsg::Error(format!("show: {e:#}"))).await?,
                },
                ClientMsg::Jupyter { path } => {
                    match tokio::task::spawn_blocking(move || apps::jupyter(&path)).await? {
                        Ok((port, url)) => tx.send(ServerMsg::Jupyter { port, url }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("jupyter: {e:#}"))).await?,
                    }
                }
                ClientMsg::TeamLog { team } => {
                    let t = team.clone();
                    let msgs = tokio::task::spawn_blocking(move || comms::history(&t, 200)).await?;
                    tx.send(ServerMsg::TeamLog { team, msgs }).await?;
                }
                ClientMsg::GetAccounts => {
                    let v = tokio::task::spawn_blocking(|| {
                        agents::accounts()
                            .into_iter()
                            .map(|(n, _)| n)
                            .collect::<Vec<_>>()
                    })
                    .await?;
                    tx.send(ServerMsg::Accounts(v)).await?;
                }
                ClientMsg::SwitchAccount { run, account } => {
                    let (h, ev) = (hub.clone(), events.clone());
                    let r = tokio::task::spawn_blocking(move || {
                        h.runs.switch_account(run, account, ev)
                    })
                    .await?;
                    match r {
                        Ok((new, acct)) => {
                            follow_move(&hub, run, new.id());
                            open.lock().insert(new.id());
                            let _ = events.send(ServerMsg::RunMoved {
                                from: run,
                                to: new.id(),
                                reason: format!("account {acct}"),
                            });
                        }
                        Err(e) => {
                            tx.send(ServerMsg::Error(format!("switch account: {e:#}")))
                                .await?
                        }
                    }
                }
                ClientMsg::Handoff { run, to, note } => {
                    let (h, ev) = (hub.clone(), events.clone());
                    let r = tokio::task::spawn_blocking(move || h.runs.handoff(run, to, &note, ev))
                        .await?;
                    match r {
                        Ok(new) => {
                            follow_move(&hub, run, new.id());
                            open.lock().insert(new.id());
                            let _ = events.send(ServerMsg::RunMoved {
                                from: run,
                                to: new.id(),
                                reason: format!("handoff to {to:?}"),
                            });
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("handoff: {e:#}"))).await?,
                    }
                }
                ClientMsg::WatchNet { on } => {
                    if let Some(h) = net_watch.take() {
                        h.abort();
                    }
                    if on {
                        let tx = tx.clone();
                        net_watch = Some(tokio::spawn(async move {
                            let s = Arc::new(Mutex::new(power::NetSampler::default()));
                            loop {
                                let s2 = s.clone();
                                let Ok(n) =
                                    tokio::task::spawn_blocking(move || s2.lock().sample()).await
                                else {
                                    break;
                                };
                                if tx.send(ServerMsg::Net(n)).await.is_err() {
                                    break;
                                }
                                tokio::time::sleep(Duration::from_secs(2)).await;
                            }
                        }));
                    }
                }
                ClientMsg::Watch { procs, units } => {
                    if let Some(h) = watcher.take() {
                        h.abort();
                    }
                    if procs || units {
                        watcher = Some(tokio::spawn(watch_sys(tx.clone(), procs, units)));
                    }
                }
                ClientMsg::Signal { pid, signal, force } => {
                    let r = tokio::task::spawn_blocking(move || sys::signal(pid, signal, force))
                        .await?;
                    tx.send(done_or_err(r)).await?;
                }
                ClientMsg::UnitAction {
                    unit,
                    scope,
                    action,
                } => {
                    let r =
                        tokio::task::spawn_blocking(move || sys::unit_action(&unit, scope, action))
                            .await?;
                    let ok = r.is_ok();
                    tx.send(done_or_err(r)).await?;
                    if ok {
                        tx.send(ServerMsg::Units(
                            tokio::task::spawn_blocking(sys::units).await?,
                        ))
                        .await?;
                    }
                }
                ClientMsg::GetJournal { unit, scope, lines } => {
                    let u = unit.clone();
                    match tokio::task::spawn_blocking(move || sys::journal(&u, scope, lines))
                        .await?
                    {
                        Ok(lines) => tx.send(ServerMsg::Journal { unit, scope, lines }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::ListDir { path } => {
                    match tokio::task::spawn_blocking(move || sys::list_dir(&path)).await? {
                        Ok((path, entries)) => tx.send(ServerMsg::Dir { path, entries }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::ReadFile { path, max } => {
                    match tokio::task::spawn_blocking(move || sys::read_file(&path, max)).await? {
                        Ok((path, data, size, mtime, truncated)) => {
                            tx.send(ServerMsg::File {
                                path,
                                data,
                                size,
                                mtime,
                                truncated,
                            })
                            .await?
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::WriteFile {
                    path,
                    data,
                    expect_mtime,
                } => {
                    match tokio::task::spawn_blocking(move || {
                        sys::write_file(&path, &data, expect_mtime)
                    })
                    .await?
                    {
                        Ok((path, mtime)) => tx.send(ServerMsg::Wrote { path, mtime }).await?,
                        Err(e) => tx.send(ServerMsg::Error(format!("{e:#}"))).await?,
                    }
                }
                ClientMsg::Scroll { session, offset } => {
                    if let Some((_, stx)) = subs.get(&session) {
                        let _ = stx.send(offset);
                    }
                }
                ClientMsg::Kill { session } => {
                    if let Some(t) = hub.owned.lock().remove(&session) {
                        let _ = tmux::kill(&t);
                    }
                    if let Some(s) = hub.get(session) {
                        s.kill();
                    }
                }
                ClientMsg::Ping(n) => tx.send(ServerMsg::Pong(n)).await?,
            }
        }
        anyhow::Ok(())
    }
    .await;
    for (_, (h, _)) in subs {
        h.abort();
    }
    if let Some(h) = watcher {
        h.abort();
    }
    for h in [acct_watch, inbox_watch, usage_watch].into_iter().flatten() {
        h.abort();
    }
    // Leaving gives up every terminal size this client owned.
    hub.size_owner.lock().retain(|_, (id, _)| *id != me);
    for (_, h) in tails {
        h.abort();
    }
    if let Some(h) = file_watch.take() {
        h.abort();
    }
    if let Some(h) = wt_watch {
        h.abort();
    }
    event_fwd.abort();
    drop(tx);
    let _ = writer.await;
    result
}

async fn attach_tmux(
    hub: &Arc<Hub>,
    events: &broadcast::Sender<ServerMsg>,
    tx: &mpsc::Sender<ServerMsg>,
    name: String,
    ignore_size: bool,
) -> Result<Option<SessionId>> {
    // Reuse a live attach of this tmux session (same size mode) instead of
    // spawning another tmux client on every reconnect: dropped phone/Mac
    // links used to leave a dozen idle clients behind, each running the
    // status bar every 15 s (load 16 on 4 cores, 2026-12-06).
    let label = if ignore_size { format!("tmux:{name} ~") } else { format!("tmux:{name}") };
    let existing = hub
        .sessions
        .lock()
        .values()
        .find(|s| s.alive() && s.name == label)
        .map(|s| s.id);
    if let Some(id) = existing {
        tx.send(ServerMsg::Spawned { session: id }).await?;
        return Ok(Some(id));
    }
    let id = {
        let mut n = hub.next_id.lock();
        *n += 1;
        *n
    };
    let cwd = hub
        .world
        .tmux
        .lock()
        .iter()
        .find(|t| t.name == name)
        .map(|t| t.cwd.clone());
    if !ignore_size {
        let n = name.clone();
        let _ = tokio::task::spawn_blocking(move || tmux::follow_latest(&n)).await;
    }
    // `=name` is an exact match; killing this PTY only detaches.
    let mut cmd: Vec<String> = vec!["tmux".into(), "attach-session".into()];
    if ignore_size {
        // tmux 3.2+: this client's size is not used to size the windows.
        cmd.extend(["-f".into(), "ignore-size".into()]);
    }
    cmd.extend(["-t".into(), format!("={name}")]);
    match Session::spawn(id, label, cwd, cmd) {
        Ok(s) => {
            hub.sessions.lock().insert(id, s.clone());
            watch_exit(s, events.clone());
            tx.send(ServerMsg::Spawned { session: id }).await?;
            let _ = events.send(ServerMsg::Sessions(hub.list()));
            Ok(Some(id))
        }
        Err(e) => {
            tx.send(ServerMsg::Error(format!("attach {name}: {e:#}")))
                .await?;
            Ok(None)
        }
    }
}

/// AccountDone + fresh account and tmux lists (a login or switch makes sessions).
async fn send_acct(tx: &mpsc::Sender<ServerMsg>, hub: &Arc<Hub>, events: &broadcast::Sender<ServerMsg>, r: Result<String>) -> Result<()> {
    let ok = r.is_ok();
    tx.send(match r {
        Ok(msg) => ServerMsg::AccountDone { ok: true, msg },
        Err(e) => ServerMsg::AccountDone { ok: false, msg: format!("{e:#}") },
    })
    .await?;
    if ok {
        let t = tokio::task::spawn_blocking(tmux::list).await?;
        *hub.world.tmux.lock() = t.clone();
        let _ = events.send(ServerMsg::Tmux(t));
        tx.send(ServerMsg::AccountList(tokio::task::spawn_blocking(accounts::list).await?)).await?;
    }
    Ok(())
}

/// Per client: the inbox now and on every change.
async fn watch_inbox(tx: mpsc::Sender<ServerMsg>) {
    let mut rx = inbox::subscribe();
    loop {
        let v = rx.borrow_and_update().clone();
        if tx.send(ServerMsg::Inbox(v)).await.is_err() || rx.changed().await.is_err() {
            return;
        }
    }
}

/// Per client: usage now and every 10 s when it changed (transcripts are
/// read incrementally, shared cache).
async fn watch_usage(tx: mpsc::Sender<ServerMsg>) {
    let mut last: Option<(Vec<bramble_proto::AccountUsage>, Vec<bramble_proto::SessionUsage>)> = None;
    loop {
        let Ok(r) = tokio::task::spawn_blocking(usage::report).await else { return };
        let key = (r.accounts.clone(), r.sessions.clone());
        if last.as_ref() != Some(&key) {
            if tx.send(ServerMsg::Usage(r)).await.is_err() {
                return;
            }
            last = Some(key);
        }
        tokio::time::sleep(Duration::from_secs(10)).await;
    }
}

/// Per client: the account list now and whenever it changes (3 s scan).
async fn watch_accounts(tx: mpsc::Sender<ServerMsg>) {
    let mut last = None;
    loop {
        let Ok(v) = tokio::task::spawn_blocking(accounts::list).await else { return };
        if last.as_ref() != Some(&v) {
            if tx.send(ServerMsg::AccountList(v.clone())).await.is_err() {
                return;
            }
            last = Some(v);
        }
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

fn done_or_err(r: Result<String>) -> ServerMsg {
    match r {
        Ok(what) => ServerMsg::Done { what },
        Err(e) => ServerMsg::Error(format!("{e:#}")),
    }
}

/// Per-client live lists: processes every 2 s, units every 5-6 s.
async fn watch_sys(tx: mpsc::Sender<ServerMsg>, procs: bool, units: bool) {
    let sampler = Arc::new(Mutex::new(sys::ProcSampler::default()));
    let mut tick = 0u32;
    loop {
        if procs {
            let s = sampler.clone();
            let Ok(v) = tokio::task::spawn_blocking(move || s.lock().sample()).await else {
                break;
            };
            // The first sample has no cpu rates yet; send it anyway so the list fills at once.
            if tx.send(ServerMsg::Procs(v)).await.is_err() {
                break;
            }
        }
        if units && tick % (if procs { 3 } else { 5 }) == 0 {
            let Ok(v) = tokio::task::spawn_blocking(sys::units).await else {
                break;
            };
            if tx.send(ServerMsg::Units(v)).await.is_err() {
                break;
            }
        }
        tick += 1;
        tokio::time::sleep(Duration::from_secs(if procs { 2 } else { 1 })).await;
    }
}

fn watch_exit(s: Arc<Session>, events: broadcast::Sender<ServerMsg>) {
    let mut rx = s.changed.subscribe();
    tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            if !s.alive() {
                let _ = events.send(ServerMsg::Exited {
                    session: s.id,
                    code: *s.exit_code.lock(),
                });
                break;
            }
        }
    });
}

/// Send a full snapshot, then only rows that changed, coalescing bursts.
/// `scroll` carries this client's requested view offset. While scrolled
/// up, the view is anchored: new output grows the offset so the lines the
/// reader is looking at stay put.
async fn stream_frames(
    s: Arc<Session>,
    tx: mpsc::Sender<ServerMsg>,
    mut scroll: watch::Receiver<u32>,
) {
    let mut rx = s.changed.subscribe();
    let mut seq = 0u64;
    let mut last: Vec<Row> = Vec::new();
    let mut last_cursor = Cursor::default();
    let mut last_title = String::new();
    let mut last_size = (0u16, 0u16);
    let mut last_flags = (u32::MAX, u32::MAX, false, false);
    let mut last_sent = std::time::Instant::now() - FRAME_GAP;
    let mut offset = 0u32;
    let mut last_history = s.history();
    loop {
        rx.borrow_and_update();
        let history = s.history();
        if offset > 0 && history > last_history {
            offset += history - last_history;
        }
        last_history = history;
        let snap = s.snapshot(offset);
        offset = snap.offset;
        let title = s.title();
        let full = (snap.cols, snap.rows) != last_size;
        let changed: Vec<(u16, Row)> = snap
            .lines
            .iter()
            .enumerate()
            .filter(|(i, row)| full || last.get(*i) != Some(*row))
            .map(|(i, row)| (i as u16, row.clone()))
            .collect();
        let flags = (snap.offset, snap.history, snap.alt_screen, snap.mouse);
        if full
            || !changed.is_empty()
            || snap.cursor != last_cursor
            || title != last_title
            || flags != last_flags
        {
            seq += 1;
            let frame = Frame {
                session: s.id,
                seq,
                cols: snap.cols,
                rows: snap.rows,
                full,
                cursor: snap.cursor,
                title: (title != last_title).then(|| title.clone()),
                changed,
                offset: snap.offset,
                history: snap.history,
                alt_screen: snap.alt_screen,
                mouse: snap.mouse,
            };
            if tx.send(ServerMsg::Frame(frame)).await.is_err() {
                return;
            }
            last_sent = std::time::Instant::now();
            last = snap.lines;
            last_cursor = snap.cursor;
            last_title = title;
            last_size = (snap.cols, snap.rows);
            last_flags = flags;
        }
        if !s.alive() {
            return;
        }
        tokio::select! {
            r = rx.changed() => if r.is_err() { return },
            r = scroll.changed() => {
                if r.is_err() { return }
                // Scrolling is the reader's own action: answer at once.
                offset = *scroll.borrow_and_update();
                continue;
            }
        }
        // Leading edge: the first change after a quiet spell (a keystroke's
        // echo) goes out after a 1 ms gather; only a busy stream is held to
        // the frame cap. (A fixed 16 ms sleep here cost every echo 16 ms.)
        let since = last_sent.elapsed();
        tokio::time::sleep(FRAME_GAP.saturating_sub(since).max(GATHER)).await;
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "bramble".into())
}

/// A moved run keeps its task link.
fn follow_move(hub: &Hub, from: u32, to: u32) {
    if let Some(t) = hub.runs.get(to).and_then(|r| r.info.lock().task) {
        let _ = from;
        hub.tasks.attach_run(t, to);
    }
}

/// Transfer errors name their path for v16+ clients (they can run several at once).
fn chunk_err(ver: u16, path: String, error: String) -> ServerMsg {
    if ver >= 16 {
        ServerMsg::ChunkErr { path, error }
    } else {
        ServerMsg::Error(error)
    }
}

/// The command a team seat runs (v8 NewTeam and v18 NewTeam2).
fn seat_cmd(m: &Member) -> anyhow::Result<Vec<String>> {
    let base = match m.kind {
        Some(AgentKind::Claude) => "claude",
        Some(AgentKind::Agy) => "agy",
        None => return Ok(vec![]),
    };
    let mut v = vec![base.to_string()];
    if !m.model.is_empty() {
        let ok = m.model.len() <= 64
            && m.model.chars().all(|c| c.is_ascii_alphanumeric() || "._-[]".contains(c));
        if !ok {
            anyhow::bail!("bad model name {:?}", m.model);
        }
        v.extend(["--model".to_string(), m.model.clone()]);
    }
    Ok(v)
}

async fn new_team(
    hub: &Arc<Hub>,
    events: &broadcast::Sender<ServerMsg>,
    tx: &mpsc::Sender<ServerMsg>,
    name: String,
    cwd: String,
    lead: Member,
    workers: Vec<Member>,
) -> anyhow::Result<()> {
    let r = tokio::task::spawn_blocking(move || -> anyhow::Result<(String, Vec<String>)> {
        let workers: Vec<Member> = workers.into_iter().take(12).collect();
        // Validate every seat before starting any, so a bad one leaves nothing half-made.
        let cmds = std::iter::once(&lead).chain(&workers).map(seat_cmd).collect::<anyhow::Result<Vec<_>>>()?;
        let dir = |m: &Member| if m.cwd.is_empty() { cwd.clone() } else { m.cwd.clone() };
        let l = tmux::create(&format!("{name}-lead"), &dir(&lead), &cmds[0])?;
        let mut ws = Vec::new();
        for (i, w) in workers.iter().enumerate() {
            ws.push(tmux::create(&format!("{name}-w{}", i + 1), &dir(w), &cmds[i + 1])?);
        }
        // Brief the team (queued until each agent is idle, so it lands once
        // claude/agy has started).
        if lead.kind.is_some() {
            comms::queue(&l, &comms::lead_brief(&l, &ws));
        }
        for (s, w) in ws.iter().zip(&workers) {
            if w.kind.is_some() {
                comms::queue(s, &comms::worker_brief(s, &l));
            }
        }
        Ok((l, ws))
    })
    .await?;
    match r {
        Ok((lead, workers)) => {
            let t = tokio::task::spawn_blocking(tmux::list).await?;
            *hub.world.tmux.lock() = t.clone();
            let _ = events.send(ServerMsg::Tmux(t));
            tx.send(ServerMsg::Team { lead, workers }).await?;
        }
        Err(e) => tx.send(ServerMsg::Error(format!("team: {e:#}"))).await?,
    }
    Ok(())
}

fn now_s() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Start a new lead for a dead lead's task: same agent, model and worktree, its original
/// brief, a note that it is a restart, then the new message.
fn revive_lead(hub: &Hub, old: &agents::Run, text: &str, events: &broadcast::Sender<ServerMsg>) -> anyhow::Result<u32> {
    let info = old.info.lock().clone();
    let task = info.task.context("not a task run")?;
    let brief = old.transcript(0).into_iter().find_map(|b| if let bramble_proto::Block::User { text } = b { Some(text) } else { None }).unwrap_or_default();
    let prompt = format!(
        "{brief}\n\n[bramble: the previous lead process (run {}) exited; you are a fresh lead in the same worktree. Check git status and git log for work already done, then continue.]\n\n{text}",
        info.id
    );
    let model = (!info.model.is_empty()).then(|| info.model.clone());
    let run = hub.runs.start(info.kind, Role::Lead, info.cwd.clone(), prompt, Some(task), model, events.clone())?;
    let id = run.id();
    hub.tasks.attach_run(task, id);
    let _ = events.send(ServerMsg::Tasks(hub.tasks.snapshot()));
    Ok(id)
}

/// v41: auto-allow state for clients.
fn auto_msg() -> ServerMsg {
    let s = agents::auto::get();
    ServerMsg::Auto { all: s.all, runs: s.runs.into_iter().collect() }
}

/// v40: (run, mode) for live claude runs with a mode set.
fn run_modes(hub: &Hub) -> Vec<(u32, String)> {
    hub.runs.list().into_iter().filter(|i| i.alive).filter_map(|i| hub.runs.get(i.id)?.mode().map(|m| (i.id, m))).collect()
}

/// Make the task's worktree and start its lead (NewTask and the scheduler).
async fn new_task(
    hub: &Arc<Hub>,
    events: &broadcast::Sender<ServerMsg>,
    repo: String,
    title: String,
    prompt: String,
    kind: AgentKind,
    by: &str,
    model: Option<String>,
) -> Result<Arc<agents::Run>> {
    let h = hub.clone();
    let t = tokio::task::spawn_blocking(move || h.tasks.create(&repo, &title))
        .await?
        .context("new task")?;
    origin::set(t.id, by);
    let _ = events.send(ServerMsg::TaskOrigins(origin::all()));
    hub.prompts.set(t.id, &prompt);
    let run = hub
        .runs
        .start(kind, Role::Lead, t.worktree.clone(), prompt, Some(t.id), model, events.clone())
        .context("start lead")?;
    hub.tasks.attach_run(t.id, run.id());
    let _ = events.send(ServerMsg::Tasks(hub.tasks.snapshot()));
    Ok(run)
}

/// v33: run one due scheduled job.
async fn fire(hub: &Arc<Hub>, events: &broadcast::Sender<ServerMsg>, s: bramble_proto::Scheduled) {
    use bramble_proto::Job;
    let what = match s.job {
        Job::Task { repo, title, prompt, kind } => {
            let label = format!("task \"{title}\"");
            match new_task(hub, events, repo, title, prompt, kind, "schedule", None).await {
                Ok(run) => Ok(format!("{label} started (run {})", run.id())),
                Err(e) => Err(format!("{label}: {e:#}")),
            }
        }
        Job::Tell { tmux, text } => {
            let live = hub.world.tmux.lock().clone();
            let n = tmux.clone();
            match tokio::task::spawn_blocking(move || comms::send(&n, &text, "scheduler", &live)).await {
                Ok(Ok(m)) => {
                    let _ = events.send(ServerMsg::TeamMsg(m));
                    Ok(format!("told {tmux}"))
                }
                Ok(Err(e)) => Err(format!("tell {tmux}: {e:#}")),
                Err(e) => Err(format!("tell {tmux}: {e}")),
            }
        }
        Job::Run { cwd, cmd } => {
            let (h, ev, id, what) = (hub.clone(), events.clone(), s.id, format!("`{cmd}` in {}", knife::short(&cwd)));
            let w = what.clone();
            match knife::spawn_run(s.id, &cwd, &cmd, move |ok, tail| {
                let d = bramble_proto::JobDone { id, at: knife::now(), what: w.clone(), ok, tail: tail.clone() };
                h.schedule.finish(d.clone());
                let _ = ev.send(ServerMsg::ScheduleDone(d));
                let title = if ok { "scheduled run finished" } else { "scheduled run failed" };
                let _ = ev.send(ServerMsg::Notify { title: title.into(), body: format!("{w}\n{}", tail.lines().last().unwrap_or("")), tmux: None });
            }) {
                // finished later, by the watcher above
                Ok(_) => return knife::log(&format!("#{} started: {what}", s.id)),
                Err(e) => Err(format!("run {what}: {e:#}")),
            }
        }
    };
    let d = bramble_proto::JobDone {
        id: s.id,
        at: knife::now(),
        what: knife::unhome(match &what { Ok(b) | Err(b) => b }),
        ok: what.is_ok(),
        tail: match &what { Ok(_) => String::new(), Err(e) => knife::unhome(e) },
    };
    hub.schedule.finish(d.clone());
    let _ = events.send(ServerMsg::ScheduleDone(d));
    let (title, body) = match &what {
        Ok(b) => ("scheduled job ran".to_string(), b.clone()),
        Err(b) => ("scheduled job failed".to_string(), b.clone()),
    };
    knife::log(&format!("#{} {}: {}", s.id, if what.is_ok() { "ok" } else { "FAILED" }, body));
    let _ = events.send(ServerMsg::Notify { title, body: knife::unhome(&body), tmux: None });
}
