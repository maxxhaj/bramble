//! brambled: owns agent terminals on the VM and streams their *state* to
//! clients. `brambled serve` runs the daemon; `brambled bridge` pipes the
//! protocol over stdio, so `ssh bramble brambled bridge` is a transport that
//! works anywhere ssh does (campus :443 included).

mod agents;
mod objects;
mod session;
mod tasks;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use bramble_proto::{read_msg, write_msg, ClientMsg, Cursor, Frame, Role, Row, ServerMsg, SessionId, VERSION};
use parking_lot::Mutex;
use session::Session;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::{broadcast, mpsc, watch};
use tokio::task::JoinHandle;

/// Minimum gap between frames to one client for one session (~60 fps cap).
const FRAME_GAP: Duration = Duration::from_millis(16);

#[derive(Default)]
pub struct Hub {
    pub world: objects::World,
    pub sessions: Mutex<HashMap<SessionId, Arc<Session>>>,
    next_id: Mutex<SessionId>,
    pub runs: agents::Runs,
    pub tasks: tasks::Tasks,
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
        Err(_) => PathBuf::from(format!("/tmp/brambled-{}.sock", std::env::var("USER").unwrap_or_default())),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let arg = std::env::args().nth(1).unwrap_or_default();
    match arg.as_str() {
        "serve" => serve().await,
        "bridge" => bridge().await,
        _ => {
            eprintln!("usage: brambled serve | bridge");
            std::process::exit(2);
        }
    }
}

async fn bridge() -> Result<()> {
    let path = socket_path();
    let sock = UnixStream::connect(&path).await.with_context(|| format!("connect {}", path.display()))?;
    let (mut sr, mut sw) = sock.into_split();
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    tokio::select! {
        r = tokio::io::copy(&mut stdin, &mut sw) => { r?; }
        r = tokio::io::copy(&mut sr, &mut stdout) => { r?; }
    }
    Ok(())
}

async fn serve() -> Result<()> {
    let path = socket_path();
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).with_context(|| format!("bind {}", path.display()))?;
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    eprintln!("brambled {} listening on {}", env!("CARGO_PKG_VERSION"), path.display());
    let hub = Arc::new(Hub {
        world: objects::World::load(),
        sessions: Default::default(),
        next_id: Default::default(),
        runs: Default::default(),
        tasks: tasks::Tasks::load(),
    });
    // Streaming agent text sends many small events; keep room for bursts.
    let (events, _) = broadcast::channel::<ServerMsg>(1024);
    {
        // Task states follow their agents; diff stats follow the worktree.
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(Duration::from_secs(3)).await;
                let h = hub.clone();
                let changed = tokio::task::spawn_blocking(move || h.tasks.refresh(&h.runs.list())).await.unwrap_or(false);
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
    loop {
        let (stream, _) = listener.accept().await?;
        let (r, w) = stream.into_split();
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            if let Err(e) = client(hub, events, r, w).await {
                eprintln!("client ended: {e:#}");
            }
        });
    }
}

/// Serve one client over any byte stream (unix socket now, QUIC later).
async fn client<R, W>(hub: Arc<Hub>, events: broadcast::Sender<ServerMsg>, mut r: R, mut w: W) -> Result<()>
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
    let event_fwd = tokio::spawn(async move {
        loop {
            let m = match ev.recv().await {
                Ok(m) => m,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => break,
            };
            if let ServerMsg::Block { run, .. } = &m {
                if !open_fwd.lock().contains(run) {
                    continue;
                }
            }
            if etx.send(m).await.is_err() {
                break;
            }
        }
    });

    let mut subs: HashMap<SessionId, (JoinHandle<()>, watch::Sender<u32>)> = HashMap::new();
    let result = async {
        while let Some(msg) = read_msg::<_, ClientMsg>(&mut r).await? {
            match msg {
                ClientMsg::Hello { version, .. } => {
                    tx.send(ServerMsg::Welcome { version: VERSION, server: hostname() }).await?;
                    if version != VERSION {
                        tx.send(ServerMsg::Error(format!("protocol {version} != {VERSION}"))).await?;
                    }
                    tx.send(ServerMsg::Sessions(hub.list())).await?;
                    for m in hub.world.snapshot() {
                        tx.send(m).await?;
                    }
                    tx.send(ServerMsg::Runs(hub.runs.list())).await?;
                    tx.send(ServerMsg::Tasks(hub.tasks.snapshot())).await?;
                }
                ClientMsg::StartRun { kind, cwd, prompt, task, model } => {
                    let role = if task.is_some() { Role::Worker } else { Role::Solo };
                    match hub.runs.start(kind, role, cwd, prompt, task, model, events.clone()) {
                        Ok(run) => {
                            let id = run.id();
                            if let Some(t) = task {
                                hub.tasks.attach_run(t, id);
                                let _ = events.send(ServerMsg::Tasks(hub.tasks.snapshot()));
                            }
                            open.lock().insert(id);
                            tx.send(ServerMsg::Transcript { run: id, start: 0, blocks: run.transcript(0) }).await?;
                            tx.send(ServerMsg::RunStarted { run: id }).await?;
                        }
                        Err(e) => tx.send(ServerMsg::Error(format!("start agent: {e:#}"))).await?,
                    }
                }
                ClientMsg::OpenRun { run } => match hub.runs.get(run) {
                    Some(r) => {
                        open.lock().insert(run);
                        tx.send(ServerMsg::Transcript { run, start: 0, blocks: r.transcript(0) }).await?;
                    }
                    None => tx.send(ServerMsg::Error(format!("no run {run}"))).await?,
                },
                ClientMsg::CloseRun { run } => {
                    open.lock().remove(&run);
                }
                ClientMsg::Prompt { run, text } => {
                    if let Some(r) = hub.runs.get(run) {
                        r.prompt(text);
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
                ClientMsg::StopRun { run } => {
                    if let Some(r) = hub.runs.get(run) {
                        r.stop();
                    }
                }
                ClientMsg::NewTask { repo, title, prompt, kind } => {
                    let h = hub.clone();
                    let t2 = title.clone();
                    match tokio::task::spawn_blocking(move || h.tasks.create(&repo, &t2)).await? {
                        Ok(t) => match hub.runs.start(kind, Role::Lead, t.worktree.clone(), prompt, Some(t.id), None, events.clone()) {
                            Ok(run) => {
                                let id = run.id();
                                hub.tasks.attach_run(t.id, id);
                                let _ = events.send(ServerMsg::Tasks(hub.tasks.snapshot()));
                                open.lock().insert(id);
                                tx.send(ServerMsg::Transcript { run: id, start: 0, blocks: run.transcript(0) }).await?;
                                tx.send(ServerMsg::RunStarted { run: id }).await?;
                            }
                            Err(e) => tx.send(ServerMsg::Error(format!("start lead: {e:#}"))).await?,
                        },
                        Err(e) => tx.send(ServerMsg::Error(format!("new task: {e:#}"))).await?,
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
                    let lead = hub.tasks.get(task).and_then(|t| t.runs.first().copied()).and_then(|r| hub.runs.get(r));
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
                    let id = {
                        let mut n = hub.next_id.lock();
                        *n += 1;
                        *n
                    };
                    match Session::spawn(id, name, cwd, cmd) {
                        Ok(s) => {
                            hub.sessions.lock().insert(id, s.clone());
                            watch_exit(s, events.clone());
                            tx.send(ServerMsg::Spawned { session: id }).await?;
                            let _ = events.send(ServerMsg::Sessions(hub.list()));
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
                    None => tx.send(ServerMsg::Error(format!("no session {session}"))).await?,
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
                ClientMsg::Resize { session, cols, rows } => {
                    if let Some(s) = hub.get(session) {
                        s.resize(cols, rows);
                    }
                }
                ClientMsg::Scroll { session, offset } => {
                    if let Some((_, stx)) = subs.get(&session) {
                        let _ = stx.send(offset);
                    }
                }
                ClientMsg::Kill { session } => {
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
    event_fwd.abort();
    drop(tx);
    let _ = writer.await;
    result
}

fn watch_exit(s: Arc<Session>, events: broadcast::Sender<ServerMsg>) {
    let mut rx = s.changed.subscribe();
    tokio::spawn(async move {
        while rx.changed().await.is_ok() {
            if !s.alive() {
                let _ = events.send(ServerMsg::Exited { session: s.id, code: *s.exit_code.lock() });
                break;
            }
        }
    });
}

/// Send a full snapshot, then only rows that changed, coalescing bursts.
/// `scroll` carries this client's requested view offset. While scrolled
/// up, the view is anchored: new output grows the offset so the lines the
/// reader is looking at stay put.
async fn stream_frames(s: Arc<Session>, tx: mpsc::Sender<ServerMsg>, mut scroll: watch::Receiver<u32>) {
    let mut rx = s.changed.subscribe();
    let mut seq = 0u64;
    let mut last: Vec<Row> = Vec::new();
    let mut last_cursor = Cursor::default();
    let mut last_title = String::new();
    let mut last_size = (0u16, 0u16);
    let mut last_flags = (u32::MAX, u32::MAX, false, false);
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
        if full || !changed.is_empty() || snap.cursor != last_cursor || title != last_title || flags != last_flags {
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
        tokio::time::sleep(FRAME_GAP).await;
    }
}

pub fn hostname() -> String {
    std::fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).unwrap_or_else(|_| "bramble".into())
}
