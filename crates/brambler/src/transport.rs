//! Connection to brambled, kept alive forever on a tokio thread.
//!
//! `BRAMBLE_HOST=local` talks to the unix socket (running on the VM itself);
//! anything else is an ssh host alias: `ssh HOST ~/.local/bin/brambled bridge`.
//! Preferred: iroh QUIC straight to brambled (survives wifi <-> hotspot via
//! connection migration, relays when direct paths fail). The device key lives
//! in ~/.config/bramble/device.key (shared with the CLI); the first run fetches
//! the server id and pairs this Mac over the ssh that already works. ssh stays
//! the fallback whenever QUIC can't connect.

use std::sync::OnceLock;
use std::time::Duration;

use anyhow::Context as _;
use bramble_proto::{read_msg, write_msg, ClientMsg, DeviceKind, ServerMsg, ALPN_FWD, VERSION};
use futures::channel::mpsc::UnboundedSender as UiTx;
use futures::channel::oneshot;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::Command;
use tokio::sync::mpsc;

pub enum Event {
    Connecting,
    /// Which link carries this connection ("quic" or "ssh").
    Via(&'static str),
    Connected,
    Lost(String),
    Msg(ServerMsg),
}

pub fn start(host: String, ui: UiTx<Event>) -> mpsc::UnboundedSender<ClientMsg> {
    let (tx, mut rx) = mpsc::unbounded_channel::<ClientMsg>();
    std::thread::Builder::new()
        .name("bramble-net".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            rt.block_on(async move {
                let mut backoff = Duration::from_millis(300);
                let mut quic = Quic::default();
                loop {
                    let _ = ui.unbounded_send(Event::Connecting);
                    let err = match connect(&host, &ui, &mut rx, &mut backoff, &mut quic).await {
                        Ok(()) => "closed".to_string(),
                        Err(e) => format!("{e:#}"),
                    };
                    if ui.unbounded_send(Event::Lost(err)).is_err() {
                        return; // window closed
                    }
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(5));
                }
            });
        })
        .unwrap();
    tx
}

/// What port forwards need, published once QUIC is set up.
static LINK: OnceLock<(tokio::runtime::Handle, iroh::Endpoint, iroh::EndpointId)> = OnceLock::new();

/// True once port forwards can be made (QUIC is set up, even while ssh carries the session).
pub fn link_up() -> bool {
    LINK.get().is_some()
}

/// A forwarded port; dropping it closes the listener and every connection.
pub struct Forward(tokio::task::AbortHandle);

impl Drop for Forward {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Listen on a loopback port of this Mac and carry each connection to the VM's
/// `port` over QUIC. The receiver resolves once the link is up, or says why not.
pub fn forward(port: u16) -> anyhow::Result<(u16, Forward, oneshot::Receiver<Result<(), String>>)> {
    let (rt, ep, server) = LINK.get().context("port forwarding needs the QUIC link, which is not up")?.clone();
    // the same port here when it is free, else any free one
    let l = std::net::TcpListener::bind(("127.0.0.1", port)).or_else(|_| std::net::TcpListener::bind(("127.0.0.1", 0)))?;
    l.set_nonblocking(true)?;
    let local = l.local_addr()?.port();
    let (ready, rx) = oneshot::channel();
    let task = rt.spawn(serve(l, ep, server, port, ready));
    Ok((local, Forward(task.abort_handle()), rx))
}

async fn serve(l: std::net::TcpListener, ep: iroh::Endpoint, server: iroh::EndpointId, port: u16, ready: oneshot::Sender<Result<(), String>>) {
    let dial = || async { anyhow::Ok(tokio::time::timeout(Duration::from_secs(8), ep.connect(server, ALPN_FWD)).await??) };
    let (mut conn, l) = match (dial().await, tokio::net::TcpListener::from_std(l)) {
        (Ok(c), Ok(l)) => (c, l),
        (Err(e), _) => return drop(ready.send(Err(format!("{e:#}")))),
        (_, Err(e)) => return drop(ready.send(Err(e.to_string()))),
    };
    let _ = ready.send(Ok(()));
    let mut open = tokio::task::JoinSet::new();
    while let Ok((tcp, _)) = l.accept().await {
        if conn.close_reason().is_some() {
            match dial().await {
                Ok(c) => conn = c,
                Err(_) => continue, // this request gets an empty reply; the next retries
            }
        }
        let conn = conn.clone();
        open.spawn(async move {
            use tokio::io::AsyncWriteExt;
            let Ok((mut send, mut recv)) = conn.open_bi().await else { return };
            if send.write_all(&port.to_be_bytes()).await.is_err() {
                return;
            }
            let (mut from, mut to) = tcp.into_split();
            let up = async {
                let _ = tokio::io::copy(&mut from, &mut send).await;
                let _ = send.finish();
            };
            let down = async {
                let _ = tokio::io::copy(&mut recv, &mut to).await;
                let _ = to.shutdown().await;
            };
            tokio::join!(up, down);
        });
        while open.try_join_next().is_some() {}
    }
}

/// How this Mac names itself to the server.
pub fn device_name() -> String {
    std::env::var("HOSTNAME").unwrap_or_else(|_| "laptop".into())
}

/// QUIC state that lives as long as the app: one endpoint, one cached server id.
#[derive(Default)]
struct Quic {
    ep: Option<iroh::Endpoint>,
    server: Option<iroh::EndpointId>,
    /// Set once QUIC failed to set up; ssh is used until the app restarts.
    off: bool,
    /// QUIC reached the VM directly last time: worth trying first. Otherwise ssh goes first (no waiting
    /// for a UDP path that is blocked) and QUIC is probed in the background.
    direct_ok: bool,
}

fn cfg_dir() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/bramble")
}

/// This device's QUIC key, created once (0600), shared with the bramble CLI.
fn device_key() -> anyhow::Result<iroh::SecretKey> {
    let dir = cfg_dir();
    let p = dir.join("device.key");
    if let Ok(b) = std::fs::read(&p) {
        let b: [u8; 32] = b.as_slice().try_into().map_err(|_| anyhow::anyhow!("bad device.key"))?;
        return Ok(iroh::SecretKey::from_bytes(&b));
    }
    std::fs::create_dir_all(&dir)?;
    let k = iroh::SecretKey::generate();
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&p)?.write_all(&k.to_bytes())?;
    Ok(k)
}

/// Run a short command on the VM over ssh (batch mode: never prompts).
async fn ssh_run(host: &str, cmd: &str) -> anyhow::Result<String> {
    let out = Command::new("ssh").args(["-o", "BatchMode=yes", "-o", "ConnectTimeout=8", host, cmd]).output().await?;
    anyhow::ensure!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

impl Quic {
    /// First run: learn the server id and pair this Mac (over ssh), then keep an endpoint.
    async fn ready(&mut self, host: &str) -> anyhow::Result<()> {
        let key = device_key()?;
        if self.server.is_none() {
            let cache = cfg_dir().join(format!("server-{host}.id"));
            let id = match std::env::var("BRAMBLE_QUIC").ok().or_else(|| std::fs::read_to_string(&cache).ok()) {
                Some(id) => id,
                None => {
                    let id = ssh_run(host, "~/.local/bin/brambled id").await?;
                    let _ = std::fs::write(&cache, &id);
                    id
                }
            };
            self.server = Some(id.trim().parse()?);
        }
        let paired = cfg_dir().join(format!("paired-{host}"));
        if !paired.exists() {
            ssh_run(host, &format!("~/.local/bin/brambled pair {} mac", key.public())).await?;
            let _ = std::fs::write(&paired, "1");
        }
        if self.ep.is_none() {
            self.ep = Some(iroh::Endpoint::builder(iroh::endpoint::presets::N0).secret_key(key).bind().await?);
        }
        if let (Some(ep), Some(server)) = (&self.ep, self.server) {
            let _ = LINK.set((tokio::runtime::Handle::current(), ep.clone(), server));
        }
        Ok(())
    }
}

/// True once the connection's selected path is a direct IP path (hole-punched or open UDP).
async fn direct(conn: &iroh::endpoint::Connection) -> bool {
    for _ in 0..20 {
        if conn.paths().iter().any(|p| p.is_selected() && p.is_ip()) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    false
}

/// Resolves when QUIC can reach the VM directly, so a link on ssh can move over.
async fn quic_ready(ep: Option<iroh::Endpoint>, server: Option<iroh::EndpointId>) {
    let (Some(ep), Some(server)) = (ep, server) else { return std::future::pending().await };
    loop {
        tokio::time::sleep(Duration::from_secs(10)).await;
        if let Ok(Ok(c)) = tokio::time::timeout(Duration::from_secs(8), ep.connect(server, bramble_proto::ALPN)).await {
            if direct(&c).await {
                return;
            }
        }
    }
}

async fn connect(
    host: &str,
    ui: &UiTx<Event>,
    rx: &mut mpsc::UnboundedReceiver<ClientMsg>,
    backoff: &mut Duration,
    quic: &mut Quic,
) -> anyhow::Result<()> {
    if host != "local" && !quic.off && quic.direct_ok && std::env::var("BRAMBLE_NO_QUIC").is_err() {
        match quic.ready(host).await {
            Err(e) => {
                eprintln!("[brambler] quic setup failed, using ssh (will retry): {e:#}");
                // ponytail: retried on every reconnect; a permanent `off` left the app on ssh until restart
            }
            Ok(()) => {
                let (ep, server) = (quic.ep.clone().unwrap(), quic.server.unwrap());
                match tokio::time::timeout(Duration::from_secs(4), ep.connect(server, bramble_proto::ALPN)).await {
                    Ok(Ok(conn)) if direct(&conn).await => {
                        quic.direct_ok = true;
                        let (send, recv) = conn.open_bi().await?;
                        let _ = ui.unbounded_send(Event::Via("quic"));
                        // conn stays alive for this scope; migration keeps it across networks
                        let res = run(recv, send, ui, rx, backoff).await;
                        drop(conn);
                        return res;
                    }
                    // ponytail: through the n0 relay (Frankfurt) every key costs ~300 ms from India: ssh is faster
                    Ok(Ok(conn)) => {
                        eprintln!("[brambler] quic only reaches the VM through a relay, using ssh (open UDP to the VM or join the tailnet)");
                        quic.direct_ok = false;
                        drop(conn);
                    }
                    Ok(Err(e)) => { quic.direct_ok = false; eprintln!("[brambler] quic connect failed, trying ssh: {e:#}") }
                    Err(_) => { quic.direct_ok = false; eprintln!("[brambler] quic connect timed out, trying ssh") }
                }
            }
        }
    }
    if host != "local" {
        let _ = ui.unbounded_send(Event::Via("ssh"));
    }
    if host == "local" {
        let path = std::env::var("BRAMBLE_SOCKET").unwrap_or_else(|_| {
            format!("{}/brambled.sock", std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into()))
        });
        let (r, w) = tokio::net::UnixStream::connect(path).await?.into_split();
        run(r, w, ui, rx, backoff).await
    } else {
        let mut child = Command::new("ssh")
            .args(["-T", "-o", "ServerAliveInterval=5", "-o", "ServerAliveCountMax=2", "-o", "ConnectTimeout=8"])
            .arg(host)
            .arg("~/.local/bin/brambled bridge")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let w = child.stdin.take().unwrap();
        let r = child.stdout.take().unwrap();
        // on ssh: keep trying QUIC and move over as soon as it can go direct
        if !quic.off && std::env::var("BRAMBLE_NO_QUIC").is_err() {
            let _ = tokio::time::timeout(Duration::from_secs(2), quic.ready(host)).await; // endpoint + id, no network wait
        }
        let better = quic_ready(quic.ep.clone(), quic.server);
        tokio::select! {
            r = run(r, w, ui, rx, backoff) => r,
            _ = better => { quic.direct_ok = true; eprintln!("[brambler] quic is direct now, switching from ssh"); Ok(()) }
        }
    }
}

async fn run<R, W>(
    mut r: R,
    mut w: W,
    ui: &UiTx<Event>,
    rx: &mut mpsc::UnboundedReceiver<ClientMsg>,
    backoff: &mut Duration,
) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin,
{
    let device = device_name();
    write_msg(&mut w, &ClientMsg::Hello { version: VERSION, device, kind: DeviceKind::Desktop }).await?;
    let ui2 = ui.clone();
    let mut reader = tokio::spawn(async move {
        let mut first = true;
        while let Some(m) = read_msg::<_, ServerMsg>(&mut r).await? {
            if first {
                first = false;
                let _ = ui2.unbounded_send(Event::Connected);
            }
            if ui2.unbounded_send(Event::Msg(m)).is_err() {
                break;
            }
        }
        anyhow::Ok(())
    });
    let mut ping = tokio::time::interval(Duration::from_secs(10));
    let mut n = 0u64;
    loop {
        tokio::select! {
            res = &mut reader => { return res?; }
            m = rx.recv() => match m {
                Some(m) => { write_msg(&mut w, &m).await?; *backoff = Duration::from_millis(300); }
                None => return Ok(()),
            },
            _ = ping.tick() => { n += 1; write_msg(&mut w, &ClientMsg::Ping(n)).await?; }
        }
    }
}
