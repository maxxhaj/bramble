//! bramble-core: the client brain shared by bramble apps.
//!
//! One connection per process. The app talks to it with JSON:
//! - `connect(key_dir, server_id, pair_token, name)` starts a QUIC link to
//!   brambled that reconnects on its own (network changes, sleep).
//! - `send(json)` sends a `ClientMsg` (serde JSON form).
//! - `poll(timeout_ms)` returns the next event: a `ServerMsg` as JSON, or
//!   `{"Conn":{"up":bool,"err":"..."}}` when the link goes up or down.
//! - `forward(vm_port)` opens the VM's 127.0.0.1:vm_port on a local port.
//!
//! Android reaches these through the JNI exports at the bottom
//! (class `dev.bramble.app.Core`).

use anyhow::{Context, Result};
use bramble_proto::{read_msg, write_msg, ClientMsg, DeviceKind, ServerMsg, ALPN, ALPN_FWD, VERSION};
use parking_lot::Mutex;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::OnceLock;
use std::time::Duration;
use tokio::sync::mpsc as tmpsc;

struct Core {
    rt: tokio::runtime::Runtime,
    out: Mutex<Option<tmpsc::UnboundedSender<ClientMsg>>>,
    ev_tx: mpsc::Sender<String>,
    ev_rx: Mutex<mpsc::Receiver<String>>,
    link: Mutex<Option<(iroh::Endpoint, iroh::EndpointId)>>,
}

fn core() -> &'static Core {
    static CORE: OnceLock<Core> = OnceLock::new();
    CORE.get_or_init(|| {
        let (ev_tx, ev_rx) = mpsc::channel();
        Core {
            rt: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime"),
            out: Mutex::new(None),
            ev_tx,
            ev_rx: Mutex::new(ev_rx),
            link: Mutex::new(None),
        }
    })
}

fn emit(s: String) {
    let _ = core().ev_tx.send(s);
}

/// {"Path":{"direct":true,"addr":"1.2.3.4:60010","rtt":41,"dial":812}} — which route the
/// link uses now; dial is the connect time in ms on the first one after a dial, else 0.
fn path_event(conn: &iroh::endpoint::Connection, dial: u64) {
    for p in conn.paths().iter() {
        if p.is_selected() {
            let addr = match p.remote_addr() {
                iroh::TransportAddr::Ip(a) => a.to_string(),
                iroh::TransportAddr::Relay(u) => u.to_string(),
                a => format!("{a:?}"),
            };
            let rtt = p.rtt().as_millis() as u64;
            emit(serde_json::json!({"Path": {"direct": p.is_ip(), "addr": addr, "rtt": rtt, "dial": dial}}).to_string());
            return;
        }
    }
}

fn conn_event(up: bool, err: &str) {
    emit(serde_json::json!({"Conn": {"up": up, "err": err}}).to_string());
}

/// Load this device's key from `dir/device.key`, creating it the first time.
pub fn device_key(dir: &Path) -> Result<iroh::SecretKey> {
    let p = dir.join("device.key");
    if let Ok(b) = std::fs::read(&p) {
        let b: [u8; 32] = b.as_slice().try_into().context("bad device.key")?;
        return Ok(iroh::SecretKey::from_bytes(&b));
    }
    std::fs::create_dir_all(dir)?;
    let k = iroh::SecretKey::generate();
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, k.to_bytes())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600))?;
    }
    std::fs::rename(&tmp, &p)?;
    Ok(k)
}

/// This device's id, which `brambled pair <id>` expects.
pub fn device_id(key_dir: &str) -> Result<String> {
    Ok(device_key(Path::new(key_dir))?.public().to_string())
}

/// Parse `bramble://pair?server=<id>&token=<hex>` into (server, token).
pub fn parse_pair_link(link: &str) -> Option<(String, String)> {
    let q = link.trim().split_once('?')?.1;
    let (mut server, mut token) = (None, None);
    for kv in q.split('&') {
        match kv.split_once('=') {
            Some(("server", v)) => server = Some(v.to_string()),
            Some(("token", v)) => token = Some(v.to_string()),
            _ => {}
        }
    }
    Some((server?, token.unwrap_or_default()))
}

/// Start (or restart) the link. Returns at once; watch `poll` for `Conn`.
pub fn connect(key_dir: &str, server: &str, token: &str, name: &str) -> Result<()> {
    let c = core();
    let server: iroh::EndpointId = server.trim().parse().context("bad server id")?;
    let dir = PathBuf::from(key_dir);
    let key = device_key(&dir)?;
    // A second connect to the same server without a pairing token while the link task is
    // still alive (it retries on its own) must not tear the live connection down: that
    // showed up on the vm as "connected, connected, closed by peer: 0".
    let same = c.link.lock().as_ref().map(|(_, s)| *s == server).unwrap_or(false);
    if token.trim().is_empty() && same && c.out.lock().as_ref().is_some_and(|t| !t.is_closed()) {
        return Ok(());
    }
    let (tx, rx) = tmpsc::unbounded_channel();
    // Dropping the old sender ends the old link task.
    *c.out.lock() = Some(tx);
    let (token, name) = (token.trim().to_string(), name.to_string());
    c.rt.spawn(async move {
        if let Err(e) = link(key, dir, server, token, name, rx).await {
            conn_event(false, &format!("{e:#}"));
        }
    });
    Ok(())
}

async fn link(
    key: iroh::SecretKey,
    dir: PathBuf,
    server: iroh::EndpointId,
    mut token: String,
    name: String,
    mut rx: tmpsc::UnboundedReceiver<ClientMsg>,
) -> Result<()> {
    fn force_relay() -> bool {
        std::env::var("BRAMBLE_FORCE_RELAY").is_ok_and(|v| v == "1")
    }
    // One endpoint for the life of the app: a fresh one re-does relay discovery and
    // loses the direct paths the old one already found (slow reconnects on the phone).
    // The server's own relay (saved from its Addrs) goes first in our relay map, so a phone
    // on a UDP-blocked network homes on the VM instead of n0's far relay.
    let saved = std::fs::read_to_string(dir.join("addrs.txt")).unwrap_or_default();
    let own_relay: Option<iroh::RelayUrl> =
        saved.lines().map(str::trim).find(|l| l.starts_with("http")).and_then(|l| l.parse().ok());
    let old = core().link.lock().as_ref().map(|(e, _)| e.clone());
    let ep = match old {
        Some(e) if !e.is_closed() && e.id() == key.public() => e,
        _ => {
            let mut b = iroh::Endpoint::builder(iroh::endpoint::presets::N0).secret_key(key);
            if let Some(u) = &own_relay {
                let map = iroh::RelayMap::from(u.clone());
                // BRAMBLE_FORCE_RELAY=1: only our own relay, no n0 fallback, no UDP (measure the relay)
                if !force_relay() {
                    map.extend(&iroh::defaults::prod::default_relay_map());
                }
                b = b.relay_mode(iroh::RelayMode::Custom(map));
            }
            if force_relay() {
                b = b.clear_ip_transports();
            }
            b.bind().await.context("bind endpoint")?
        }
    };
    *core().link.lock() = Some((ep.clone(), server));
    let mut backoff = 1u64;
    loop {
        let r: Result<()> = async {
            // Dial the server's last known direct addresses too (saved from its Addrs
            // message): with them QUIC goes straight to udp/60010 instead of waiting for
            // relay discovery and holepunching to find a direct path.
            let known: Vec<iroh::TransportAddr> = std::fs::read_to_string(dir.join("addrs.txt"))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| {
                    let l = l.trim();
                    if l.starts_with("http") {
                        l.parse().ok().map(iroh::TransportAddr::Relay)
                    } else if force_relay() {
                        None
                    } else {
                        l.parse().ok().map(iroh::TransportAddr::Ip)
                    }
                })
                .collect();
            let addr = iroh::EndpointAddr::from_parts(server, known);
            let t0 = std::time::Instant::now();
            let conn = tokio::time::timeout(Duration::from_secs(20), ep.connect(addr, ALPN))
                .await
                .context("connect timed out")?
                .context("connect")?;
            let (mut w, mut r) = conn.open_bi().await?;
            path_event(&conn, t0.elapsed().as_millis() as u64);
            let pc = conn.clone();
            let _paths = AbortOnDrop(tokio::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    path_event(&pc, 0);
                }
            }));
            if !token.is_empty() {
                write_msg(&mut w, &ClientMsg::Pair { token: token.clone(), name: name.clone() }).await?;
            }
            write_msg(
                &mut w,
                &ClientMsg::Hello { version: VERSION, device: name.clone(), kind: DeviceKind::Phone },
            )
            .await?;
            // Reads run in their own task: read_msg is not cancel-safe, and inside the
            // select! below a send or ping winning the race dropped a half-read frame,
            // desyncing the stream ("bad frame length …") and killing the link every second.
            let (itx, mut irx) = tmpsc::unbounded_channel::<Result<Option<ServerMsg>>>();
            let reader = tokio::spawn(async move {
                loop {
                    let m = read_msg::<_, ServerMsg>(&mut r).await;
                    let stop = !matches!(m, Ok(Some(_)));
                    if itx.send(m).is_err() || stop {
                        break;
                    }
                }
            });
            let _abort = AbortOnDrop(reader);
            let mut up = false;
            let mut ping = tokio::time::interval(Duration::from_secs(15));
            loop {
                tokio::select! {
                    m = irx.recv() => {
                        let Some(m) = m.transpose()? .flatten() else { anyhow::bail!("server closed the link") };
                        if let ServerMsg::Welcome { .. } = m {
                            // Paired now; the token is single-use.
                            token.clear();
                            up = true;
                            backoff = 1;
                            conn_event(true, "");
                        }
                        if let ServerMsg::Addrs(a) = &m {
                            let _ = std::fs::write(dir.join("addrs.txt"), a.join("\n"));
                        }
                        emit(serde_json::to_string(&m)?);
                    }
                    m = rx.recv() => match m {
                        Some(m) => write_msg(&mut w, &m).await?,
                        None => return Ok(()), // replaced by a new connect()
                    },
                    _ = ping.tick() => if up { write_msg(&mut w, &ClientMsg::Ping(0)).await? },
                }
            }
        }
        .await;
        match r {
            Ok(()) => return Ok(()),
            Err(e) => conn_event(false, &format!("{e:#}")),
        }
        if rx.is_closed() {
            return Ok(());
        }
        // First retry is quick (a dropped wifi→mobile handover usually just needs a redial).
        tokio::time::sleep(Duration::from_millis(250 * backoff)).await;
        backoff = (backoff * 2).min(32);
    }
}

/// Send a ClientMsg given as serde JSON, e.g. `{"AttachTmux":{"name":"x"}}`.
pub fn send(json: &str) -> Result<()> {
    let m: ClientMsg = serde_json::from_str(json).context("bad ClientMsg json")?;
    core()
        .out
        .lock()
        .as_ref()
        .context("not connected")?
        .send(m)
        .ok()
        .context("link stopped")
}

/// Next event as JSON, or None after `timeout_ms`.
pub fn poll(timeout_ms: u64) -> Option<String> {
    core()
        .ev_rx
        .lock()
        .recv_timeout(Duration::from_millis(timeout_ms))
        .ok()
}

/// Open the VM's 127.0.0.1:`vm_port` at 127.0.0.1:<returned port> here.
pub fn forward(vm_port: u16) -> Result<u16> {
    let c = core();
    let (ep, server) = c.link.lock().clone().context("connect first")?;
    c.rt.block_on(async move {
        let l = tokio::net::TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = l.local_addr()?.port();
        tokio::spawn(async move {
            let conn: tokio::sync::Mutex<Option<iroh::endpoint::Connection>> = Default::default();
            let conn = std::sync::Arc::new(conn);
            while let Ok((tcp, _)) = l.accept().await {
                let (ep, conn) = (ep.clone(), conn.clone());
                tokio::spawn(async move {
                    let c = {
                        let mut g = conn.lock().await;
                        if g.as_ref().map(|c| c.close_reason().is_some()).unwrap_or(true) {
                            *g = ep.connect(server, ALPN_FWD).await.ok();
                        }
                        g.clone()
                    };
                    let Some(c) = c else { return };
                    let Ok((mut send, mut recv)) = c.open_bi().await else { return };
                    use tokio::io::AsyncWriteExt;
                    if send.write_all(&vm_port.to_be_bytes()).await.is_err() {
                        return;
                    }
                    let (mut tr, mut tw) = tcp.into_split();
                    let up = async {
                        let _ = tokio::io::copy(&mut tr, &mut send).await;
                        let _ = send.finish();
                    };
                    let down = async {
                        let _ = tokio::io::copy(&mut recv, &mut tw).await;
                        let _ = tw.shutdown().await;
                    };
                    tokio::join!(up, down);
                });
            }
        });
        Ok(port)
    })
}

// ---------------------------------------------------------------- JNI
mod jni_api {
    use jni::objects::{JClass, JString};
    use jni::sys::{jint, jlong, jstring};
    use jni::JNIEnv;

    fn s(env: &mut JNIEnv, j: &JString) -> String {
        env.get_string(j).map(|s| s.into()).unwrap_or_default()
    }
    fn out(env: &mut JNIEnv, v: String) -> jstring {
        env.new_string(v).map(|s| s.into_raw()).unwrap_or(std::ptr::null_mut())
    }

    /// Returns "" on success, else the error text.
    #[no_mangle]
    pub extern "system" fn Java_dev_bramble_app_Core_connect(
        mut env: JNIEnv, _: JClass, dir: JString, server: JString, token: JString, name: JString,
    ) -> jstring {
        let (d, sv, t, n) = (s(&mut env, &dir), s(&mut env, &server), s(&mut env, &token), s(&mut env, &name));
        let r = super::connect(&d, &sv, &t, &n).err().map(|e| format!("{e:#}")).unwrap_or_default();
        out(&mut env, r)
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_bramble_app_Core_send(mut env: JNIEnv, _: JClass, json: JString) -> jstring {
        let j = s(&mut env, &json);
        let r = super::send(&j).err().map(|e| format!("{e:#}")).unwrap_or_default();
        out(&mut env, r)
    }

    /// Returns null on timeout.
    #[no_mangle]
    pub extern "system" fn Java_dev_bramble_app_Core_poll(mut env: JNIEnv, _: JClass, ms: jlong) -> jstring {
        match super::poll(ms.max(0) as u64) {
            Some(v) => out(&mut env, v),
            None => std::ptr::null_mut(),
        }
    }

    /// Local port, or -1.
    #[no_mangle]
    pub extern "system" fn Java_dev_bramble_app_Core_forward(_: JNIEnv, _: JClass, port: jint) -> jint {
        super::forward(port as u16).map(|p| p as jint).unwrap_or(-1)
    }

    #[no_mangle]
    pub extern "system" fn Java_dev_bramble_app_Core_deviceId(mut env: JNIEnv, _: JClass, dir: JString) -> jstring {
        let d = s(&mut env, &dir);
        let r = super::device_id(&d).unwrap_or_default();
        out(&mut env, r)
    }
}

struct AbortOnDrop(tokio::task::JoinHandle<()>);
impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
