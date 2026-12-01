//! v15: the apps besides the IDE. Each one is a thin, real engine on the VM:
//! chunked file transfer, a shared clipboard, an HTTP (API) client, a
//! database client (sqlite + postgres), a logs follower, and JupyterLab.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use anyhow::{bail, Context, Result};
use bramble_proto::ServerMsg;
use tokio::io::AsyncBufReadExt;
use tokio::sync::mpsc;

use crate::sys::{expand, home, mtime};

const CHUNK_CAP: u32 = 4 << 20;
const BODY_CAP: usize = 8 << 20;

// ---------- files ----------

pub fn read_chunk(path: &str, offset: u64, len: u32) -> Result<ServerMsg> {
    let p = expand(path);
    let mut f = fs::File::open(&p).with_context(|| format!("open {}", p.display()))?;
    let size = f.metadata()?.len();
    if f.metadata()?.is_dir() {
        bail!("{} is a directory", p.display());
    }
    f.seek(SeekFrom::Start(offset.min(size)))?;
    let mut data = Vec::new();
    f.take(len.clamp(1, CHUNK_CAP) as u64).read_to_end(&mut data)?;
    let eof = offset + data.len() as u64 >= size;
    Ok(ServerMsg::Chunk { path: p.display().to_string(), offset, data, size, eof })
}

/// Same rule as WriteFile: the real location must be under $HOME, never ~/.ssh.
fn writable(path: &str) -> Result<PathBuf> {
    let p = expand(path);
    let parent = p.parent().context("no parent dir")?;
    let real_parent = fs::canonicalize(parent).with_context(|| format!("{} doesn't exist", parent.display()))?;
    let real = real_parent.join(p.file_name().context("no file name")?);
    let h = fs::canonicalize(home()).unwrap_or_else(|_| home());
    if !real.starts_with(&h) {
        bail!("refused: writes only go under {}", h.display());
    }
    if real.starts_with(h.join(".ssh")) {
        bail!("refused: ~/.ssh is never written from bramble");
    }
    Ok(real)
}

fn part_of(real: &Path) -> PathBuf {
    real.with_file_name(format!(".{}.bramble-part", real.file_name().unwrap().to_string_lossy()))
}

/// Returns (real path, bytes received, Some(mtime) once `last` landed it).
pub fn write_chunk(path: &str, offset: u64, data: &[u8], last: bool) -> Result<(String, u64, Option<i64>)> {
    let real = writable(path)?;
    let part = part_of(&real);
    let mut f = if offset == 0 {
        fs::File::create(&part)?
    } else {
        let have = fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if have != offset {
            bail!("upload out of order: part has {have} bytes, piece starts at {offset}; restart from 0");
        }
        fs::OpenOptions::new().append(true).open(&part)?
    };
    f.write_all(data)?;
    let received = offset + data.len() as u64;
    if !last {
        return Ok((real.display().to_string(), received, None));
    }
    f.sync_all()?;
    drop(f);
    if let Ok(m) = fs::metadata(&real) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&part, fs::Permissions::from_mode(m.permissions().mode()));
    }
    fs::rename(&part, &real)?;
    let mt = fs::metadata(&real).map(|m| mtime(&m)).unwrap_or(0);
    Ok((real.display().to_string(), received, Some(mt)))
}

// ---------- clipboard ----------

fn clip_file() -> PathBuf {
    home().join(".local/state/bramble/clip")
}

pub fn clip_get() -> String {
    fs::read_to_string(clip_file()).unwrap_or_default()
}

pub fn clip_set(text: &str) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = clip_file();
    fs::create_dir_all(p.parent().unwrap())?;
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&p)?;
    f.write_all(text.as_bytes())?;
    Ok(())
}

// ---------- HTTP ----------

pub async fn http(id: u32, method: String, url: String, headers: Vec<(String, String)>, body: Vec<u8>, timeout_ms: u32) -> ServerMsg {
    let t0 = Instant::now();
    let fail = |e: String, t0: Instant| ServerMsg::HttpResp {
        id, status: 0, headers: vec![], body: vec![], truncated: false, ms: t0.elapsed().as_millis() as u32, error: Some(e),
    };
    let _ = rustls::crypto::ring::default_provider().install_default();
    let client = match reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms.clamp(100, 300_000) as u64))
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
    {
        Ok(c) => c,
        Err(e) => return fail(format!("{e:#}"), t0),
    };
    let m = match reqwest::Method::from_bytes(method.to_uppercase().as_bytes()) {
        Ok(m) => m,
        Err(_) => return fail(format!("bad method {method:?}"), t0),
    };
    let mut rq = client.request(m, &url);
    for (k, v) in headers {
        rq = rq.header(k, v);
    }
    if !body.is_empty() {
        rq = rq.body(body);
    }
    let mut resp = match rq.send().await {
        Ok(r) => r,
        Err(e) => {
            // reqwest's top error is generic; the cause chain says why (refused, dns, tls...).
            let mut m = e.to_string();
            let mut src = std::error::Error::source(&e);
            while let Some(c) = src {
                m.push_str(": ");
                m.push_str(&c.to_string());
                src = c.source();
            }
            return fail(m, t0);
        }
    };
    let status = resp.status().as_u16();
    let headers = resp
        .headers()
        .iter()
        .map(|(k, v)| (k.to_string(), String::from_utf8_lossy(v.as_bytes()).into_owned()))
        .collect();
    let mut out = Vec::new();
    let mut truncated = false;
    loop {
        match resp.chunk().await {
            Ok(Some(c)) => {
                if out.len() + c.len() > BODY_CAP {
                    out.extend_from_slice(&c[..BODY_CAP - out.len()]);
                    truncated = true;
                    break;
                }
                out.extend_from_slice(&c);
            }
            Ok(None) => break,
            Err(e) => return fail(format!("reading body: {e}"), t0),
        }
    }
    ServerMsg::HttpResp { id, status, headers, body: out, truncated, ms: t0.elapsed().as_millis() as u32, error: None }
}

// ---------- databases ----------

pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Option<String>>>,
    pub affected: u64,
    pub truncated: bool,
}

pub async fn db_query(db: String, sql: String, max_rows: u32) -> Result<Table> {
    let max = max_rows.clamp(1, 100_000) as usize;
    if db.starts_with("postgres://") || db.starts_with("postgresql://") {
        postgres(&db, &sql, max).await
    } else {
        tokio::task::spawn_blocking(move || sqlite(&db, &sql, max)).await?
    }
}

fn sqlite(db: &str, sql: &str, max: usize) -> Result<Table> {
    let p = expand(db);
    // A new file is fine (sqlite creates it); its folder must exist.
    let name = p.file_name().context("no file name")?.to_owned();
    let dir = fs::canonicalize(p.parent().context("no folder")?).with_context(|| format!("no such folder for {}", p.display()))?;
    // An existing file may be a symlink out of $HOME: resolve it fully.
    let real = fs::canonicalize(dir.join(&name)).unwrap_or_else(|_| dir.join(name));
    let h = fs::canonicalize(home()).unwrap_or_else(|_| home());
    if !real.starts_with(&h) {
        bail!("refused: sqlite files only under {}", h.display());
    }
    let c = rusqlite::Connection::open(&real)?;
    c.busy_timeout(Duration::from_secs(5))?;
    // Run all but the last statement as a batch, then the last one for rows.
    let stmts = split_sql(sql);
    let Some((lastq, rest)) = stmts.split_last() else { bail!("empty query") };
    if !rest.is_empty() {
        c.execute_batch(&rest.join(";\n"))?;
    }
    let mut st = c.prepare(lastq)?;
    let columns: Vec<String> = st.column_names().iter().map(|s| s.to_string()).collect();
    if columns.is_empty() {
        let n = st.execute([])?;
        return Ok(Table { columns, rows: vec![], affected: n as u64, truncated: false });
    }
    let n = columns.len();
    let mut rows = Vec::new();
    let mut truncated = false;
    let mut q = st.query([])?;
    while let Some(r) = q.next()? {
        if rows.len() == max {
            truncated = true;
            break;
        }
        let mut row = Vec::with_capacity(n);
        for i in 0..n {
            use rusqlite::types::ValueRef::*;
            row.push(match r.get_ref(i)? {
                Null => None,
                Integer(v) => Some(v.to_string()),
                Real(v) => Some(v.to_string()),
                Text(t) => Some(String::from_utf8_lossy(t).into_owned()),
                Blob(b) => Some(format!("<blob {} bytes>", b.len())),
            });
        }
        rows.push(row);
    }
    Ok(Table { columns, rows, affected: 0, truncated })
}

/// Split on `;` outside quotes and comments (good enough for a query box).
fn split_sql(sql: &str) -> Vec<String> {
    let (mut out, mut cur) = (Vec::new(), String::new());
    let mut q: Option<char> = None;
    let mut it = sql.chars().peekable();
    while let Some(ch) = it.next() {
        match q {
            Some(c) if ch == c => q = None,
            Some(_) => {}
            None if ch == '\'' || ch == '"' => q = Some(ch),
            None if ch == '-' && it.peek() == Some(&'-') => {
                while let Some(&n) = it.peek() {
                    if n == '\n' { break; }
                    it.next();
                }
                continue;
            }
            None if ch == ';' => {
                if !cur.trim().is_empty() { out.push(cur.trim().to_string()); }
                cur.clear();
                continue;
            }
            None => {}
        }
        cur.push(ch);
    }
    if !cur.trim().is_empty() { out.push(cur.trim().to_string()); }
    out
}

async fn postgres(url: &str, sql: &str, max: usize) -> Result<Table> {
    let (client, conn) = tokio::time::timeout(Duration::from_secs(10), tokio_postgres::connect(url, tokio_postgres::NoTls))
        .await
        .context("postgres connect timed out")??;
    let h = tokio::spawn(conn);
    let msgs = client.simple_query(sql).await;
    drop(client);
    let _ = h.await;
    let mut t = Table { columns: vec![], rows: vec![], affected: 0, truncated: false };
    let mut fresh = true;
    for m in msgs? {
        use tokio_postgres::SimpleQueryMessage as M;
        match m {
            M::RowDescription(cols) => {
                t.columns = cols.iter().map(|c| c.name().to_string()).collect();
                t.rows.clear();
                t.truncated = false;
                fresh = false;
            }
            M::Row(r) => {
                if fresh {
                    t.columns = r.columns().iter().map(|c| c.name().to_string()).collect();
                    fresh = false;
                }
                if t.rows.len() == max {
                    t.truncated = true;
                } else {
                    t.rows.push((0..r.len()).map(|i| r.get(i).map(str::to_string)).collect());
                }
            }
            // Same rule as sqlite: the last statement is the result. A query
            // keeps its rows (affected 0); anything else clears them.
            M::CommandComplete(n) => {
                if fresh {
                    t.columns.clear();
                    t.rows.clear();
                    t.truncated = false;
                    t.affected = n;
                } else {
                    t.affected = 0;
                }
                fresh = true;
            }
            _ => {}
        }
    }
    Ok(t)
}

// ---------- logs ----------

/// Follow a file or journal; lines are batched (every 200 ms or 500 lines).
/// The child dies when the returned task is aborted.
pub fn tail(id: u32, source: &str, lines: u32, tx: mpsc::Sender<ServerMsg>) -> Result<tokio::task::JoinHandle<()>> {
    let n = lines.clamp(0, 10_000).to_string();
    let mut cmd = if let Some(u) = source.strip_prefix("unit:") {
        let mut c = tokio::process::Command::new("journalctl");
        c.args(["--user", "-u", u, "-n", &n, "-f", "-o", "short-iso", "--no-pager"]);
        c
    } else if let Some(u) = source.strip_prefix("system:") {
        let mut c = tokio::process::Command::new("journalctl");
        c.args(["-n", &n, "-f", "-o", "short-iso", "--no-pager"]);
        if !u.is_empty() {
            c.args(["-u", u]);
        }
        c
    } else {
        let p = expand(source);
        if !p.is_file() {
            bail!("no such file {}", p.display());
        }
        let mut c = tokio::process::Command::new("tail");
        c.args(["-n", &n, "-F"]).arg(&p);
        c
    };
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .context("start tail")?;
    let out = child.stdout.take().unwrap();
    let mut err = child.stderr.take().unwrap();
    Ok(tokio::spawn(async move {
        let _child = child; // killed when this task ends or is aborted
        let mut rd = tokio::io::BufReader::new(out).lines();
        let mut buf: Vec<String> = Vec::new();
        let mut tick = tokio::time::interval(Duration::from_millis(200));
        loop {
            tokio::select! {
                l = rd.next_line() => match l {
                    Ok(Some(l)) => {
                        buf.push(l);
                        if buf.len() >= 500 && tx.send(ServerMsg::TailLines { id, lines: std::mem::take(&mut buf) }).await.is_err() {
                            return;
                        }
                    }
                    _ => break,
                },
                _ = tick.tick() => if !buf.is_empty() && tx.send(ServerMsg::TailLines { id, lines: std::mem::take(&mut buf) }).await.is_err() {
                    return;
                },
            }
        }
        if !buf.is_empty() {
            let _ = tx.send(ServerMsg::TailLines { id, lines: buf }).await;
        }
        let mut e = String::new();
        let _ = tokio::io::AsyncReadExt::read_to_string(&mut err, &mut e).await;
        let e = e.trim();
        let _ = tx.send(ServerMsg::TailEnd { id, error: (!e.is_empty()).then(|| e.to_string()) }).await;
    }))
}

// ---------- Jupyter ----------

const JUPYTER_PORT: u16 = 8888;

fn jupyter_token() -> Result<String> {
    use std::os::unix::fs::OpenOptionsExt;
    let p = home().join(".config/bramble/jupyter-token");
    if let Ok(t) = fs::read_to_string(&p) {
        return Ok(t.trim().to_string());
    }
    let mut b = [0u8; 16];
    fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    let t: String = b.iter().map(|x| format!("{x:02x}")).collect();
    fs::create_dir_all(p.parent().unwrap())?;
    fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&p)?.write_all(t.as_bytes())?;
    Ok(t)
}

fn listening(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(&([127, 0, 0, 1], port).into(), Duration::from_millis(300)).is_ok()
}

/// JupyterLab as a transient user unit (bramble-jupyter), loopback only,
/// rooted at ~/work, fixed token. Returns (port, url to `path`).
pub fn jupyter(path: &str) -> Result<(u16, String)> {
    let work = fs::canonicalize(home().join("work"))?;
    let tok = jupyter_token()?;
    let target = if path.is_empty() { work.clone() } else { fs::canonicalize(expand(path)).with_context(|| format!("no such path {path}"))? };
    let rel = target.strip_prefix(&work).map_err(|_| anyhow::anyhow!("refused: Jupyter is rooted at ~/work"))?;
    if !listening(JUPYTER_PORT) {
        // `python -m jupyterlab`, not the bin/jupyter wrapper: a umask-077
        // pip install leaves wrappers without the exec bit.
        let bin = home().join(".local/share/bramble/venv/bin/python");
        if !home().join(".local/share/bramble/venv/lib").exists() || !bin.exists() {
            bail!("JupyterLab isn't installed (~/.local/share/bramble/venv)");
        }
        let _ = std::process::Command::new("systemctl").args(["--user", "reset-failed", "bramble-jupyter"]).output();
        let st = std::process::Command::new("systemd-run")
            .args(["--user", "--unit=bramble-jupyter", "--collect", "--quiet"])
            .arg(format!("--working-directory={}", work.display()))
            // Token via env, not argv: argv is world-readable in /proc.
            .arg(format!("--setenv=JUPYTER_TOKEN={tok}"))
            .arg(&bin)
            .args(["-m", "jupyterlab", "--no-browser", "--ip=127.0.0.1", &format!("--port={JUPYTER_PORT}"), "--port-retries=0"])
            .arg(format!("--ServerApp.root_dir={}", work.display()))
            .status()
            .context("systemd-run")?;
        if !st.success() {
            bail!("couldn't start JupyterLab (systemd-run failed)");
        }
        let t0 = Instant::now();
        while !listening(JUPYTER_PORT) {
            if t0.elapsed() > Duration::from_secs(40) {
                bail!("JupyterLab didn't come up in 40 s; see journalctl --user -u bramble-jupyter");
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
    let enc: String = rel
        .to_string_lossy()
        .split('/')
        .map(|c| c.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect::<String>())
        .collect::<Vec<_>>()
        .join("/");
    Ok((JUPYTER_PORT, format!("http://127.0.0.1:{JUPYTER_PORT}/lab/tree/{enc}?token={tok}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sql_split() {
        assert_eq!(split_sql("select 1; select ';' -- x;y\n; "), vec!["select 1", "select ';'"]);
    }
}

// ---- workspace state (v19)

const STATE_MAX: usize = 1 << 20;

fn state_path(key: &str, shared: bool, device: &str) -> Result<PathBuf> {
    let ok = |s: &str| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c)) && !s.starts_with('.');
    if !ok(key) {
        bail!("bad state key {key:?}");
    }
    let scope = if shared {
        "shared".to_string()
    } else {
        // Device names are free text; keep a safe, stable folder name.
        let d: String = device.chars().map(|c| if c.is_ascii_alphanumeric() || "._-".contains(c) { c } else { '_' }).take(64).collect();
        format!("device-{}", d.trim_start_matches('.'))
    };
    Ok(home().join(".local/state/bramble/workspace").join(scope).join(key))
}

/// Returns (data, from).
pub fn state_get(key: &str, shared: bool, device: &str) -> Result<(Option<String>, String)> {
    let p = state_path(key, shared, device)?;
    match fs::read_to_string(&p) {
        Ok(s) => {
            let (from, data) = s.split_once('\n').unwrap_or(("", &s));
            Ok((Some(data.to_string()), from.to_string()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((None, String::new())),
        Err(e) => Err(e.into()),
    }
}

pub fn state_put(key: &str, data: &str, shared: bool, device: &str) -> Result<()> {
    use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
    let p = state_path(key, shared, device)?;
    if data.is_empty() {
        let _ = fs::remove_file(&p);
        return Ok(());
    }
    if data.len() > STATE_MAX {
        bail!("state {key} is {} bytes; max is 1 MiB", data.len());
    }
    let dir = p.parent().unwrap();
    fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
    // Write-then-rename so a crash never leaves half a workspace.
    let tmp = dir.join(format!(".{key}.tmp"));
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    use std::io::Write;
    writeln!(f, "{}", device.replace('\n', " "))?;
    f.write_all(data.as_bytes())?;
    f.sync_all()?;
    fs::rename(&tmp, &p)?;
    Ok(())
}

#[cfg(test)]
mod state_tests {
    #[test]
    fn keys() {
        assert!(super::state_path("ws.main", true, "x").is_ok());
        for k in ["", "../x", "a/b", ".hidden", &"a".repeat(65)] {
            assert!(super::state_path(k, false, "mac").is_err(), "{k}");
        }
        let p = super::state_path("k", false, "../../evil mac").unwrap();
        assert!(p.ends_with("workspace/device-_.._evil_mac/k"), "{}", p.display());
    }
}

// ---- v21 live reload: poll stat once a second (boring, no inotify limits).

type Stamp = Option<(i64, u64)>;

fn stamp(p: &Path) -> Stamp {
    let m = std::fs::metadata(p).ok()?;
    let t = m.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
    Some((t, m.len()))
}

/// Resolve a watch path (`~/` ok); must be under $HOME.
fn watch_path(path: &str) -> Result<PathBuf> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| "/".into()));
    let p = match path.strip_prefix("~/") {
        Some(r) => home.join(r),
        None => PathBuf::from(path),
    };
    if !p.is_absolute() || p.components().any(|c| c == std::path::Component::ParentDir) {
        anyhow::bail!("bad path {path}");
    }
    let home = std::fs::canonicalize(&home).unwrap_or(home);
    let real = std::fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
    if !real.starts_with(&home) {
        anyhow::bail!("refused: {path} is outside $HOME");
    }
    Ok(p)
}

pub fn watch(paths: Vec<String>, tx: mpsc::Sender<ServerMsg>) -> Result<Option<tokio::task::JoinHandle<()>>> {
    if paths.len() > 256 {
        anyhow::bail!("watch: at most 256 files");
    }
    if paths.is_empty() {
        return Ok(None);
    }
    let mut set: Vec<(String, PathBuf, Stamp)> = Vec::new();
    for p in paths {
        let real = watch_path(&p)?;
        let st = stamp(&real);
        set.push((p, real, st));
    }
    Ok(Some(tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(1)).await;
            for (name, real, last) in set.iter_mut() {
                let now = stamp(real);
                if now != *last {
                    *last = now;
                    let (mtime, size) = now.unwrap_or((0, 0));
                    let m = ServerMsg::FileChanged { path: name.clone(), mtime, size, deleted: now.is_none() };
                    if tx.send(m).await.is_err() {
                        return;
                    }
                }
            }
        }
    })))
}
