//! Connection to brambled, kept alive forever on a tokio thread.
//!
//! `BRAMBLE_HOST=local` talks to the unix socket (running on the VM itself);
//! anything else is an ssh host alias: `ssh HOST ~/.local/bin/brambled bridge`.
//! ssh already works on campus wifi (:443), so this is the "secure by default"
//! path; a QUIC/WebSocket transport can slot in later behind the same events.

use std::time::Duration;

use bramble_proto::{read_msg, write_msg, ClientMsg, DeviceKind, ServerMsg, VERSION};
use futures::channel::mpsc::UnboundedSender as UiTx;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::process::Command;
use tokio::sync::mpsc;

pub enum Event {
    Connecting,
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
                loop {
                    let _ = ui.unbounded_send(Event::Connecting);
                    let err = match connect(&host, &ui, &mut rx, &mut backoff).await {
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

async fn connect(
    host: &str,
    ui: &UiTx<Event>,
    rx: &mut mpsc::UnboundedReceiver<ClientMsg>,
    backoff: &mut Duration,
) -> anyhow::Result<()> {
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
        run(r, w, ui, rx, backoff).await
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
    let device = std::env::var("HOSTNAME").unwrap_or_else(|_| "laptop".into());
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
