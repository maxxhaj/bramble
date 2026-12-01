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
    std::fs::create_dir_all(dir())?;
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
    std::fs::create_dir_all(dir())?;
    use std::io::Write;
    let mut f = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(dir().join("devices"))?;
    writeln!(f, "{id} {name}")?;
    Ok(())
}

pub fn server_id() -> Result<EndpointId> {
    Ok(load_key("server.key")?.public())
}

pub async fn run(hub: Arc<Hub>, events: broadcast::Sender<ServerMsg>) -> Result<()> {
    let ep = Endpoint::builder(presets::N0)
        .secret_key(load_key("server.key")?)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .context("bind iroh endpoint")?;
    eprintln!("quic: endpoint {}", ep.id());
    while let Some(incoming) = ep.accept().await {
        let (hub, events) = (hub.clone(), events.clone());
        tokio::spawn(async move {
            let conn = match async { incoming.accept()?.await }.await {
                Ok(c) => c,
                Err(e) => return eprintln!("quic: handshake failed: {e:#}"),
            };
            let id = conn.remote_id().to_string();
            if !devices().iter().any(|(d, _)| *d == id) {
                eprintln!("quic: refused unpaired device {id}");
                conn.close(
                    1u32.into(),
                    b"not paired: run `brambled pair <id>` on the VM",
                );
                return;
            }
            eprintln!("quic: device {id} connected");
            match conn.accept_bi().await {
                Ok((send, recv)) => {
                    if let Err(e) = crate::client(hub, events, recv, send).await {
                        eprintln!("quic client ended: {e:#}");
                    }
                }
                Err(e) => eprintln!("quic: no stream from {id}: {e:#}"),
            }
            conn.close(0u32.into(), b"bye");
        });
    }
    Ok(())
}
