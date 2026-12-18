//! bramble-drive: an MCP server (stdio, newline-delimited JSON-RPC) so the Claude app, Duet or Claude Code can *drive*
//! bramble: think and plan there, spawn and steer the work here.
//!
//!   bramble-drive                 on the VM, talks to brambled's local socket
//!   bramble-drive --ssh bramble   anywhere with ssh to the VM (no public port)
//!
//! Claude app / Claude Code config:  { "command": "ssh", "args": ["bramble", "bramble-drive"] }
//!
//! It only sends the messages a person at the Mac app could send. Text it types into an agent is a prompt, never an
//! approval: the agent still asks the human for anything risky.

use std::time::Duration;

use anyhow::{bail, Context, Result};
use bramble_proto::{read_msg, write_msg, AgentStatus, ClientMsg, DeviceKind, Repo, RepoTrees, ServerMsg, TmuxSession, VERSION};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};

type Rd = Box<dyn AsyncRead + Unpin + Send>;
type Wr = Box<dyn AsyncWrite + Unpin + Send>;

const WAIT: Duration = Duration::from_secs(25);

/// One connection to brambled and the lists it pushes.
struct Conn {
    r: Rd,
    w: Wr,
    repos: Vec<Repo>,
    tmux: Vec<TmuxSession>,
    trees: Vec<RepoTrees>,
    next_id: u32,
    _child: Option<tokio::process::Child>,
}

impl Conn {
    async fn open(ssh: Option<&str>) -> Result<Conn> {
        let (r, w, child): (Rd, Wr, _) = match ssh {
            Some(host) => {
                let mut c = tokio::process::Command::new("ssh")
                    .args(["-T", "-o", "BatchMode=yes", "-o", "ServerAliveInterval=15", host, "~/.local/bin/brambled bridge"])
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::piped())
                    .kill_on_drop(true)
                    .spawn()
                    .context("spawn ssh")?;
                (Box::new(c.stdout.take().unwrap()), Box::new(c.stdin.take().unwrap()), Some(c))
            }
            None => {
                let path = std::env::var("BRAMBLE_SOCKET").unwrap_or_else(|_| format!("{}/brambled.sock", std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into())));
                let (r, w) = tokio::net::UnixStream::connect(&path).await.with_context(|| format!("connect {path}"))?.into_split();
                (Box::new(r), Box::new(w), None)
            }
        };
        let mut c = Conn { r, w, repos: vec![], tmux: vec![], trees: vec![], next_id: 100, _child: child };
        write_msg(&mut c.w, &ClientMsg::Hello { version: VERSION, device: "drive".into(), kind: DeviceKind::Cli }).await?;
        write_msg(&mut c.w, &ClientMsg::Worktrees { repo: String::new() }).await?;
        // the first Repos and Tmux arrive by themselves after Hello
        let t = tokio::time::Instant::now();
        while (c.repos.is_empty() || c.tmux.is_empty() || c.trees.is_empty()) && t.elapsed() < Duration::from_secs(4) {
            if c.pump(Duration::from_millis(400)).await?.is_none() && !c.repos.is_empty() {
                break;
            }
        }
        Ok(c)
    }

    fn note(&mut self, m: &ServerMsg) {
        match m {
            ServerMsg::Repos(v) => self.repos = v.clone(),
            ServerMsg::Tmux(v) => self.tmux = v.clone(),
            ServerMsg::Worktrees { all: true, repos } => self.trees = repos.clone(),
            ServerMsg::Worktrees { all: false, repos } => {
                for r in repos {
                    self.trees.retain(|x| x.root != r.root);
                    self.trees.push(r.clone());
                }
            }
            _ => {}
        }
    }

    /// Next message within `d`, with the pushed lists kept up to date. None on timeout.
    async fn pump(&mut self, d: Duration) -> Result<Option<ServerMsg>> {
        match tokio::time::timeout(d, read_msg::<_, ServerMsg>(&mut self.r)).await {
            Err(_) => Ok(None),
            Ok(Ok(Some(m))) => {
                self.note(&m);
                Ok(Some(m))
            }
            Ok(Ok(None)) => bail!("brambled hung up"),
            Ok(Err(e)) => Err(e),
        }
    }

    /// Send `msg`, then read until `pick` accepts a reply (or the wait runs out).
    async fn ask<T>(&mut self, msg: ClientMsg, mut pick: impl FnMut(&ServerMsg) -> Option<Result<T>>) -> Result<T> {
        write_msg(&mut self.w, &msg).await?;
        let t = tokio::time::Instant::now();
        loop {
            let left = WAIT.checked_sub(t.elapsed()).context("brambled did not answer in time")?;
            if let Some(m) = self.pump(left).await? {
                if let ServerMsg::Error(e) = &m {
                    bail!("{e}");
                }
                if let Some(r) = pick(&m) {
                    return r;
                }
            }
        }
    }

    async fn settle(&mut self) -> Result<()> {
        while self.pump(Duration::from_millis(30)).await?.is_some() {}
        Ok(())
    }

    /// Run a shell command on the VM and return (exit code, output).
    async fn exec(&mut self, cmd: String, secs: u32) -> Result<(Option<i32>, String)> {
        self.next_id += 1;
        let id = self.next_id;
        let mut out = Vec::new();
        let code = self
            .ask(ClientMsg::Exec { id, cwd: "~".into(), cmd, timeout_s: secs }, |m| match m {
                ServerMsg::ExecOut { id: i, data, .. } if *i == id => {
                    out.extend_from_slice(data);
                    None
                }
                ServerMsg::ExecDone { id: i, code, .. } if *i == id => Some(Ok(*code)),
                _ => None,
            })
            .await?;
        Ok((code, String::from_utf8_lossy(&out).into_owned()))
    }

    /// A project by name or path. The server rescans every 15 s, so a folder made a moment ago is looked for on disk.
    async fn repo(&mut self, key: &str) -> Result<Repo> {
        let k = key.trim().trim_end_matches('/');
        if let Some(r) = self.repos.iter().find(|r| r.name == k || r.path == k) {
            return Ok(r.clone());
        }
        if valid_name(k) {
            let (_, out) = self.exec(format!("d=\"$HOME\"/work/{}; [ -d \"$d/.git\" ] && echo @@ok@@\"$d\"", quote(k)), 10).await?;
            if let Some((_, p)) = out.rsplit_once("@@ok@@") {
                let r = Repo { path: p.trim().into(), name: k.into(), branch: String::new(), dirty: 0, ahead: 0, behind: 0, last_commit: String::new(), last_commit_at: 0 };
                self.repos.push(r.clone());
                return Ok(r);
            }
        }
        bail!("no project called {k:?}; call projects to see them, or new_project")
    }

    fn free_name(&self, want: &str) -> String {
        (1..).map(|i| if i == 1 { want.to_string() } else { format!("{want}{i}") }).find(|n| !self.tmux.iter().any(|t| &t.name == n)).unwrap()
    }

    fn session(&self, name: &str) -> Result<&TmuxSession> {
        self.tmux.iter().find(|t| t.name == name).with_context(|| format!("no session called {name:?}; call sessions"))
    }
}

fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn valid_name(s: &str) -> bool {
    !s.is_empty() && s.len() <= 40 && s.chars().next().map_or(false, |c| c.is_ascii_alphanumeric()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn status(s: AgentStatus) -> &'static str {
    match s {
        AgentStatus::NeedsYou => "needs_you",
        AgentStatus::Working => "working",
        AgentStatus::Idle => "idle",
        AgentStatus::Unknown => "unknown",
    }
}

fn arg<'a>(a: &'a Value, k: &str) -> Option<&'a str> {
    a.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn need<'a>(a: &'a Value, k: &str) -> Result<&'a str> {
    arg(a, k).with_context(|| format!("{k} is required"))
}

/// The tools, as MCP describes them.
fn tools() -> Value {
    let t = |name: &str, desc: &str, props: Value, req: &[&str]| json!({"name": name, "description": desc, "inputSchema": {"type": "object", "properties": props, "required": req}});
    let s = |d: &str| json!({"type": "string", "description": d});
    json!([
        t("projects", "List projects (git folders under ~/work) with branch, uncommitted changes and worktrees.", json!({}), &[]),
        t("sessions", "List running sessions: name, folder, agent (claude/agy/none), status (working/idle/needs_you).", json!({}), &[]),
        t("new_project", "Make a new project folder with git and a first commit. Returns its path.", json!({"name": s("letters, digits, . _ -")}), &["name"]),
        t(
            "new_session",
            "Start a session in a project (optionally in a fresh worktree). agent: claude (default), agy, or shell. With a prompt, the agent starts on it at once.",
            json!({"project": s("project name"), "agent": s("claude | agy | shell"), "prompt": s("first instruction for the agent"), "worktree": s("make this worktree first and work in it"), "name": s("session name (default project-agent)")}),
            &["project"],
        ),
        t("send", "Type a prompt into a session as if the user had (a busy agent gets it when it goes idle). Never use it to approve things on the user's behalf.", json!({"session": s("session name"), "text": s("the prompt")}), &["session", "text"]),
        t("read", "Read a session's screen and recent scrollback as text.", json!({"session": s("session name"), "lines": json!({"type": "integer", "description": "lines of scrollback, default 60"})}), &["session"]),
        t("close_session", "Close (kill) a session.", json!({"session": s("session name")}), &["session"]),
        t("artifacts", "Recent files agents produced (pages, images, PDFs, notebooks, markdown) under ~/work, newest first.", json!({"days": json!({"type": "integer"})}), &[]),
    ])
}

/// Everything that needs no connection: handshake, tool list, unknown methods. None = no reply (a notification).
fn plain(req: &Value) -> Option<Value> {
    let id = req.get("id").cloned()?;
    let ok = |r: Value| Some(json!({"jsonrpc": "2.0", "id": id, "result": r}));
    match req.get("method").and_then(Value::as_str).unwrap_or("") {
        "initialize" => ok(json!({
            "protocolVersion": req.pointer("/params/protocolVersion").cloned().unwrap_or(json!("2025-03-26")),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "bramble-drive", "version": env!("CARGO_PKG_VERSION")},
            "instructions": "Drive the user's bramble VM: plan here, start and steer sessions there. Call projects and sessions first. Prefer new_session with a clear prompt, then read to check on it. Never approve or bypass anything the agent asks the user."
        })),
        "ping" => ok(json!({})),
        "tools/list" => ok(json!({"tools": tools()})),
        m if m.starts_with("tools/call") => None,
        _ => Some(json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32601, "message": "method not found"}})),
    }
}

async fn call(c: &mut Conn, name: &str, a: &Value) -> Result<String> {
    c.settle().await?;
    match name {
        "projects" => {
            let v: Vec<Value> = c
                .repos
                .iter()
                .map(|r| {
                    let wts: Vec<Value> = c.trees.iter().find(|t| t.root == r.path).map(|t| t.worktrees.iter().filter(|w| !w.main).map(|w| json!({"path": w.path, "branch": w.branch})).collect()).unwrap_or_default();
                    json!({"name": r.name, "path": r.path, "branch": r.branch, "changes": r.dirty, "worktrees": wts})
                })
                .collect();
            Ok(serde_json::to_string_pretty(&v)?)
        }
        "sessions" => {
            let v: Vec<Value> = c.tmux.iter().map(|t| json!({"name": t.name, "folder": t.cwd, "agent": t.agent.map(|k| format!("{k:?}").to_lowercase()), "status": status(t.status), "attached": t.attached})).collect();
            Ok(serde_json::to_string_pretty(&v)?)
        }
        "new_project" => {
            let n = need(a, "name")?;
            if !valid_name(n) {
                bail!("a project name uses letters, digits, . _ - only");
            }
            let d = format!("\"$HOME\"/work/{}", quote(n));
            let cmd = format!("d={d}; if [ -e \"$d\" ]; then echo exists; else mkdir -p \"$d\" && git -C \"$d\" init -q && git -C \"$d\" -c user.name=bramble -c user.email=bramble@localhost commit -q --allow-empty -m start && echo @@ok@@\"$d\"; fi");
            let (_, out) = c.exec(cmd, 30).await?;
            match out.rsplit_once("@@ok@@") {
                Some((_, p)) if !p.trim().is_empty() => Ok(format!("made {}", p.trim())),
                _ if out.contains("exists") => bail!("~/work/{n} already exists"),
                _ => bail!("could not make it: {}", out.trim()),
            }
        }
        "new_session" => {
            let repo = c.repo(need(a, "project")?).await?;
            let agent = arg(a, "agent").unwrap_or("claude");
            let mut cwd = repo.path.clone();
            let mut base = repo.name.clone();
            if let Some(w) = arg(a, "worktree") {
                if !valid_name(w) {
                    bail!("a worktree name uses letters, digits, . _ - only");
                }
                let existing = c.trees.iter().find(|t| t.root == repo.path).and_then(|t| t.worktrees.iter().find(|x| !x.main && x.path.rsplit('/').next() == Some(w))).map(|x| x.path.clone());
                cwd = match existing {
                    Some(p) => p,
                    None => {
                        let r = repo.path.clone();
                        c.ask(ClientMsg::WorktreeAdd { repo: r.clone(), name: w.into(), base: String::new() }, |m| match m {
                            ServerMsg::WorktreeDone { repo, path, ok, msg } if *repo == r => Some(if *ok { Ok(path.clone()) } else { Err(anyhow::anyhow!("worktree: {msg}")) }),
                            _ => None,
                        })
                        .await?
                    }
                };
                base = w.to_string();
            }
            let (suffix, mut cmd) = match agent {
                "claude" => ("claude", vec!["claude".to_string()]),
                "agy" => ("agy", vec!["agy".to_string()]),
                "shell" | "sh" => ("sh", vec![]),
                o => bail!("agent is claude, agy or shell, not {o:?}"),
            };
            let prompt = arg(a, "prompt");
            if let (Some(p), "claude") = (prompt, suffix) {
                cmd.push(p.to_string());
            }
            let name = arg(a, "name").map(str::to_string).unwrap_or_else(|| format!("{base}-{suffix}"));
            if !valid_name(&name) {
                bail!("a session name uses letters, digits, . _ - only");
            }
            let name = c.free_name(&name);
            // the server answers a new session by attaching us to it (Spawned); let go again so it is not "attached"
            let before: Vec<String> = c.tmux.iter().map(|t| t.name.clone()).collect();
            let sid = c.ask(ClientMsg::NewTmux { name: name.clone(), cwd: cwd.clone(), cmd }, |m| if let ServerMsg::Spawned { session } = m { Some(Ok(*session)) } else { None }).await?;
            write_msg(&mut c.w, &ClientMsg::Unsubscribe { session: sid }).await?;
            c.settle().await?;
            let got = c.tmux.iter().map(|t| t.name.clone()).find(|n| !before.contains(n)).unwrap_or(name);
            // agy takes its first message as typed input
            if let (Some(p), "agy") = (prompt, suffix) {
                tokio::time::sleep(Duration::from_secs(3)).await;
                write_msg(&mut c.w, &ClientMsg::TmuxPrompt { name: got.clone(), text: p.to_string(), from: Some("drive".into()) }).await?;
            }
            Ok(format!("started session {got} in {cwd}"))
        }
        "send" => {
            let n = need(a, "session")?;
            c.session(n)?;
            write_msg(&mut c.w, &ClientMsg::TmuxPrompt { name: n.into(), text: need(a, "text")?.into(), from: Some("drive".into()) }).await?;
            Ok(format!("sent to {n}"))
        }
        "read" => {
            let n = need(a, "session")?.to_string();
            c.session(&n)?;
            let lines = a.get("lines").and_then(Value::as_u64).unwrap_or(60).min(500) as u32;
            c.ask(ClientMsg::TmuxRead { name: n.clone(), lines, ansi: false }, |m| match m {
                ServerMsg::TmuxHistory { name, text, .. } if *name == n => Some(Ok(text.trim_end().to_string())),
                _ => None,
            })
            .await
        }
        "close_session" => {
            let n = need(a, "session")?.to_string();
            c.session(&n)?;
            c.ask(ClientMsg::KillTmux { name: n.clone() }, |m| match m {
                ServerMsg::TmuxDone { name, ok, msg } if *name == n => Some(if *ok { Ok(format!("closed {n}")) } else { Err(anyhow::anyhow!("{msg}")) }),
                _ => None,
            })
            .await
        }
        "artifacts" => {
            let days = a.get("days").and_then(Value::as_u64).unwrap_or(7).min(60) as u16;
            let items = c.ask(ClientMsg::Artifacts { days, max: 40 }, |m| if let ServerMsg::Artifacts { items, .. } = m { Some(Ok(items.clone())) } else { None }).await?;
            let v: Vec<Value> = items.iter().map(|i| json!({"path": format!("~/work/{}", i.rel), "kind": i.kind, "project": i.project, "modified": i.mtime})).collect();
            Ok(serde_json::to_string_pretty(&v)?)
        }
        other => bail!("unknown tool {other:?}"),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let ssh = args.iter().position(|a| a == "--ssh").and_then(|i| args.get(i + 1)).cloned();
    let mut conn: Option<Conn> = None;
    let mut out = tokio::io::stdout();
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    while let Some(line) = lines.next_line().await? {
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let reply = match plain(&req) {
            Some(r) => Some(r),
            None if req.get("method").and_then(Value::as_str) == Some("tools/call") => {
                let id = req.get("id").cloned().unwrap_or(Value::Null);
                let name = req.pointer("/params/name").and_then(Value::as_str).unwrap_or("").to_string();
                let a = req.pointer("/params/arguments").cloned().unwrap_or(json!({}));
                let res = async {
                    if conn.is_none() {
                        conn = Some(Conn::open(ssh.as_deref()).await?);
                    }
                    let r = call(conn.as_mut().unwrap(), &name, &a).await;
                    if r.is_err() && conn.as_ref().is_some_and(|c| c.repos.is_empty() && c.tmux.is_empty()) {
                        conn = None; // a dead link is retried on the next call
                    }
                    r
                }
                .await;
                let (text, bad) = match res {
                    Ok(t) => (t, false),
                    Err(e) => {
                        conn = None;
                        (format!("{e:#}"), true)
                    }
                };
                Some(json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": bad}}))
            }
            None => None,
        };
        if let Some(r) = reply {
            out.write_all(format!("{r}\n").as_bytes()).await?;
            out.flush().await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_and_tools() {
        let r = plain(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})).unwrap();
        assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
        assert!(plain(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let l = plain(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        let names: Vec<&str> = l["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["projects", "sessions", "new_project", "new_session", "send", "read", "close_session", "artifacts"]);
        assert_eq!(plain(&json!({"jsonrpc":"2.0","id":3,"method":"nope"})).unwrap()["error"]["code"], -32601);
        assert!(plain(&json!({"jsonrpc":"2.0","id":4,"method":"tools/call"})).is_none());
    }

    #[test]
    fn names() {
        assert!(valid_name("my-app_2"));
        assert!(!valid_name("../x") && !valid_name("") && !valid_name("a b"));
        assert_eq!(quote("it's"), "'it'\\''s'");
    }
}
