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
                    let revoked = async {
                        loop {
                            tokio::time::sleep(std::time::Duration::from_secs(10)).await;
                            if !devices().iter().any(|(d, _)| *d == id) {
                                break;
                            }
                        }
                    };
                    tokio::select! {
                        r = crate::client(hub, events, recv, send) => if let Err(e) = r {
                            eprintln!("quic client ended: {e:#}");
                        },
                        _ = revoked => eprintln!("quic: device {id} unpaired, dropped"),
                    }
                }
                Err(e) => eprintln!("quic: no stream from {id}: {e:#}"),
            }
            conn.close(0u32.into(), b"bye");
        });
    }
    Ok(())
}
