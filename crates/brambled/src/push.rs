//! v30 push: Web Push (RFC 8030/8291, aes128gcm) to each device's UnifiedPush
//! endpoint. Works with any distributor (the ntfy app on ntfy.sh, a
//! self-hosted ntfy, ...); the payload is encrypted to the phone's keys so the
//! distributor only sees ciphertext. Config per device in
//! ~/.config/bramble/push.json (BRAMBLE_PUSH overrides the file).

use anyhow::{bail, Context, Result};
use bramble_proto::{InboxItem, InboxKind, PushConfig};
use parking_lot::Mutex;
use ring::{agreement, hkdf, rand::SecureRandom};
use std::collections::HashMap;
use std::path::PathBuf;

fn path() -> PathBuf {
    std::env::var_os("BRAMBLE_PUSH").map(PathBuf::from).unwrap_or_else(|| {
        PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/bramble/push.json")
    })
}

static CFG: Mutex<Option<HashMap<String, PushConfig>>> = Mutex::new(None);

fn with<T>(f: impl FnOnce(&mut HashMap<String, PushConfig>) -> T, save: bool) -> T {
    let mut g = CFG.lock();
    let m = g.get_or_insert_with(|| {
        std::fs::read_to_string(path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    });
    let r = f(m);
    if save {
        if let Some(d) = path().parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = crate::write_private(&path(), serde_json::to_string_pretty(m).unwrap_or_default().as_bytes());
    }
    r
}

pub fn get(device: &str) -> PushConfig {
    with(|m| m.get(device).cloned().unwrap_or_default(), false)
}

pub fn set(device: &str, c: PushConfig) -> Result<PushConfig> {
    if c.endpoint.is_empty() {
        with(|m| m.remove(device), true);
        crate::audit::log_by(device, "push", "off");
        return Ok(PushConfig::default());
    }
    if !c.endpoint.starts_with("https://") && !c.endpoint.starts_with("http://") {
        bail!("endpoint must be an http(s) URL");
    }
    let k = b64(&c.p256dh).context("p256dh")?;
    let a = b64(&c.auth).context("auth")?;
    if k.len() != 65 || k[0] != 4 || a.len() != 16 {
        bail!("p256dh must be a 65-byte P-256 point and auth 16 bytes");
    }
    if c.quiet_from > 23 || c.quiet_to > 23 {
        bail!("quiet hours are 0..=23");
    }
    with(|m| m.insert(device.to_string(), c.clone()), true);
    crate::audit::log_by(device, "push", &format!("on → {}", host(&c.endpoint)));
    Ok(c)
}

pub fn forget(device: &str) {
    with(|m| m.remove(device), true);
}

fn host(u: &str) -> &str {
    u.split("://").nth(1).unwrap_or(u).split('/').next().unwrap_or("")
}

fn b64(s: &str) -> Result<Vec<u8>> {
    use base64::Engine;
    let s = s.trim().trim_end_matches('=');
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(s.replace('+', "-").replace('/', "_"))?)
}

struct Len(usize);
impl hkdf::KeyType for Len {
    fn len(&self) -> usize {
        self.0
    }
}

fn expand(prk: &hkdf::Prk, info: &[u8], n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n];
    prk.expand(&[info], Len(n)).expect("hkdf len").fill(&mut out).expect("hkdf fill");
    out
}

/// RFC 8291 aes128gcm body for one record.
pub fn encrypt(ua_public: &[u8], auth: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    let rng = ring::rand::SystemRandom::new();
    let eph = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).map_err(|_| anyhow::anyhow!("keygen"))?;
    let as_public = eph.compute_public_key().map_err(|_| anyhow::anyhow!("pubkey"))?.as_ref().to_vec();
    let mut salt = [0u8; 16];
    rng.fill(&mut salt).map_err(|_| anyhow::anyhow!("rng"))?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, ua_public);
    let ecdh = agreement::agree_ephemeral(eph, &peer, |s| s.to_vec()).map_err(|_| anyhow::anyhow!("bad p256dh"))?;
    seal(&ecdh, ua_public, &as_public, auth, &salt, plain)
}

fn keys(ecdh: &[u8], ua_public: &[u8], as_public: &[u8], auth: &[u8], salt: &[u8]) -> (Vec<u8>, Vec<u8>) {
    let prk_key = hkdf::Salt::new(hkdf::HKDF_SHA256, auth).extract(ecdh);
    let mut info = b"WebPush: info\0".to_vec();
    info.extend_from_slice(ua_public);
    info.extend_from_slice(as_public);
    let ikm = expand(&prk_key, &info, 32);
    let prk = hkdf::Salt::new(hkdf::HKDF_SHA256, salt).extract(&ikm);
    (expand(&prk, b"Content-Encoding: aes128gcm\0", 16), expand(&prk, b"Content-Encoding: nonce\0", 12))
}

fn seal(ecdh: &[u8], ua_public: &[u8], as_public: &[u8], auth: &[u8], salt: &[u8], plain: &[u8]) -> Result<Vec<u8>> {
    use ring::aead;
    let (cek, nonce) = keys(ecdh, ua_public, as_public, auth, salt);
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).map_err(|_| anyhow::anyhow!("cek"))?);
    let mut buf = plain.to_vec();
    buf.push(2); // last-record delimiter
    let n = aead::Nonce::try_assume_unique_for_key(&nonce).map_err(|_| anyhow::anyhow!("nonce"))?;
    key.seal_in_place_append_tag(n, aead::Aad::empty(), &mut buf).map_err(|_| anyhow::anyhow!("seal"))?;
    let mut out = salt.to_vec();
    out.extend_from_slice(&4096u32.to_be_bytes());
    out.push(as_public.len() as u8);
    out.extend_from_slice(as_public);
    out.extend_from_slice(&buf);
    Ok(out)
}

fn wanted(c: &PushConfig, kind: InboxKind, now_utc: i64) -> bool {
    let kinds: &[InboxKind] = if c.kinds.is_empty() { &[InboxKind::NeedsYou, InboxKind::Limit, InboxKind::Failed] } else { &c.kinds };
    if !kinds.contains(&kind) {
        return false;
    }
    if c.quiet_from != c.quiet_to {
        let h = ((now_utc + c.tz_min as i64 * 60).rem_euclid(86400) / 3600) as u8;
        let quiet = if c.quiet_from < c.quiet_to { h >= c.quiet_from && h < c.quiet_to } else { h >= c.quiet_from || h < c.quiet_to };
        // a waiting agent still gets through quiet hours: it blocks work
        if quiet && kind != InboxKind::NeedsYou {
            return false;
        }
    }
    true
}

static CLIENT: std::sync::OnceLock<reqwest::Client> = std::sync::OnceLock::new();

async fn post(c: &PushConfig, item: &InboxItem) -> Result<u16> {
    let mut it = item.clone();
    // Web Push caps the record at 4 KB: trim the screen tail first
    loop {
        let j = serde_json::to_vec(&it)?;
        if j.len() <= 3800 || it.body.is_empty() {
            break;
        }
        let cut = it.body.len().saturating_sub(j.len() - 3700);
        let mut i = it.body.len() - cut.min(it.body.len());
        while !it.body.is_char_boundary(i) {
            i += 1;
        }
        it.body = it.body[i..].to_string();
    }
    let body = encrypt(&b64(&c.p256dh)?, &b64(&c.auth)?, &serde_json::to_vec(&it)?)?;
    let cl = CLIENT.get_or_init(|| {
        let _ = rustls::crypto::ring::default_provider().install_default();
        reqwest::Client::builder().timeout(std::time::Duration::from_secs(15)).build().expect("client")
    });
    let urgency = if item.kind == InboxKind::NeedsYou { "high" } else { "normal" };
    let r = cl
        .post(&c.endpoint)
        .header("Content-Encoding", "aes128gcm")
        .header("Content-Type", "application/octet-stream")
        .header("TTL", "86400")
        .header("Urgency", urgency)
        .body(body)
        .send()
        .await?;
    Ok(r.status().as_u16())
}

/// Anti-spam gate. NeedsYou: once per session per 10 min. Limit: once per
/// session per 2 h. Done/Info: at most one push per 30 min overall; the ones
/// held back are counted into the next one ("+3 more finished").
struct Gate {
    last: HashMap<(String, bool), i64>,
    done_at: i64,
    held: u32,
}

fn gate() -> &'static parking_lot::Mutex<Gate> {
    static G: std::sync::OnceLock<parking_lot::Mutex<Gate>> = std::sync::OnceLock::new();
    G.get_or_init(|| parking_lot::Mutex::new(Gate { last: HashMap::new(), done_at: 0, held: 0 }))
}

const NEEDS_GAP: i64 = 600;
const LIMIT_GAP: i64 = 7200;
const DONE_GAP: i64 = 1800;

/// Returns the item to send (maybe retitled), or None to stay quiet.
fn throttle(g: &mut Gate, item: &InboxItem, now: i64) -> Option<InboxItem> {
    let who = item.tmux.clone().unwrap_or_else(|| item.title.clone());
    match item.kind {
        InboxKind::NeedsYou | InboxKind::Limit => {
            let gap = if item.kind == InboxKind::NeedsYou { NEEDS_GAP } else { LIMIT_GAP };
            let k = (who, item.kind == InboxKind::NeedsYou);
            if g.last.get(&k).is_some_and(|t| now - t < gap) {
                return None;
            }
            g.last.insert(k, now);
            Some(item.clone())
        }
        InboxKind::Done | InboxKind::Info => {
            if now - g.done_at < DONE_GAP {
                g.held += 1;
                return None;
            }
            g.done_at = now;
            let mut it = item.clone();
            if g.held > 0 {
                it.title = format!("{} (+{} more finished)", it.title, g.held);
                g.held = 0;
            }
            Some(it)
        }
        _ => Some(item.clone()),
    }
}

/// Push a new inbox item to every device that wants it. Never blocks.
pub fn notify(item: &InboxItem) {
    if !with(|m| m.values().any(|c| wanted(c, item.kind, crate::usage::now())), false) {
        return;
    }
    let Some(item) = throttle(&mut gate().lock(), item, crate::usage::now()) else { return };
    let item = &item;
    let targets: Vec<(String, PushConfig)> =
        with(|m| m.iter().filter(|(_, c)| wanted(c, item.kind, crate::usage::now())).map(|(d, c)| (d.clone(), c.clone())).collect(), false);
    if targets.is_empty() {
        return;
    }
    let Ok(rt) = tokio::runtime::Handle::try_current() else { return };
    let item = item.clone();
    rt.spawn(async move {
        for (dev, c) in targets {
            match post(&c, &item).await {
                // 404/410: the distributor dropped this registration
                Ok(404 | 410) => {
                    eprintln!("push: {} gone, removing", host(&c.endpoint));
                    forget(&dev);
                }
                Ok(s) if s >= 300 => eprintln!("push: {} -> {s}", host(&c.endpoint)),
                Ok(_) => {}
                Err(e) => eprintln!("push: {}: {e:#}", host(&c.endpoint)),
            }
        }
    });
}

pub async fn test(device: &str) -> (bool, String) {
    let c = get(device);
    if c.endpoint.is_empty() {
        return (false, "push is off for this device".into());
    }
    let item = InboxItem {
        id: 0,
        ts: crate::usage::now(),
        kind: InboxKind::Info,
        title: "bramble push works".into(),
        body: "test from your server".into(),
        tmux: None,
        cwd: String::new(),
        options: vec![],
    };
    match post(&c, &item).await {
        Ok(s) if s < 300 => (true, format!("{} accepted ({s})", host(&c.endpoint))),
        Ok(s) => (false, format!("{} answered {s}", host(&c.endpoint))),
        Err(e) => (false, format!("{e:#}")),
    }
}

#[cfg(test)]
mod t {
    use super::*;
    use ring::aead;

    #[test]
    fn rfc8291_roundtrip() {
        // the phone side: its own key pair + auth secret
        let rng = ring::rand::SystemRandom::new();
        let ua = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).unwrap();
        let ua_pub = ua.compute_public_key().unwrap().as_ref().to_vec();
        let auth = [7u8; 16];
        let msg = br#"{"title":"Claude needs you"}"#;
        let body = encrypt(&ua_pub, &auth, msg).unwrap();
        // parse the aes128gcm header and decrypt like a UnifiedPush connector
        let salt = &body[..16];
        assert_eq!(u32::from_be_bytes(body[16..20].try_into().unwrap()), 4096);
        let idlen = body[20] as usize;
        let as_pub = &body[21..21 + idlen];
        let ct = &body[21 + idlen..];
        let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, as_pub);
        let ecdh = agreement::agree_ephemeral(ua, &peer, |s| s.to_vec()).unwrap();
        let (cek, nonce) = keys(&ecdh, &ua_pub, as_pub, &auth, salt);
        let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &cek).unwrap());
        let mut buf = ct.to_vec();
        let p = key.open_in_place(aead::Nonce::try_assume_unique_for_key(&nonce).unwrap(), aead::Aad::empty(), &mut buf).unwrap();
        assert_eq!(p.last(), Some(&2));
        assert_eq!(&p[..p.len() - 1], msg);
    }

    #[test]
    fn throttles() {
        let mut g = Gate { last: HashMap::new(), done_at: 0, held: 0 };
        let it = |k, s: &str| InboxItem { id: 1, ts: 0, kind: k, title: format!("t {s}"), body: String::new(), tmux: Some(s.into()), cwd: String::new(), options: vec![] };
        assert!(throttle(&mut g, &it(InboxKind::NeedsYou, "a"), 1000).is_some());
        assert!(throttle(&mut g, &it(InboxKind::NeedsYou, "a"), 1100).is_none());
        assert!(throttle(&mut g, &it(InboxKind::NeedsYou, "b"), 1100).is_some());
        assert!(throttle(&mut g, &it(InboxKind::NeedsYou, "a"), 1700).is_some());
        assert!(throttle(&mut g, &it(InboxKind::Done, "a"), 10000).is_some());
        assert!(throttle(&mut g, &it(InboxKind::Done, "b"), 10100).is_none());
        assert!(throttle(&mut g, &it(InboxKind::Done, "c"), 10200).is_none());
        let n = throttle(&mut g, &it(InboxKind::Done, "d"), 12000).unwrap();
        assert_eq!(n.title, "t d (+2 more finished)");
    }

    #[test]
    fn quiet_hours() {
        let c = PushConfig { endpoint: "https://x".into(), quiet_from: 22, quiet_to: 7, tz_min: 330, ..Default::default() };
        // 18:00 UTC = 23:30 IST: quiet
        let t = 18 * 3600;
        assert!(!wanted(&c, InboxKind::Failed, t));
        assert!(wanted(&c, InboxKind::NeedsYou, t), "waiting agents get through");
        assert!(!wanted(&c, InboxKind::Done, 6 * 3600), "Done not opted in");
        assert!(wanted(&c, InboxKind::Limit, 6 * 3600));
    }
}
