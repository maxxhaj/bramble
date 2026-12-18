//! `bramble-drive serve`: the same tools as a claude.ai **custom connector** (MCP over HTTP, OAuth 2.1 + PKCE).
//!
//! Listens on 127.0.0.1 only; Tailscale Funnel puts it on the internet (ADR 051). Signing in a Claude app is an
//! allow card on Minhaj's phone and Mac: nobody gets a token without his tap. Shell `run` is off in this mode.
//!
//!   bramble-drive serve --base https://bramble.tail6a01d4.ts.net:8443 [--listen 127.0.0.1:8792]
//!   revoke every app: rm ~/.local/state/bramble/connector.json && systemctl --user restart bramble-connector

use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use bramble_proto::CardBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::{Bytes, Incoming};
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::sync::Mutex;

const ACCESS_TTL: u64 = 24 * 3600;
const REFRESH_TTL: u64 = 60 * 24 * 3600;
/// Where claude.ai / Claude apps send the browser back after sign-in.
const REDIRECTS: [&str; 2] = ["https://claude.ai/api/mcp/auth_callback", "https://claude.com/api/mcp/auth_callback"];
/// Gemini custom MCP callback: production host only, `/r/` or `/a/` + `user_bound_custom-mcp-<hex>`, nothing else.
const GEMINI: &str = "https://oauth-redirect.googleusercontent.com/";

fn redirect_ok(u: &str) -> bool {
    if REDIRECTS.contains(&u) {
        return true;
    }
    let Some(rest) = u.strip_prefix(GEMINI) else { return false };
    let Some(id) = rest.strip_prefix("r/user_bound_custom-mcp-").or_else(|| rest.strip_prefix("a/user_bound_custom-mcp-")) else { return false };
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_hexdigit())
}
/// Most open connections at once (Funnel is the public internet).
const MAX_CONNS: usize = 64;

#[derive(Serialize, Deserialize, Clone)]
struct Client {
    name: String,
    redirects: Vec<String>,
}
#[derive(Serialize, Deserialize, Clone)]
struct Tok {
    client: String,
    refresh: bool,
    exp: u64,
}
#[derive(Serialize, Deserialize, Default)]
struct Saved {
    clients: HashMap<String, Client>,
    /// sha256(token) -> token info; the tokens themselves are never stored.
    tokens: HashMap<String, Tok>,
}
#[derive(Clone, PartialEq)]
enum Status {
    Pending,
    Allowed,
    Denied(String),
}
struct Req {
    client: String,
    redirect: String,
    challenge: String,
    state: String,
    status: Status,
    at: u64,
    /// shown in the browser; Minhaj types it into the card. A sign-in someone else started can't match it.
    pair: String,
}
struct Code {
    client: String,
    redirect: String,
    challenge: String,
    exp: u64,
}
struct St {
    base: String,
    saved: Saved,
    reqs: HashMap<String, Req>,
    codes: HashMap<String, Code>,
    /// sign-in cards asked in the last hour (anyone on the internet can start one; don't let them spam the phone)
    asked: Vec<u64>,
}
type Shared = Arc<Mutex<St>>;

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}
fn random() -> String {
    let mut b = [0u8; 32];
    getrandom::getrandom(&mut b).expect("getrandom");
    URL_SAFE_NO_PAD.encode(b)
}
fn hash(s: &str) -> String {
    URL_SAFE_NO_PAD.encode(Sha256::digest(s.as_bytes()))
}
fn file() -> std::path::PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/".into());
    std::path::Path::new(&home).join(".local/state/bramble/connector.json")
}
fn load() -> Saved {
    std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}
fn save(s: &Saved) {
    let p = file();
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let tmp = p.with_extension("tmp");
    if std::fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()).is_ok() {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
        let _ = std::fs::rename(&tmp, &p);
    }
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                    out.push(v);
                    i += 2;
                } else {
                    out.push(b'%');
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}
fn form(s: &str) -> HashMap<String, String> {
    s.split('&').filter_map(|kv| kv.split_once('=')).map(|(k, v)| (decode(k), decode(v))).collect()
}
fn encode(s: &str) -> String {
    s.bytes()
        .map(|c| match c {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (c as char).to_string(),
            _ => format!("%{c:02X}"),
        })
        .collect()
}
fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

type Resp = Response<Full<Bytes>>;
fn resp(code: StatusCode, ctype: &str, body: impl Into<Bytes>) -> Resp {
    Response::builder()
        .status(code)
        .header("content-type", ctype)
        .header("cache-control", "no-store")
        .header("x-frame-options", "DENY")
        .header("content-security-policy", "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'")
        .header("x-content-type-options", "nosniff")
        .header("referrer-policy", "no-referrer")
        .body(Full::new(body.into())).unwrap()
}
fn js(code: StatusCode, v: Value) -> Resp {
    resp(code, "application/json", v.to_string())
}
fn oauth_err(e: &str, d: &str) -> Resp {
    js(StatusCode::BAD_REQUEST, json!({"error": e, "error_description": d}))
}
fn page(title: &str, text: &str, refresh: Option<&str>) -> Resp {
    page_code(title, text, refresh, "")
}
fn page_code(title: &str, text: &str, refresh: Option<&str>, code: &str) -> Resp {
    let big = if code.is_empty() { String::new() } else { format!(r#"<p style="font:600 40px ui-monospace,monospace;letter-spacing:.2em;margin:.6em 0">{}</p>"#, esc(code)) };
    let meta = refresh.map(|u| format!(r#"<meta http-equiv="refresh" content="3;url={}">"#, esc(u))).unwrap_or_default();
    resp(
        StatusCode::OK,
        "text/html; charset=utf-8",
        format!(
            r#"<!doctype html><meta charset=utf-8><meta name=viewport content="width=device-width,initial-scale=1"><link rel=icon href=/icon.png>{meta}<title>bramble</title>
<body style="font:17px/1.5 system-ui;max-width:30em;margin:18vh auto;padding:0 1.2em;background:#f6f3ec;color:#1f2420">
<h2 style="font-weight:600">{}</h2>{big}<p>{}</p></body>"#,
            esc(title),
            esc(text)
        ),
    )
}

pub async fn serve(listen: String, base: String) -> Result<()> {
    let base = base.trim_end_matches('/').to_string();
    let st: Shared = Arc::new(Mutex::new(St { base, saved: load(), reqs: HashMap::new(), codes: HashMap::new(), asked: vec![] }));
    let l = tokio::net::TcpListener::bind(&listen).await.with_context(|| format!("bind {listen}"))?;
    eprintln!("bramble connector on {listen}");
    let slots = Arc::new(tokio::sync::Semaphore::new(MAX_CONNS));
    loop {
        let (sock, _) = l.accept().await?;
        let Ok(permit) = slots.clone().try_acquire_owned() else { continue }; // full: drop it
        let st = st.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let svc = hyper::service::service_fn(move |r| {
                let st = st.clone();
                async move {
                    let (m, p, ua) = (r.method().clone(), r.uri().path().to_string(), r.headers().get("user-agent").and_then(|h| h.to_str().ok()).unwrap_or("").chars().take(40).collect::<String>());
                    let out = route(st, r).await;
                    eprintln!("{m} {p} -> {} [{ua}]", out.status().as_u16());
                    Ok::<_, Infallible>(out)
                }
            });
            let conn = hyper::server::conn::http1::Builder::new()
                .timer(hyper_util::rt::TokioTimer::new())
                .header_read_timeout(Duration::from_secs(10))
                .max_buf_size(64 << 10)
                .serve_connection(TokioIo::new(sock), svc);
            // a whole request/response may take a while (wait_lead ≤ 4 min), never forever
            let _ = tokio::time::timeout(Duration::from_secs(300), conn).await;
        });
    }
}

async fn body(r: Request<Incoming>, max: usize) -> Option<String> {
    let b = Limited::new(r.into_body(), max).collect().await.ok()?.to_bytes();
    String::from_utf8(b.to_vec()).ok()
}

async fn route(st: Shared, r: Request<Incoming>) -> Resp {
    let path = r.uri().path().to_string();
    let query = form(r.uri().query().unwrap_or(""));
    let base = st.lock().await.base.clone();
    match (r.method().clone(), path.as_str()) {
        (Method::GET, p) if p.starts_with("/.well-known/oauth-protected-resource") => {
            js(StatusCode::OK, json!({"resource": format!("{base}/mcp"), "authorization_servers": [base], "bearer_methods_supported": ["header"]}))
        }
        (Method::GET, "/.well-known/oauth-authorization-server") | (Method::GET, "/.well-known/openid-configuration") => js(
            StatusCode::OK,
            json!({
                "issuer": base,
                "authorization_endpoint": format!("{base}/authorize"),
                "token_endpoint": format!("{base}/token"),
                "registration_endpoint": format!("{base}/register"),
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none"],
            }),
        ),
        (Method::POST, "/register") => {
            let Some(v) = body(r, 16 << 10).await.and_then(|b| serde_json::from_str::<Value>(&b).ok()) else {
                return oauth_err("invalid_client_metadata", "json body");
            };
            let redirects: Vec<String> = v["redirect_uris"].as_array().map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            eprintln!("register: name={:?} redirects={redirects:?}", v["client_name"]);
            // keep only callbacks we trust; Google's DCR also lists sandbox/test hosts, which we drop
            let redirects: Vec<String> = redirects.into_iter().filter(|u| redirect_ok(u)).collect();
            if redirects.is_empty() {
                return oauth_err("invalid_redirect_uri", "only Claude (claude.ai / claude.com) and Gemini may connect");
            }
            let name: String = v["client_name"].as_str().unwrap_or("Claude").chars().take(60).collect();
            let id = random();
            let mut s = st.lock().await;
            if s.saved.clients.len() >= 50 {
                return oauth_err("invalid_client_metadata", "too many apps registered; revoke some");
            }
            s.saved.clients.insert(id.clone(), Client { name: name.clone(), redirects: redirects.clone() });
            save(&s.saved);
            js(
                StatusCode::CREATED,
                json!({"client_id": id, "client_name": name, "redirect_uris": redirects, "token_endpoint_auth_method": "none",
                       "grant_types": ["authorization_code", "refresh_token"], "response_types": ["code"]}),
            )
        }
        (Method::GET, "/authorize") => authorize(st, query).await,
        (Method::GET, "/authorize/wait") => {
            let rid = query.get("r").cloned().unwrap_or_default();
            let mut s = st.lock().await;
            let Some(q) = s.reqs.get(&rid) else { return page("Expired", "Start again from the Claude app.", None) };
            match q.status.clone() {
                Status::Pending if now() - q.at > 600 => {
                    s.reqs.remove(&rid);
                    page("Timed out", "No answer on the card. Start again from the Claude app.", None)
                }
                Status::Pending => page_code("Check your phone", "Type this code into the bramble card (Needs you) to connect. Didn't start this yourself? Tap deny.", Some(&format!("/authorize/wait?r={rid}")), &q.pair.clone()),
                Status::Denied(why) => {
                    s.reqs.remove(&rid);
                    page("Not connected", &why, None)
                }
                Status::Allowed => {
                    let q = s.reqs.remove(&rid).unwrap();
                    let code = random();
                    s.codes.insert(code.clone(), Code { client: q.client, redirect: q.redirect.clone(), challenge: q.challenge, exp: now() + 120 });
                    let sep = if q.redirect.contains('?') { '&' } else { '?' };
                    let to = format!("{}{sep}code={}&state={}", q.redirect, encode(&code), encode(&q.state));
                    Response::builder().status(StatusCode::FOUND).header("location", to).body(Full::new(Bytes::new())).unwrap()
                }
            }
        }
        (Method::POST, "/token") => {
            let Some(b) = body(r, 16 << 10).await else { return oauth_err("invalid_request", "body") };
            token(st, form(&b)).await
        }
        // the connector's face: claude.ai and browsers fetch these without signing in
        (Method::GET, "/icon.png") | (Method::GET, "/favicon.ico") | (Method::GET, "/apple-touch-icon.png") => {
            let mut r = resp(StatusCode::OK, "image/png", crate::ICON_512);
            r.headers_mut().insert("cache-control", "public, max-age=86400".parse().unwrap());
            r
        }
        (_, "/mcp") | (_, "/") => {
            let ok = match r.headers().get("authorization").and_then(|h| h.to_str().ok()).and_then(|h| h.strip_prefix("Bearer ")) {
                Some(t) => {
                    let s = st.lock().await;
                    s.saved.tokens.get(&hash(t)).is_some_and(|k| !k.refresh && k.exp > now())
                }
                None => false,
            };
            if !ok {
                return Response::builder()
                    .status(StatusCode::UNAUTHORIZED)
                    .header("www-authenticate", format!(r#"Bearer resource_metadata="{base}/.well-known/oauth-protected-resource""#))
                    .body(Full::new(Bytes::from_static(b"sign in first")))
                    .unwrap();
            }
            match r.method().clone() {
                Method::POST => {
                    let Some(b) = body(r, 4 << 20).await else { return js(StatusCode::PAYLOAD_TOO_LARGE, json!({"error": "body too large (4 MB)"})) };
                    mcp(&b).await
                }
                Method::DELETE => resp(StatusCode::OK, "text/plain", ""),
                _ => resp(StatusCode::METHOD_NOT_ALLOWED, "text/plain", "POST only"),
            }
        }
        _ => resp(StatusCode::NOT_FOUND, "text/plain", "not found"),
    }
}

async fn authorize(st: Shared, q: HashMap<String, String>) -> Resp {
    let g = |k: &str| q.get(k).cloned().unwrap_or_default();
    let (client, redirect, challenge) = (g("client_id"), g("redirect_uri"), g("code_challenge"));
    let mut s = st.lock().await;
    let Some(c) = s.saved.clients.get(&client).cloned() else { return page("Unknown app", "This app isn't registered. Add the connector again.", None) };
    if !c.redirects.contains(&redirect) {
        return page("Bad request", "That return address doesn't belong to this app.", None);
    }
    if g("response_type") != "code" || challenge.len() < 43 || g("code_challenge_method") != "S256" {
        return page("Bad request", "PKCE (S256) is required.", None);
    }
    let t = now();
    s.asked.retain(|a| t - a < 3600);
    s.reqs.retain(|_, r| t - r.at < 600);
    if s.reqs.values().any(|r| r.status == Status::Pending) {
        return page("Busy", "Another sign-in is waiting on your phone. Answer that card first.", None);
    }
    if s.asked.len() >= 10 {
        return page("Slow down", "Too many sign-in attempts this hour.", None);
    }
    s.asked.push(t);
    let rid = random();
    let pair = pair_code();
    s.reqs.insert(rid.clone(), Req { client, redirect, challenge, state: g("state"), status: Status::Pending, at: t, pair: pair.clone() });
    drop(s);
    let st2 = st.clone();
    let pair2 = pair.clone();
    let r2 = rid.clone();
    tokio::spawn(async move {
        let text = format!(
            "A chat app (\"{}\") wants to drive bramble: projects, sessions, leads, files under ~/work, cards. No shell commands; risky steps still ask you.\n\nTo allow, type the code shown in YOUR browser. If you didn't just press Connect, tap deny.",
            c.name
        );
        let ans = async {
            let mut conn = super::Conn::open(None).await?;
            conn.card("allow: connect a chat app to bramble?".into(), CardBody::Question { text, options: vec!["deny".into()], free: true }, Duration::from_secs(600))
                .await
        }
        .await;
        let status = match ans.as_deref() {
            Ok(a) if same_code(a, &pair2) => Status::Allowed,
            Ok("deny") | Ok("") => Status::Denied("Minhaj said no.".into()),
            Ok(_) => Status::Denied("The code didn't match. Start again from the Claude app.".into()),
            Err(e) => Status::Denied(format!("{e:#}")),
        };
        if let Some(r) = st2.lock().await.reqs.get_mut(&r2) {
            r.status = status;
        }
    });
    page_code("Check your phone", "Type this code into the bramble card (Needs you) to connect. Didn't start this yourself? Tap deny.", Some(&format!("/authorize/wait?r={rid}")), &pair)
}

/// 6 letters/digits without look-alikes (no 0/O/1/I/L).
fn pair_code() -> String {
    const A: &[u8] = b"23456789ABCDEFGHJKMNPQRSTUVWXYZ";
    let mut b = [0u8; 6];
    getrandom::getrandom(&mut b).expect("getrandom");
    b.iter().map(|x| A[*x as usize % A.len()] as char).collect()
}
fn same_code(typed: &str, want: &str) -> bool {
    let t: String = typed.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
    t.len() == want.len() && t.bytes().zip(want.bytes()).fold(0u8, |d, (a, b)| d | (a ^ b)) == 0
}

async fn token(st: Shared, f: HashMap<String, String>) -> Resp {
    let g = |k: &str| f.get(k).cloned().unwrap_or_default();
    let mut s = st.lock().await;
    let t = now();
    s.saved.tokens.retain(|_, k| k.exp > t);
    let client = match g("grant_type").as_str() {
        "authorization_code" => {
            let Some(c) = s.codes.remove(&g("code")) else { return oauth_err("invalid_grant", "unknown or used code") };
            if c.exp < t || c.client != g("client_id") || c.redirect != g("redirect_uri") {
                return oauth_err("invalid_grant", "code does not match");
            }
            if hash(&g("code_verifier")) != c.challenge {
                return oauth_err("invalid_grant", "PKCE check failed");
            }
            c.client
        }
        "refresh_token" => {
            let h = hash(&g("refresh_token"));
            match s.saved.tokens.remove(&h) {
                Some(k) if k.refresh && k.client == g("client_id") => k.client,
                _ => return oauth_err("invalid_grant", "unknown refresh token"),
            }
        }
        _ => return oauth_err("unsupported_grant_type", "authorization_code or refresh_token"),
    };
    if !s.saved.clients.contains_key(&client) {
        return oauth_err("invalid_client", "app was revoked");
    }
    let (access, refresh) = (random(), random());
    s.saved.tokens.insert(hash(&access), Tok { client: client.clone(), refresh: false, exp: t + ACCESS_TTL });
    s.saved.tokens.insert(hash(&refresh), Tok { client, refresh: true, exp: t + REFRESH_TTL });
    save(&s.saved);
    js(StatusCode::OK, json!({"access_token": access, "token_type": "Bearer", "expires_in": ACCESS_TTL, "refresh_token": refresh}))
}

async fn mcp(b: &str) -> Resp {
    let Ok(v) = serde_json::from_str::<Value>(b) else { return js(StatusCode::BAD_REQUEST, json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": "parse error"}})) };
    let reqs = match v {
        Value::Array(a) => a,
        one => vec![one],
    };
    let mut out = vec![];
    for req in reqs {
        if req.get("id").is_none() {
            continue; // notification
        }
        let r = match super::plain(&req) {
            Some(r) => r,
            None => {
                let name = req.pointer("/params/name").and_then(Value::as_str).unwrap_or("");
                let a = req.pointer("/params/arguments").cloned().unwrap_or(json!({}));
                let (text, bad) = super::one_call(name, &a).await;
                json!({"jsonrpc": "2.0", "id": req["id"], "result": {"content": [{"type": "text", "text": text}], "isError": bad}})
            }
        };
        out.push(r);
    }
    match out.len() {
        0 => resp(StatusCode::ACCEPTED, "text/plain", ""),
        1 => js(StatusCode::OK, out.pop().unwrap()),
        _ => js(StatusCode::OK, Value::Array(out)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn redirects() {
        assert!(redirect_ok("https://claude.ai/api/mcp/auth_callback"));
        assert!(redirect_ok("https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-598f5613e459d379d2874f43"));
        assert!(redirect_ok("https://oauth-redirect.googleusercontent.com/a/user_bound_custom-mcp-598f5613e459d379d2874f43"));
        assert!(!redirect_ok("https://oauth-redirect-test.googleusercontent.com/r/user_bound_custom-mcp-598f"));
        assert!(!redirect_ok("https://oauth-redirect.googleusercontent.com/r/user_bound_custom-mcp-x/../evil"));
        assert!(!redirect_ok("https://oauth-redirect.googleusercontent.com.evil.com/r/user_bound_custom-mcp-ab"));
        assert!(!redirect_ok("https://evil.com/api/mcp/auth_callback"));
    }

    #[test]
    fn pkce_and_forms() {
        // RFC 7636 appendix B
        assert_eq!(hash("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"), "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM");
        let f = form("grant_type=authorization_code&redirect_uri=https%3A%2F%2Fclaude.ai%2Fapi%2Fmcp%2Fauth_callback&x=a+b");
        assert_eq!(f["redirect_uri"], "https://claude.ai/api/mcp/auth_callback");
        assert_eq!(f["x"], "a b");
        assert_eq!(encode("a b/c"), "a%20b%2Fc");
        let c = pair_code();
        assert_eq!(c.len(), 6);
        assert!(same_code(&format!(" {} ", c.to_lowercase()), &c));
        assert!(!same_code("allow", &c));
    }
}
