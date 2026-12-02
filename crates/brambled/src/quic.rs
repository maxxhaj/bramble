//! Always-connected transport: iroh QUIC next to the unix socket / ssh bridge.
//! Clients dial this server's endpoint id (not an IP). QUIC migration keeps a
//! session alive across wifi <-> hotspot switches; when there is no direct
//! path it goes through n0's relays, which only see encrypted packets.
//! Only device ids listed in ~/.config/bramble/devices are served (pair once
//! over ssh with `brambled pair <id> [name]`).

use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use iroh::{endpoint::presets, Endpoint, EndpointId, SecretKey};
use tokio::sync::broadcast;

use bramble_proto::{ServerMsg, ALPN};

use crate::Hub;

fn dir() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/bramble")
}

/// Load a 32-byte secret key, creating it (0600) the first time.
pub fn load_key(name: &str) -> Result<SecretKey> {
    let p = dir().join(name);
    if let Ok(b) = std::fs::read(&p) {
        let b: [u8; 32] = b.as_slice().try_into().context("bad key file")?;
        return Ok(SecretKey::from_bytes(&b));
    }
    crate::private_dir(&dir())?;
    let k = SecretKey::generate();
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&p)?
        .write_all(&k.to_bytes())?;
    Ok(k)
}

/// Paired devices: one `<endpoint-id> [name]` per line, `#` comments allowed.
pub fn devices() -> Vec<(String, String)> {
    std::fs::read_to_string(dir().join("devices"))
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .map(|l| {
            let mut it = l.splitn(2, char::is_whitespace);
            (
                it.next().unwrap_or("").to_string(),
                it.next().unwrap_or("").trim().to_string(),
            )
        })
        .collect()
}

pub fn pair(id: &str, name: &str) -> Result<()> {
    let _: EndpointId = id.parse().context("not an endpoint id")?;
    if devices().iter().any(|(d, _)| d == id) {
        return Ok(());
    }
    // One line per device: no control characters may sneak in via the name.
    let name: String = name.chars().filter(|c| !c.is_control()).take(64).collect();
    let mut all = devices();
    all.push((id.to_string(), name));
    save_devices(&all)
}

/// Remove a device; its next connection is refused (live ones too, within 10 s).
pub fn unpair(id_or_name: &str) -> Result<usize> {
    let all = devices();
    let keep: Vec<_> = all
        .iter()
        .filter(|(d, n)| d != id_or_name && n != id_or_name)
        .cloned()
        .collect();
    let removed = all.len() - keep.len();
    save_devices(&keep)?;
    Ok(removed)
}

fn save_devices(all: &[(String, String)]) -> Result<()> {
    crate::private_dir(&dir())?;
    let body: String = all.iter().map(|(d, n)| format!("{d} {n}\n")).collect();
    crate::write_private(&dir().join("devices"), body.as_bytes())
}

// ---- v29: roles, last seen, live connections -------------------------------

#[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
struct Meta {
    #[serde(default)]
    view_only: bool,
    #[serde(default)]
    paired: i64,
    #[serde(default)]
    last_seen: i64,
}

static META: parking_lot::Mutex<Option<std::collections::HashMap<String, Meta>>> = parking_lot::Mutex::new(None);
/// endpoint id -> live connections (for online + path)
static LIVE: parking_lot::Mutex<Vec<(String, iroh::endpoint::Connection)>> = parking_lot::Mutex::new(Vec::new());

fn with_meta<T>(f: impl FnOnce(&mut std::collections::HashMap<String, Meta>) -> T, save: bool) -> T {
    let mut g = META.lock();
    let m = g.get_or_insert_with(|| {
        std::fs::read_to_string(dir().join("devices.meta")).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    });
    let r = f(m);
    if save {
        if let Ok(b) = serde_json::to_vec_pretty(&*m) {
            let _ = crate::write_private(&dir().join("devices.meta"), &b);
        }
    }
    r
}

pub fn is_view_only(id: &str) -> bool {
    with_meta(|m| m.get(id).is_some_and(|x| x.view_only), false)
}

fn touch(id: &str, new_pair: bool) {
    let t = now() as i64;
    with_meta(
        |m| {
            let e = m.entry(id.to_string()).or_default();
            if new_pair || e.paired == 0 {
                e.paired = t;
            }
            e.last_seen = t;
        },
        true,
    );
}

pub fn name_of(id: &str) -> String {
    devices().into_iter().find(|(d, _)| d == id).map(|(_, n)| if n.is_empty() { id[..8.min(id.len())].to_string() } else { n }).unwrap_or_else(|| id.to_string())
}

pub fn list_devices(me: &str) -> Vec<bramble_proto::Device> {
    let live: Vec<(String, String)> = LIVE.lock().iter().map(|(i, c)| (i.clone(), path_desc(c))).collect();
    devices()
        .into_iter()
        .map(|(id, name)| {
            let m = with_meta(|m| m.get(&id).cloned().unwrap_or_default(), false);
            let path = live.iter().find(|(i, _)| *i == id).map(|(_, p)| p.split(' ').next().unwrap_or("").to_string()).unwrap_or_default();
            bramble_proto::Device {
                me: id == me,
                online: !path.is_empty(),
                role: if m.view_only { bramble_proto::DeviceRole::ViewOnly } else { bramble_proto::DeviceRole::Full },
                paired: m.paired,
                last_seen: if path.is_empty() { m.last_seen } else { now() as i64 },
                id,
                name,
                path,
            }
        })
        .collect()
}

pub fn set_role(id: &str, role: bramble_proto::DeviceRole) -> Result<()> {
    if !devices().iter().any(|(d, _)| d == id) {
        anyhow::bail!("no such device");
    }
    with_meta(|m| m.entry(id.to_string()).or_default().view_only = role == bramble_proto::DeviceRole::ViewOnly, true);
    Ok(())
}

/// Revoke: unpair and drop its live connections now.
pub fn revoke(id: &str) -> Result<usize> {
    let n = unpair(id)?;
    with_meta(|m| m.remove(id), true);
    crate::push::forget(id);
    for (i, c) in LIVE.lock().iter() {
        if i == id {
            c.close(3u32.into(), b"revoked");
        }
    }
    Ok(n)
}

/// Handshake rate limit: at most 20 new connections a minute per source IP.
fn allow_handshake(ip: std::net::IpAddr) -> bool {
    static HITS: parking_lot::Mutex<Vec<(std::net::IpAddr, std::time::Instant)>> = parking_lot::Mutex::new(Vec::new());
    let mut h = HITS.lock();
    let now = std::time::Instant::now();
    h.retain(|(_, t)| now.duration_since(*t).as_secs() < 60);
    if h.iter().filter(|(i, _)| *i == ip).count() >= 20 {
        return false;
    }
    h.push((ip, now));
    true
}

/// A one-time pairing token, valid 10 minutes, for `brambled pair-qr`.
pub fn new_token() -> Result<String> {
    let mut b = [0u8; 16];
    use std::io::Read;
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    let t: String = b.iter().map(|x| format!("{x:02x}")).collect();
    let mut all = tokens();
    all.push((t.clone(), now() + 600));
    save_tokens(&all)?;
    Ok(t)
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn tokens() -> Vec<(String, u64)> {
    let t = now();
    std::fs::read_to_string(dir().join("pair-tokens"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let (a, b) = l.split_once(' ')?;
            Some((a.to_string(), b.parse().ok()?))
        })
        .filter(|(_, exp)| *exp > t)
        .collect()
}

fn save_tokens(all: &[(String, u64)]) -> Result<()> {
    crate::private_dir(&dir())?;
    let body: String = all.iter().map(|(a, b)| format!("{a} {b}\n")).collect();
    crate::write_private(&dir().join("pair-tokens"), body.as_bytes())
}

/// Constant-time compare, so a token can't be guessed byte by byte.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Spend a token: true (and it is gone) when it was valid.
pub fn redeem(token: &str) -> bool {
    let all = tokens();
    let hit = all.iter().any(|(t, _)| same(t, token));
    if hit {
        let rest: Vec<_> = all.into_iter().filter(|(t, _)| !same(t, token)).collect();
        let _ = save_tokens(&rest);
    }
    hit
}

pub fn server_id() -> Result<EndpointId> {
    Ok(load_key("server.key")?.public())
}

pub async fn run(hub: Arc<Hub>, events: broadcast::Sender<ServerMsg>) -> Result<()> {
    // A fixed UDP port, so it can sit inside the range the VM's iptables already allows
    // (a random port lands behind REJECT and every client falls back to a far relay).
    // 60010 is the top of the mosh range (60001-60010), mosh takes the lowest free one.
    let port: u16 = std::env::var("BRAMBLE_QUIC_PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(60010);
    // Our own relay (ADR 049 in herd-vm): when UDP is blocked, clients hop to the VM over
    // TCP instead of n0's Frankfurt relay (~300 ms each way from India).
    let relay = match std::env::var("BRAMBLE_RELAY_URL") {
        Ok(u) if !u.is_empty() => Some(start_relay(&u).await?),
        _ => None,
    };
    let mut b = Endpoint::builder(presets::N0);
    if let Some(u) = &relay {
        // ours first; n0's stay as a fallback home if ours ever fails
        let map = iroh::RelayMap::from(u.clone());
        map.extend(&iroh::defaults::prod::default_relay_map());
        b = b.relay_mode(iroh::RelayMode::Custom(map));
        let _ = RELAY.set(u.to_string());
    }
    let ep = b
        .secret_key(load_key("server.key")?)
        .alpns(vec![ALPN.to_vec(), bramble_proto::ALPN_FWD.to_vec()])
        .clear_ip_transports()
        .bind_addr(format!("0.0.0.0:{port}").as_str())
        .context("v4 addr")?
        .bind_addr(format!("[::]:{port}").as_str())
        .context("v6 addr")?
        .bind()
        .await
        .context("bind iroh endpoint")?;
    eprintln!("quic: endpoint {}", ep.id());
    eprintln!("quic: listening on udp/{port}, sockets {:?}", ep.bound_sockets());
    {
        let ep = ep.clone();
        tokio::spawn(async move {
            // the direct addresses iroh found (tailscale0's 100.x should be among them)
            tokio::time::sleep(std::time::Duration::from_secs(5)).await;
            let ips: Vec<_> = ep.addr().ip_addrs().cloned().collect();
            eprintln!("quic: direct addrs {ips:?}, home relay {:?}", ep.addr().relay_urls().collect::<Vec<_>>());
            let _ = ADDRS.set(ips.iter().filter(|a| !a.ip().is_loopback()).map(|a| a.to_string()).collect());
        });
    }
    while let Some(incoming) = ep.accept().await {
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            let from = format!("{:?}", incoming.remote_addr());
            if let iroh::endpoint::IncomingAddr::Ip(a) = incoming.remote_addr() {
                if !allow_handshake(a.ip()) {
                    eprintln!("quic: rate limited {a}");
                    incoming.refuse();
                    return;
                }
            }
            let conn = match async { incoming.accept()?.await }.await {
                Ok(c) => c,
                Err(e) => return eprintln!("quic: handshake failed from {from}: {e:#}"),
            };
            let id = conn.remote_id().to_string();
            watch_path(conn.clone(), id[..8].to_string());
            if conn.alpn() == bramble_proto::ALPN_FWD {
                return forward(conn, id).await;
            }
            let paired = devices().iter().any(|(d, _)| *d == id);
            match conn.accept_bi().await {
                Ok((send, mut recv)) => {
                    if !paired {
                        // The only thing an unpaired device may send: Pair{token}.
                        let first = tokio::time::timeout(
                            std::time::Duration::from_secs(10),
                            bramble_proto::read_msg::<_, bramble_proto::ClientMsg>(&mut recv),
                        )
                        .await;
                        let ok = match first {
                            Ok(Ok(Some(bramble_proto::ClientMsg::Pair { token, name }))) => {
                                redeem(&token) && pair(&id, &name).is_ok()
                            }
                            _ => false,
                        };
                        if !ok {
                            eprintln!("quic: refused unpaired device {id}");
                            conn.close(1u32.into(), b"not paired: scan `brambled pair-qr` or run `brambled pair <id>` on the VM");
                            return;
                        }
                        eprintln!("quic: device {id} paired by token");
                        crate::audit::log_by(&name_of(&id), "pair", "paired by token");
                        touch(&id, true);
                    }
                    touch(&id, false);
                    LIVE.lock().push((id.clone(), conn.clone()));
                    eprintln!("quic: device {id} connected");
                    let revoked = async {
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                            if !devices().iter().any(|(d, _)| *d == id) {
                                break;
                            }
                        }
                    };
                    tokio::select! {
                        r = crate::client(hub, events, recv, send, Some(id.clone())) => if let Err(e) = r {
                            eprintln!("quic client ended: {e:#}");
                        },
                        _ = revoked => eprintln!("quic: device {id} unpaired, dropped"),
                    }
                }
                Err(e) => eprintln!("quic: no stream from {id}: {e:#}"),
            }
            LIVE.lock().retain(|(_, c)| c.stable_id() != conn.stable_id());
            touch(&id, false);
            conn.close(0u32.into(), b"bye");
        });
    }
    Ok(())
}

/// Port tunnel: each bi stream is one TCP connection to a VM loopback port.
async fn forward(conn: iroh::endpoint::Connection, id: String) {
    if !devices().iter().any(|(d, _)| *d == id) {
        conn.close(1u32.into(), b"not paired");
        return;
    }
    while let Ok((mut send, mut recv)) = conn.accept_bi().await {
        tokio::spawn(async move {
            let mut p = [0u8; 2];
            if recv.read_exact(&mut p).await.is_err() {
                return;
            }
            let port = u16::from_be_bytes(p);
            let Ok(tcp) = tokio::net::TcpStream::connect(("127.0.0.1", port)).await else {
                let _ = send.reset(2u32.into());
                return;
            };
            let (mut tr, mut tw) = tcp.into_split();
            let up = async {
                let _ = tokio::io::copy(&mut recv, &mut tw).await;
                let _ = tokio::io::AsyncWriteExt::shutdown(&mut tw).await;
            };
            let down = async {
                let _ = tokio::io::copy(&mut tr, &mut send).await;
                let _ = send.finish();
            };
            tokio::join!(up, down);
        });
    }
}

/// "direct 1.2.3.4:5 41ms" / "relay https://… 290ms" for the path carrying data now.
pub fn path_desc(conn: &iroh::endpoint::Connection) -> String {
    for p in conn.paths().iter() {
        if p.is_selected() {
            let rtt = p.rtt().as_millis();
            return match p.remote_addr() {
                iroh::TransportAddr::Ip(a) => format!("direct {a} {rtt}ms"),
                iroh::TransportAddr::Relay(u) => format!("relay {u} {rtt}ms"),
                a => format!("{a:?} {rtt}ms"),
            };
        }
    }
    "none".into()
}

/// Log every change of route (relay → direct and back) for one connection.
fn watch_path(conn: iroh::endpoint::Connection, who: String) {
    tokio::spawn(async move {
        let mut last = String::new();
        while conn.close_reason().is_none() {
            let d = path_desc(&conn);
            let kind = d.split(' ').next().unwrap_or("").to_string();
            if kind != last {
                eprintln!("quic: {who} path {d}");
                last = kind;
            }
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        }
    });
}

/// This endpoint's direct addresses, for clients to dial without discovery.
/// Plus our relay's URL (starts with http), so clients can use it as their home relay.
pub fn direct_addrs() -> Vec<String> {
    let mut v = ADDRS.get().cloned().unwrap_or_default();
    v.extend(RELAY.get().cloned());
    v
}
static RELAY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static ADDRS: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Who may use our relay: this server, paired devices, and anyone while a pair link is live
/// (a new phone on a UDP-blocked network has to reach us to pair at all).
#[derive(Debug)]
struct RelayAccess(EndpointId);

impl iroh_relay::server::AccessControl for RelayAccess {
    async fn on_connect(&self, req: &iroh_relay::server::ClientRequest) -> iroh_relay::server::Access {
        let id = req.endpoint_id();
        let ok = id == self.0
            || devices().iter().any(|(d, _)| *d == id.to_string())
            || tokens().iter().any(|(_, exp)| *exp > now());
        if ok {
            iroh_relay::server::Access::Allow
        } else {
            eprintln!("relay: denied {}", id.fmt_short());
            iroh_relay::server::Access::Deny { reason: Some("not paired with this bramble".into()) }
        }
    }
}

/// Serve the iroh relay protocol on BRAMBLE_RELAY_BIND (default 0.0.0.0:8443), plain http:
/// what crosses it is already end-to-end QUIC between client and server.
async fn start_relay(url: &str) -> Result<iroh::RelayUrl> {
    let url: iroh::RelayUrl = url.parse().context("BRAMBLE_RELAY_URL")?;
    let bind: std::net::SocketAddr = std::env::var("BRAMBLE_RELAY_BIND")
        .unwrap_or_else(|_| "0.0.0.0:8443".into())
        .parse()
        .context("BRAMBLE_RELAY_BIND")?;
    let mut rc = iroh_relay::server::RelayConfig::new(bind);
    rc.access = Arc::new(RelayAccess(server_id()?));
    let mut cfg = iroh_relay::server::ServerConfig::default();
    cfg.relay = Some(rc);
    let srv = iroh_relay::server::Server::spawn(cfg).await.context("start relay")?;
    eprintln!("relay: serving {url} on tcp/{bind}");
    // keep it alive for the life of the process
    Box::leak(Box::new(srv));
    Ok(url)
}
