//! Agents as structured runs, not terminals.
//!
//! Claude Code is driven through its stream-json protocol (the same one the
//! Agent SDK uses, with `--permission-prompt-tool stdio`), Antigravity through
//! ACP (`agy acp`). Both are reduced to one transcript of `Block`s that every
//! device draws natively. Official CLIs and logins only; nothing is proxied.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use bramble_proto::{
    AgentKind, AgentStatus, Block, FileDiff, Hunk, PlanItem, Role, RunId, RunInfo, ServerMsg,
    TaskId, ToolState,
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::process::{Child, Command};
use tokio::sync::{broadcast, mpsc};

const OUTPUT_MAX: usize = 4000;

/// How to answer a pending Ask block.
enum Pending {
    Claude {
        request_id: String,
        input: Value,
        suggestions: Value,
    },
    Acp {
        rpc_id: Value,
        option_ids: Vec<String>,
    },
}

pub struct Run {
    pub info: Mutex<RunInfo>,
    pub blocks: Mutex<Vec<Block>>,
    stdin: mpsc::UnboundedSender<String>,
    pending: Mutex<HashMap<u32, Pending>>,
    /// Claude tool_use id / ACP toolCallId -> block index.
    tools: Mutex<HashMap<String, u32>>,
    /// ACP: our session id and the next JSON-RPC id.
    acp_session: Mutex<Option<String>>,
    rpc: Mutex<u64>,
    /// Prompts typed before the ACP session exists.
    queued: Mutex<Vec<String>>,
    turn_started: Mutex<Option<Instant>>,
    /// Whether the last Text/Thinking block is still growing (ACP chunks).
    streaming: Mutex<bool>,
    pid: Option<u32>,
    events: broadcast::Sender<ServerMsg>,
    /// Claude: the CLI's session id (for --resume on another account / handoff).
    pub claude_session: Mutex<Option<String>>,
    /// Account slot this run uses ("default" = ~/.claude), see herd-account.
    pub account: String,
    /// Set once a usage-limit failover was requested, so it fires once.
    limited: Mutex<bool>,
    /// The run's journal dir (meta.json, in fifo, out.log, err.log, ctl.jsonl, exit).
    dir: PathBuf,
    /// Re-reading out.log after a brambled restart: nothing is sent to the agent.
    replaying: AtomicBool,
    /// Bytes of out.log handled so far (prompts are logged against it).
    offset: AtomicU64,
    /// Ask answers from ctl.jsonl, keyed by request id, used while replaying.
    answered: Mutex<HashMap<String, u8>>,
}

/// Where run journals live. A run is a process in its own systemd scope that
/// reads a fifo and appends to out.log, so it outlives brambled; a restarted
/// brambled replays out.log to rebuild the transcript and carries on.
/// v41: server-side auto-allow (state file auto.json next to runs/). Plain permission
/// questions (a run asking to use a tool) are answered "allow once" here, so it no longer
/// depends on a phone or Mac having the run open. Real questions are never auto-answered.
pub mod auto {
    use parking_lot::Mutex;
    use std::collections::BTreeMap;
    #[derive(serde::Serialize, serde::Deserialize, Default, Clone)]
    pub struct State { pub all: bool, pub runs: BTreeMap<u32, bool> }
    static S: Mutex<Option<State>> = Mutex::new(None);
    fn file() -> std::path::PathBuf { super::runs_dir().with_file_name("auto.json") }
    pub fn get() -> State {
        let mut g = S.lock();
        g.get_or_insert_with(|| std::fs::read_to_string(file()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()).clone()
    }
    pub fn on(run: u32) -> bool { let s = get(); s.runs.get(&run).copied().unwrap_or(s.all) }
    pub fn set(run: Option<u32>, on: Option<bool>) {
        let mut s = get();
        match (run, on) {
            (None, v) => s.all = v.unwrap_or(false),
            (Some(r), Some(v)) => { s.runs.insert(r, v); }
            (Some(r), None) => { s.runs.remove(&r); }
        }
        let _ = std::fs::write(file(), serde_json::to_string(&s).unwrap_or_default());
        *S.lock() = Some(s);
    }
}

fn runs_dir() -> PathBuf {
    // Tests point this somewhere else so they never touch live runs.
    if let Some(d) = std::env::var_os("BRAMBLE_RUNS_DIR") {
        return d.into();
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".local/state/bramble/runs")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Meta {
    info: RunInfo,
    account: String,
    pid: Option<u32>,
}

/// Lines of ctl.jsonl: things brambled did that the agent's output doesn't echo.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(untagged)]
enum Ctl {
    User { at: u64, user: String },
    Answer { key: String, opt: u8 },
}

fn append_ctl(dir: &Path, c: &Ctl) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(dir.join("ctl.jsonl")) {
        let _ = writeln!(f, "{}", serde_json::to_string(c).unwrap_or_default());
    }
}

fn read_ctl(dir: &Path) -> Vec<Ctl> {
    std::fs::read_to_string(dir.join("ctl.jsonl"))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect()
}

/// `pid` is alive, not a zombie, and is this run's process (not a reused pid).
fn run_alive(pid: u32, dir: &Path) -> bool {
    let Ok(stat) = std::fs::read_to_string(format!("/proc/{pid}/stat")) else {
        return false;
    };
    let state = stat.rsplit(')').next().unwrap_or("").trim_start().chars().next();
    if state == Some('Z') || state.is_none() {
        return false;
    }
    let tag = format!("BRAMBLE_RUN={}", dir.display());
    std::fs::read(format!("/proc/{pid}/environ"))
        .map(|e| e.split(|b| *b == 0).any(|kv| kv == tag.as_bytes()))
        .unwrap_or(false)
}

fn mkfifo(p: &Path) -> Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let _ = std::fs::remove_file(p);
    let c = std::ffi::CString::new(p.as_os_str().as_bytes())?;
    if unsafe { libc::mkfifo(c.as_ptr(), 0o600) } != 0 {
        anyhow::bail!("mkfifo {}: {}", p.display(), std::io::Error::last_os_error());
    }
    Ok(())
}

/// Open the run's input fifo read+write (never blocks, never sees EOF) and
/// feed it from a channel.
fn stdin_writer(dir: &Path) -> Result<mpsc::UnboundedSender<String>> {
    let f = std::fs::OpenOptions::new().read(true).write(true).open(dir.join("in"))
        .context("open run fifo")?;
    let mut f = tokio::fs::File::from_std(f);
    let (tx, mut rx) = mpsc::unbounded_channel::<String>();
    tokio::spawn(async move {
        while let Some(line) = rx.recv().await {
            if f.write_all(line.as_bytes()).await.is_err() || f.write_all(b"\n").await.is_err() {
                break;
            }
            let _ = f.flush().await;
        }
    });
    Ok(tx)
}

/// Runs that hit a usage limit are sent here; main moves them to another account.
pub static LIMITS: std::sync::OnceLock<mpsc::UnboundedSender<RunId>> = std::sync::OnceLock::new();

/// Account slots from herd-account: `default` = ~/.claude, `x` = ~/.claude-x.
/// Only slots that are logged in (have .credentials.json) are returned.
pub fn accounts() -> Vec<(String, std::path::PathBuf)> {
    let home = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let mut v = vec![("default".to_string(), home.join(".claude"))];
    if let Ok(rd) = std::fs::read_dir(&home) {
        let mut extra: Vec<_> = rd
            .flatten()
            .filter_map(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.strip_prefix(".claude-")
                    .map(|a| (a.to_string(), e.path()))
            })
            .collect();
        extra.sort();
        v.extend(extra);
    }
    v.retain(|(_, d)| d.join(".credentials.json").exists());
    v
}

fn account_dir(name: &str) -> Option<std::path::PathBuf> {
    accounts()
        .into_iter()
        .find(|(n, _)| n == name)
        .map(|(_, d)| d)
}

/// Copy a Claude session transcript from one config dir to another so
/// `claude --resume <sid>` works there.
fn copy_session(sid: &str, from: &std::path::Path, to: &std::path::Path) -> Result<()> {
    let projects = from.join("projects");
    for e in std::fs::read_dir(&projects)?.flatten() {
        let f = e.path().join(format!("{sid}.jsonl"));
        if f.exists() {
            let dst = to.join("projects").join(e.file_name());
            std::fs::create_dir_all(&dst)?;
            std::fs::copy(&f, dst.join(format!("{sid}.jsonl")))?;
            return Ok(());
        }
    }
    anyhow::bail!("session {sid} not found under {}", projects.display())
}

pub fn is_limit_text(t: &str) -> bool {
    let t = t.to_lowercase();
    [
        "usage limit",
        "rate limit",
        "limit reached",
        "limit will reset",
        "hit your limit",
        "out of extra usage",
        "429",
    ]
    .iter()
    .any(|k| t.contains(k))
}

pub struct Resume {
    pub session: String,
    pub account: String,
}

#[derive(Default)]
pub struct Runs {
    pub map: Mutex<HashMap<RunId, Arc<Run>>>,
    next: Mutex<RunId>,
}

impl Runs {
    /// Continue `id` on another Claude account. Returns (new run, account).
    pub fn switch_account(
        &self,
        id: RunId,
        to: Option<String>,
        events: broadcast::Sender<ServerMsg>,
    ) -> Result<(Arc<Run>, String)> {
        let old = self.get(id).context("no such run")?;
        let info = old.info.lock().clone();
        anyhow::ensure!(
            info.kind == AgentKind::Claude,
            "account switch is for Claude runs"
        );
        let sid = old
            .claude_session
            .lock()
            .clone()
            .context("run has no Claude session yet")?;
        let accts = accounts();
        let to = match to {
            Some(a) => a,
            None => {
                let i = accts
                    .iter()
                    .position(|(n, _)| *n == old.account)
                    .unwrap_or(0);
                accts
                    .iter()
                    .cycle()
                    .skip(i + 1)
                    .take(accts.len().saturating_sub(1))
                    .map(|(n, _)| n.clone())
                    .next()
                    .context("no other logged-in account: add one with `herd-account add <name>`")?
            }
        };
        anyhow::ensure!(to != old.account, "run is already on account {to}");
        let from_dir = account_dir(&old.account).context("current account dir missing")?;
        let to_dir = account_dir(&to).with_context(|| format!("account {to} is not logged in"))?;
        copy_session(&sid, &from_dir, &to_dir)?;
        old.stop();
        let model = (!info.model.is_empty()).then(|| info.model.clone());
        let new = self.start_with(
            AgentKind::Claude,
            info.role,
            info.cwd.clone(),
            "Continue exactly where you left off.".into(),
            info.task,
            model,
            events,
            Some(Resume {
                session: sid,
                account: to.clone(),
            }),
            None,
        )?;
        new.push(Block::Notice {
            text: format!(
                "Continued from run {id} on account {to} (was {}).",
                old.account
            ),
            error: false,
        });
        old.push(Block::Notice {
            text: format!("Moved to run {} on account {to}.", new.id()),
            error: false,
        });
        Ok((new, to))
    }

    /// Hand `id` to another agent with a briefing built from its transcript.
    pub fn handoff(
        &self,
        id: RunId,
        to: AgentKind,
        note: &str,
        events: broadcast::Sender<ServerMsg>,
    ) -> Result<Arc<Run>> {
        let old = self.get(id).context("no such run")?;
        let info = old.info.lock().clone();
        let brief = briefing(&info, &old.transcript(0), note);
        old.stop();
        let model = (info.kind == to && !info.model.is_empty()).then(|| info.model.clone());
        let new = self.start_with(
            to,
            info.role,
            info.cwd.clone(),
            brief,
            info.task,
            model,
            events,
            None,
            None,
        )?;
        old.push(Block::Notice {
            text: format!("Handed off to {to:?} in run {}.", new.id()),
            error: false,
        });
        Ok(new)
    }

    pub fn list(&self) -> Vec<RunInfo> {
        let mut v: Vec<RunInfo> = self
            .map
            .lock()
            .values()
            .map(|r| r.info.lock().clone())
            .collect();
        v.sort_by_key(|r| r.id);
        v
    }
    pub fn get(&self, id: RunId) -> Option<Arc<Run>> {
        self.map.lock().get(&id).cloned()
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &self,
        kind: AgentKind,
        role: Role,
        cwd: String,
        prompt: String,
        task: Option<TaskId>,
        model: Option<String>,
        events: broadcast::Sender<ServerMsg>,
    ) -> Result<Arc<Run>> {
        self.start_with(kind, role, cwd, prompt, task, model, events, None, None)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start_with(
        &self,
        kind: AgentKind,
        role: Role,
        cwd: String,
        prompt: String,
        task: Option<TaskId>,
        model: Option<String>,
        events: broadcast::Sender<ServerMsg>,
        resume: Option<Resume>,
        account: Option<String>,
    ) -> Result<Arc<Run>> {
        let account = resume
            .as_ref()
            .map(|r| r.account.clone())
            .or(account)
            .unwrap_or_else(|| "default".into());
        let id = {
            let mut n = self.next.lock();
            *n += 1;
            *n
        };
        trust(&cwd);
        let cmd = match kind {
            AgentKind::Claude => {
                let mut c = Command::new("claude");
                c.args([
                    "-p",
                    "--input-format",
                    "stream-json",
                    "--output-format",
                    "stream-json",
                    "--verbose",
                ]);
                c.args(["--permission-prompt-tool", "stdio"]);
                // Leads/workers: a fixed allow/deny policy (~/.config/bramble/agent-settings.json)
                // so ordinary edits, builds and commits in the worktree don't stall on asks.
                let pol = crate::sys::home().join(".config/bramble/agent-settings.json");
                if pol.exists() {
                    c.arg("--settings").arg(&pol);
                }
                if let Some(m) = &model {
                    // "model" or "model@effort" (team profiles)
                    let (m, e) = m.split_once('@').unwrap_or((m.as_str(), ""));
                    c.args(["--model", m]);
                    if !e.is_empty() {
                        c.args(["--effort", e]);
                    }
                }
                if let Some(r) = &resume {
                    c.args(["--resume", &r.session]);
                }
                if account != "default" {
                    c.env(
                        "CLAUDE_CONFIG_DIR",
                        account_dir(&account)
                            .with_context(|| format!("account {account} is not logged in"))?,
                    );
                }
                c
            }
            AgentKind::Agy => {
                let mut c = Command::new("agy");
                // `agy acp` has no --model flag (it exited at once with "flags provided but
                // not defined: -model"); the model is set over ACP after session/new.
                c.arg("acp");
                c
            }
        };
        let dir = runs_dir().join(id.to_string());
        std::fs::create_dir_all(&dir)?;
        mkfifo(&dir.join("in"))?;
        // The holder opens the fifo read+write first so the agent never sees
        // EOF when brambled goes away, then execs the agent on it.
        let program = cmd.as_std().get_program().to_os_string();
        let args: Vec<_> = cmd.as_std().get_args().map(|a| a.to_os_string()).collect();
        let envs: Vec<_> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| (k.to_os_string(), v.map(|v| v.to_os_string())))
            .collect();
        let mut holder = if crate::tmux::scoped() {
            let mut c = Command::new("systemd-run");
            c.args(["--user", "--scope", "--quiet", "--collect", "--unit"])
                .arg(format!("bramble-run-{id}-{}", now()))
                .arg("sh");
            c
        } else {
            Command::new("sh")
        };
        holder
            .arg("-c")
            .arg(r#"d=$1; shift; exec 3<>"$d/in" <"$d/in" >>"$d/out.log" 2>>"$d/err.log"; exec "$@""#)
            .arg("bramble-run")
            .arg(&dir)
            .arg(program)
            .args(args);
        for (k, v) in envs {
            match v {
                Some(v) => holder.env(k, v),
                None => holder.env_remove(k),
            };
        }
        holder
            .current_dir(&cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .env("BRAMBLE_RUN", &dir)
            .env_remove("HERDR_ENV")
            .env_remove("CLAUDECODE")
            .process_group(0);
        let stdin_tx = stdin_writer(&dir)?;
        let mut child: Child = holder.spawn().with_context(|| format!("start {kind:?}"))?;
        let pid = child.id();
        {
            let dir = dir.clone();
            tokio::spawn(async move {
                // Reap it while it's ours, and leave the exit code for a later replay.
                if let Ok(st) = child.wait().await {
                    let _ = std::fs::write(dir.join("exit"), st.code().unwrap_or(-1).to_string());
                }
            });
        }
        let title: String = prompt
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(80)
            .collect();
        let run = Arc::new(Run {
            info: Mutex::new(RunInfo {
                id,
                kind,
                role,
                task,
                cwd: cwd.clone(),
                title,
                status: AgentStatus::Working,
                model: model.unwrap_or_default(),
                activity: "starting".into(),
                cost_usd: 0.0,
                blocks: 0,
                started_at: now(),
                alive: true,
            }),
            blocks: Mutex::new(Vec::new()),
            stdin: stdin_tx,
            pending: Mutex::new(HashMap::new()),
            tools: Mutex::new(HashMap::new()),
            acp_session: Mutex::new(None),
            rpc: Mutex::new(10),
            queued: Mutex::new(Vec::new()),
            turn_started: Mutex::new(None),
            streaming: Mutex::new(false),
            pid,
            events: events.clone(),
            claude_session: Mutex::new(resume.as_ref().map(|r| r.session.clone())),
            account: account.clone(),
            limited: Mutex::new(false),
            dir: dir.clone(),
            replaying: AtomicBool::new(false),
            offset: AtomicU64::new(0),
            answered: Mutex::new(HashMap::new()),
        });
        let meta = Meta { info: run.info.lock().clone(), account, pid };
        std::fs::write(dir.join("meta.json"), serde_json::to_vec(&meta)?)?;
        self.map.lock().insert(id, run.clone());
        tokio::spawn(follow(run.clone(), kind, Vec::new()));

        match kind {
            AgentKind::Claude => {
                run.send(json!({"type":"control_request","request_id":"init","request":{"subtype":"initialize"}}));
                run.prompt(prompt);
            }
            AgentKind::Agy => {
                run.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
                    "protocolVersion":1,
                    "clientCapabilities":{"fs":{"readTextFile":false,"writeTextFile":false},"terminal":false},
                    "clientInfo":{"name":"brambled","version":env!("CARGO_PKG_VERSION")}}}));
                run.send(json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":cwd,"mcpServers":[]}}));
                run.queued.lock().push(prompt);
                run.push(Block::User {
                    text: run.queued.lock()[0].clone(),
                });
            }
        }
        let _ = events.send(ServerMsg::Runs(self.list()));
        Ok(run)
    }
}

/// Read out.log from the start, feeding the run; then keep following it
/// until the agent process is gone. `ctl` holds prompts to re-insert by offset.
async fn follow(run: Arc<Run>, kind: AgentKind, ctl: Vec<Ctl>) {
    use tokio::io::AsyncReadExt;
    let path = run.dir.join("out.log");
    let mut users: std::collections::VecDeque<(u64, String)> = ctl
        .into_iter()
        .filter_map(|c| match c {
            Ctl::User { at, user } => Some((at, user)),
            _ => None,
        })
        .collect();
    let mut file = loop {
        match tokio::fs::File::open(&path).await {
            Ok(f) => break Some(f),
            Err(_) if run.pid.is_some_and(|p| run_alive(p, &run.dir)) => {
                tokio::time::sleep(std::time::Duration::from_millis(100)).await
            }
            Err(_) => break None,
        }
    };
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    let mut gone = false;
    let replay_user = |run: &Run, text: String| {
        run.push(Block::User { text });
        run.begin_turn();
    };
    loop {
        let n = match file.as_mut() {
            Some(f) => f.read(&mut chunk).await.unwrap_or(0),
            None => 0,
        };
        if n > 0 {
            buf.extend_from_slice(&chunk[..n]);
            while let Some(nl) = buf.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = buf.drain(..=nl).collect();
                let off = run.offset.load(Ordering::Relaxed);
                while users.front().is_some_and(|(at, _)| *at <= off) {
                    let (_, t) = users.pop_front().unwrap();
                    replay_user(&run, t);
                }
                run.offset.fetch_add(line.len() as u64, Ordering::Relaxed);
                if let Ok(v) = serde_json::from_slice::<Value>(&line) {
                    match kind {
                        AgentKind::Claude => run.on_claude(v),
                        AgentKind::Agy => run.on_acp(v),
                    }
                }
            }
            continue;
        }
        // At the end of what's written so far.
        if run.replaying.swap(false, Ordering::Relaxed) {
            for (_, t) in users.drain(..) {
                replay_user(&run, t);
            }
        }
        let alive = run.pid.is_some_and(|p| run_alive(p, &run.dir));
        if !alive {
            // One more pass in case it wrote just before exiting.
            if gone {
                break;
            }
            gone = true;
            continue;
        }
        tokio::time::sleep(std::time::Duration::from_millis(80)).await;
    }
    let code: Option<i32> = std::fs::read_to_string(run.dir.join("exit"))
        .ok()
        .and_then(|s| s.trim().parse().ok());
    if code.is_some_and(|c| c != 0) {
        let err = std::fs::read_to_string(run.dir.join("err.log")).unwrap_or_default();
        let tail: Vec<&str> = err.lines().rev().take(20).collect();
        if !tail.is_empty() {
            run.push(Block::Notice {
                text: tail.into_iter().rev().collect::<Vec<_>>().join("\n"),
                error: true,
            });
        }
    }
    run.pending.lock().clear();
    run.set(|i| {
        i.alive = false;
        i.status = AgentStatus::Idle;
        i.activity.clear();
    });
}

impl Runs {
    /// Pick up the runs a previous brambled started: live ones keep running
    /// (we reattach to their fifo and output), dead ones come back as history.
    /// Journals of runs that ended over a week ago are deleted.
    pub fn load(&self, events: broadcast::Sender<ServerMsg>) {
        let Ok(rd) = std::fs::read_dir(runs_dir()) else {
            return;
        };
        let mut metas: Vec<(PathBuf, Meta)> = Vec::new();
        for e in rd.flatten() {
            let dir = e.path();
            let Some(m) = std::fs::read(dir.join("meta.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<Meta>(&b).ok())
            else {
                continue;
            };
            let alive = m.pid.is_some_and(|p| run_alive(p, &dir));
            let age = std::fs::metadata(dir.join("out.log"))
                .or_else(|_| std::fs::metadata(dir.join("meta.json")))
                .and_then(|md| md.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .map(|d| d.as_secs())
                .unwrap_or(0);
            if !alive && age > 7 * 86400 {
                let _ = std::fs::remove_dir_all(&dir);
                continue;
            }
            metas.push((dir, m));
        }
        metas.sort_by_key(|(_, m)| m.info.id);
        for (dir, m) in metas {
            let id = m.info.id;
            let alive = m.pid.is_some_and(|p| run_alive(p, &dir));
            let stdin = if alive { stdin_writer(&dir).ok() } else { None };
            let stdin = stdin.unwrap_or_else(|| mpsc::unbounded_channel().0);
            let kind = m.info.kind;
            let mut info = m.info;
            info.alive = alive;
            info.status = AgentStatus::Idle;
            info.cost_usd = 0.0;
            info.blocks = 0;
            let mut answered = HashMap::new();
            let ctl = read_ctl(&dir);
            for c in &ctl {
                if let Ctl::Answer { key, opt } = c {
                    answered.insert(key.clone(), *opt);
                }
            }
            let run = Arc::new(Run {
                info: Mutex::new(info),
                blocks: Mutex::new(Vec::new()),
                stdin,
                pending: Mutex::new(HashMap::new()),
                tools: Mutex::new(HashMap::new()),
                acp_session: Mutex::new(None),
                // past any JSON-RPC id the last brambled used
                rpc: Mutex::new(now()),
                queued: Mutex::new(Vec::new()),
                turn_started: Mutex::new(None),
                streaming: Mutex::new(false),
                pid: if alive { m.pid } else { None },
                events: events.clone(),
                claude_session: Mutex::new(None),
                account: m.account,
                limited: Mutex::new(false),
                dir,
                replaying: AtomicBool::new(true),
                offset: AtomicU64::new(0),
                answered: Mutex::new(answered),
            });
            {
                let mut n = self.next.lock();
                *n = (*n).max(id);
            }
            self.map.lock().insert(id, run.clone());
            tokio::spawn(follow(run, kind, ctl));
        }
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn trim(s: &str, max: usize) -> String {
    if s.len() <= max {
        return s.to_string();
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}\n… ({} more bytes)", &s[..end], s.len() - end)
}

fn short_path(p: &str, cwd: &str) -> String {
    p.strip_prefix(cwd)
        .map(|r| r.trim_start_matches('/').to_string())
        .filter(|r| !r.is_empty())
        .unwrap_or_else(|| p.to_string())
}

impl Run {
    pub fn id(&self) -> RunId {
        self.info.lock().id
    }

    fn send(&self, v: Value) {
        // While replaying, everything was already sent by the last brambled.
        if !self.replaying.load(Ordering::Relaxed) {
            let _ = self.stdin.send(v.to_string());
        }
    }

    fn log_user(&self, text: &str) {
        append_ctl(&self.dir, &Ctl::User { at: self.offset.load(Ordering::Relaxed), user: text.into() });
    }

    /// An Ask that was already answered before a restart: mark it, don't wait on it.
    /// Auto-allow a just-asked permission question if auto is on for this run (never on replay).
    fn auto_answer(&self, idx: u32, opt: u8) {
        if self.replaying.load(Ordering::Relaxed) || !auto::on(self.id()) {
            return;
        }
        self.answer(idx, opt);
    }

    fn asks_person(&self, idx: u32) -> bool {
        matches!(self.blocks.lock().get(idx as usize), Some(Block::Ask { title, .. }) if title.contains("AskUserQuestion") || title.contains("ExitPlanMode"))
    }

    /// Auto-allow every open permission question (when auto is switched on).
    pub fn auto_answer_open(&self) {
        if !auto::on(self.id()) {
            return;
        }
        let idxs: Vec<u32> = self.pending.lock().keys().copied().collect();
        for idx in idxs {
            let opt = match self.pending.lock().get(&idx) {
                Some(Pending::Claude { .. }) if !self.asks_person(idx) => Some(0u8),
                Some(Pending::Claude { .. }) => None,
                Some(Pending::Acp { option_ids, .. }) => option_ids.iter().position(|o| o.contains("allow") && !o.contains("always")).or_else(|| option_ids.iter().position(|o| o.contains("allow"))).map(|i| i as u8),
                _ => None,
            };
            if let Some(o) = opt {
                self.answer(idx, o);
            }
        }
    }

    fn pre_answered(&self, idx: u32, key: &str) -> bool {
        let Some(opt) = self.answered.lock().get(key).copied() else {
            return false;
        };
        self.update(idx, |b| {
            if let Block::Ask { answered, .. } = b {
                *answered = Some(opt);
            }
        });
        true
    }

    fn set(&self, f: impl FnOnce(&mut RunInfo)) {
        let info = {
            let mut i = self.info.lock();
            f(&mut i);
            i.blocks = self.blocks.lock().len() as u32;
            i.clone()
        };
        let _ = self.events.send(ServerMsg::RunInfo(info));
    }

    /// Append a block and broadcast it. Returns its index.
    /// Add a notice from outside the run (server events).
    pub fn note(&self, text: String) {
        self.push(Block::Notice { text, error: true });
    }

    pub(crate) fn push(&self, b: Block) -> u32 {
        *self.streaming.lock() = false;
        let idx = {
            let mut bl = self.blocks.lock();
            bl.push(b.clone());
            (bl.len() - 1) as u32
        };
        let _ = self.events.send(ServerMsg::Block {
            run: self.id(),
            index: idx,
            block: b,
        });
        self.set(|_| {});
        idx
    }

    /// Replace block `idx` and broadcast it.
    fn update(&self, idx: u32, f: impl FnOnce(&mut Block)) {
        let b = {
            let mut bl = self.blocks.lock();
            let Some(b) = bl.get_mut(idx as usize) else {
                return;
            };
            f(b);
            b.clone()
        };
        let _ = self.events.send(ServerMsg::Block {
            run: self.id(),
            index: idx,
            block: b,
        });
    }

    pub fn transcript(&self, start: u32) -> Vec<Block> {
        self.blocks
            .lock()
            .iter()
            .skip(start as usize)
            .cloned()
            .collect()
    }

    fn begin_turn(&self) {
        *self.turn_started.lock() = Some(Instant::now());
        self.set(|i| {
            i.status = AgentStatus::Working;
            i.activity = "thinking".into();
        });
    }

    pub fn prompt(&self, text: String) {
        let kind = self.info.lock().kind;
        match kind {
            AgentKind::Claude => {
                self.log_user(&text);
                self.push(Block::User { text: text.clone() });
                self.send(json!({"type":"user","message":{"role":"user","content":text},"parent_tool_use_id":null}));
                self.begin_turn();
            }
            AgentKind::Agy => {
                self.log_user(&text);
                let sid = self.acp_session.lock().clone();
                match sid {
                    Some(sid) => {
                        self.push(Block::User { text: text.clone() });
                        self.acp_prompt(&sid, &text);
                    }
                    None => {
                        self.push(Block::User { text: text.clone() });
                        self.queued.lock().push(text);
                    }
                }
            }
        }
    }

    fn acp_prompt(&self, sid: &str, text: &str) {
        let id = {
            let mut n = self.rpc.lock();
            *n += 1;
            *n
        };
        self.send(
            json!({"jsonrpc":"2.0","id":id,"method":"session/prompt","params":{
            "sessionId":sid,"prompt":[{"type":"text","text":text}]}}),
        );
        self.begin_turn();
    }

    /// v40: Claude Code's permission mode, set live over stream-json. Agy runs have none.
    pub fn set_mode(&self, mode: &str) -> anyhow::Result<()> {
        anyhow::ensure!(MODES.contains(&mode), "mode must be one of {}", MODES.join(", "));
        anyhow::ensure!(self.info.lock().kind == AgentKind::Claude, "only claude runs have permission modes");
        anyhow::ensure!(self.pid.is_some(), "run is not live");
        self.send(json!({"type":"control_request","request_id":format!("mode{}", now()),"request":{"subtype":"set_permission_mode","mode":mode}}));
        self.dir_write("mode", mode);
        Ok(())
    }

    /// Mode last set for this run, if any.
    pub fn mode(&self) -> Option<String> {
        std::fs::read_to_string(self.dir.join("mode")).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    fn dir_write(&self, name: &str, v: &str) {
        let _ = std::fs::write(self.dir.join(name), v);
    }

    pub fn interrupt(&self) {
        match self.info.lock().kind {
            AgentKind::Claude => self.send(json!({"type":"control_request","request_id":format!("int{}", now()),"request":{"subtype":"interrupt"}})),
            AgentKind::Agy => {
                if let Some(sid) = self.acp_session.lock().clone() {
                    self.send(json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":sid}}));
                }
            }
        }
    }

    pub fn stop(&self) {
        // Only the agent's own process group, by exact pid. SIGTERM, then SIGKILL after 5 s
        // if that same run is still alive (claude -p can sit on a tool call and ignore TERM).
        if let Some(pid) = self.pid {
            let me = std::process::id();
            if pid > 1 && pid != me {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGTERM);
                }
                let dir = self.dir.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    if run_alive(pid, &dir) {
                        unsafe {
                            libc::kill(-(pid as i32), libc::SIGKILL);
                        }
                    }
                });
            }
        }
    }

    /// Answer Ask block `idx` with option `opt`.
    pub fn answer(&self, idx: u32, opt: u8) {
        let Some(p) = self.pending.lock().remove(&idx) else {
            return;
        };
        let key = match &p {
            Pending::Claude { request_id, .. } => request_id.clone(),
            Pending::Acp { rpc_id, .. } => rpc_id.to_string(),
        };
        append_ctl(&self.dir, &Ctl::Answer { key, opt });
        match p {
            Pending::Claude {
                request_id,
                input,
                suggestions,
            } => {
                // options: 0 Allow, 1 Allow always, 2 Deny
                let resp = match opt {
                    0 => json!({"behavior":"allow","updatedInput":input}),
                    1 => {
                        json!({"behavior":"allow","updatedInput":input,"updatedPermissions":suggestions})
                    }
                    _ => json!({"behavior":"deny","message":"Denied from bramble."}),
                };
                self.send(json!({"type":"control_response","response":{"subtype":"success","request_id":request_id,"response":resp}}));
            }
            Pending::Acp { rpc_id, option_ids } => {
                let outcome = match option_ids.get(opt as usize) {
                    Some(o) => json!({"outcome":"selected","optionId":o}),
                    None => json!({"outcome":"cancelled"}),
                };
                self.send(json!({"jsonrpc":"2.0","id":rpc_id,"result":{"outcome":outcome}}));
            }
        }
        self.update(idx, |b| {
            if let Block::Ask { answered, .. } = b {
                *answered = Some(opt);
            }
        });
        let still = !self.pending.lock().is_empty();
        self.set(|i| {
            i.status = if still {
                AgentStatus::NeedsYou
            } else {
                AgentStatus::Working
            };
        });
    }

    fn end_turn(&self, cost: Option<f32>) {
        let ms = self
            .turn_started
            .lock()
            .take()
            .map(|t| t.elapsed().as_millis() as u64)
            .unwrap_or(0);
        let c = cost.unwrap_or(0.0);
        self.push(Block::TurnEnd {
            cost_usd: c,
            duration_ms: ms,
        });
        self.set(|i| {
            i.cost_usd += c;
            i.status = AgentStatus::Idle;
            i.activity.clear();
        });
    }

    // ---------------- Claude stream-json ----------------

    fn on_claude(&self, v: Value) {
        if let Some(sid) = v["session_id"].as_str() {
            let mut cs = self.claude_session.lock();
            if cs.as_deref() != Some(sid) {
                *cs = Some(sid.to_string());
            }
        }
        match v["type"].as_str().unwrap_or("") {
            "system" if v["subtype"] == "init" => {
                if let Some(m) = v["model"].as_str() {
                    self.set(|i| i.model = m.to_string());
                }
            }
            "assistant" => {
                let Some(content) = v["message"]["content"].as_array() else {
                    return;
                };
                for c in content {
                    match c["type"].as_str().unwrap_or("") {
                        "text" => {
                            let t = c["text"].as_str().unwrap_or("").to_string();
                            if !t.trim().is_empty() {
                                self.push(Block::Text { text: t });
                            }
                        }
                        "thinking" => {
                            let t = c["thinking"].as_str().unwrap_or("").to_string();
                            if !t.trim().is_empty() {
                                self.push(Block::Thinking { text: t });
                            }
                        }
                        "tool_use" => {
                            let name = c["name"].as_str().unwrap_or("tool");
                            if name == "ToolSearch" {
                                continue; // plumbing, not work
                            }
                            let cwd = self.info.lock().cwd.clone();
                            let (kind, title, detail, diff) =
                                describe_claude_tool(name, &c["input"], &cwd);
                            self.set(|i| i.activity = title.clone());
                            let idx = self.push(Block::Tool {
                                id: c["id"].as_str().unwrap_or("").into(),
                                kind,
                                title,
                                detail,
                                state: ToolState::Running,
                                output: String::new(),
                                diff,
                            });
                            self.tools
                                .lock()
                                .insert(c["id"].as_str().unwrap_or("").to_string(), idx);
                        }
                        _ => {}
                    }
                }
            }
            "user" => {
                let Some(content) = v["message"]["content"].as_array() else {
                    return;
                };
                for c in content {
                    if c["type"] != "tool_result" {
                        continue;
                    }
                    let id = c["tool_use_id"].as_str().unwrap_or("");
                    let Some(idx) = self.tools.lock().get(id).copied() else {
                        continue;
                    };
                    let failed = c["is_error"].as_bool().unwrap_or(false);
                    let out = match &c["content"] {
                        Value::String(s) => s.clone(),
                        Value::Array(a) => a
                            .iter()
                            .filter_map(|x| x["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                        _ => String::new(),
                    };
                    self.update(idx, |b| {
                        if let Block::Tool { state, output, .. } = b {
                            *state = if failed {
                                ToolState::Failed
                            } else {
                                ToolState::Done
                            };
                            *output = trim(&out, OUTPUT_MAX);
                        }
                    });
                }
            }
            "control_request" => {
                let req = &v["request"];
                if req["subtype"] != "can_use_tool" {
                    // Answer anything else so the CLI never hangs on us.
                    self.send(json!({"type":"control_response","response":{"subtype":"error","request_id":v["request_id"],"error":"unsupported"}}));
                    return;
                }
                let name = req["tool_name"].as_str().unwrap_or("tool");
                let cwd = self.info.lock().cwd.clone();
                let (_, title, detail, _) = describe_claude_tool(name, &req["input"], &cwd);
                let idx = self.push(Block::Ask {
                    title: format!("Allow: {title}?"),
                    detail,
                    options: vec!["Allow".into(), "Always allow".into(), "Deny".into()],
                    answered: None,
                });
                if self.pre_answered(idx, v["request_id"].as_str().unwrap_or("")) {
                    return;
                }
                self.pending.lock().insert(
                    idx,
                    Pending::Claude {
                        request_id: v["request_id"].as_str().unwrap_or("").into(),
                        input: req["input"].clone(),
                        suggestions: req
                            .get("permission_suggestions")
                            .cloned()
                            .unwrap_or(json!([])),
                    },
                );
                self.set(|i| i.status = AgentStatus::NeedsYou);
                // questions for a person (ask / approve a plan) are never auto-answered
                if !matches!(name, "AskUserQuestion" | "ExitPlanMode") {
                    self.auto_answer(idx, 0);
                }
            }
            "result" => {
                let cost = v["total_cost_usd"].as_f64().map(|c| c as f32);
                // total_cost_usd is cumulative for the process: store the delta.
                let prev = self.info.lock().cost_usd;
                self.end_turn(cost.map(|c| (c - prev).max(0.0)));
                if v["is_error"].as_bool().unwrap_or(false) {
                    if let Some(r) = v["result"].as_str() {
                        self.push(Block::Notice {
                            text: r.into(),
                            error: true,
                        });
                        if is_limit_text(r) && !self.replaying.load(Ordering::Relaxed) && !std::mem::replace(&mut *self.limited.lock(), true) {
                            if let Some(tx) = LIMITS.get() {
                                let _ = tx.send(self.id());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // ---------------- ACP (agy) ----------------

    fn on_acp(&self, v: Value) {
        if let Some(method) = v["method"].as_str() {
            let params = &v["params"];
            if v.get("id").is_some() {
                // A request from the agent.
                if method == "session/request_permission" {
                    let tc = &params["toolCall"];
                    let opts = params["options"].as_array().cloned().unwrap_or_default();
                    let idx = self.push(Block::Ask {
                        title: tc["title"].as_str().unwrap_or("Permission").to_string(),
                        detail: acp_detail(tc),
                        options: opts
                            .iter()
                            .map(|o| o["name"].as_str().unwrap_or("?").to_string())
                            .collect(),
                        answered: None,
                    });
                    if self.pre_answered(idx, &v["id"].to_string()) {
                        return;
                    }
                    self.pending.lock().insert(
                        idx,
                        Pending::Acp {
                            rpc_id: v["id"].clone(),
                            option_ids: opts
                                .iter()
                                .map(|o| o["optionId"].as_str().unwrap_or("").to_string())
                                .collect(),
                        },
                    );
                    self.set(|i| i.status = AgentStatus::NeedsYou);
                    // allow_once if offered, else the first allow_* option
                    let pick = opts.iter().position(|o| o["kind"] == "allow_once")
                        .or_else(|| opts.iter().position(|o| o["kind"].as_str().is_some_and(|k| k.starts_with("allow"))));
                    if let Some(i) = pick {
                        self.auto_answer(idx, i as u8);
                    }
                } else {
                    self.send(json!({"jsonrpc":"2.0","id":v["id"],"error":{"code":-32601,"message":"not supported by bramble"}}));
                }
                return;
            }
            if method == "session/update" {
                self.on_acp_update(&params["update"]);
            }
            return;
        }
        // A response to one of ours.
        if let Some(err) = v.get("error") {
            let msg = err["message"].as_str().unwrap_or("agent error").to_string();
            if v["id"] == 3 {
                // set_model refused: keep going on agy's default model, the prompt is already queued.
                self.push(Block::Notice { text: format!("model not set, using agy's default: {msg}"), error: true });
                return;
            }
            self.push(Block::Notice {
                text: msg,
                error: true,
            });
            if self.info.lock().status == AgentStatus::Working {
                self.end_turn(None);
            }
            return;
        }
        let res = &v["result"];
        if v["id"] == 2 {
            if let Some(sid) = res["sessionId"].as_str() {
                *self.acp_session.lock() = Some(sid.to_string());
                if let Some(m) = agy_model(&self.info.lock().model) {
                    self.send(json!({"jsonrpc":"2.0","id":3,"method":"session/set_model","params":{"sessionId":sid,"modelId":m}}));
                }
                let q: Vec<String> = std::mem::take(&mut *self.queued.lock());
                // The first queued prompt was already shown as a User block.
                for t in q {
                    self.acp_prompt(sid, &t);
                }
            }
        } else if res.get("stopReason").is_some() {
            self.end_turn(None);
        }
    }

    fn on_acp_update(&self, u: &Value) {
        let text_of = |u: &Value| u["content"]["text"].as_str().unwrap_or("").to_string();
        match u["sessionUpdate"].as_str().unwrap_or("") {
            k @ ("agent_message_chunk" | "agent_thought_chunk") => {
                let chunk = text_of(u);
                if chunk.is_empty() {
                    return;
                }
                let thought = k == "agent_thought_chunk";
                let streaming = *self.streaming.lock();
                let last = self.blocks.lock().len().checked_sub(1);
                let same = streaming
                    && last
                        .map(|i| {
                            matches!(
                                (&self.blocks.lock()[i], thought),
                                (Block::Text { .. }, false) | (Block::Thinking { .. }, true)
                            )
                        })
                        .unwrap_or(false);
                if same {
                    self.update(last.unwrap() as u32, |b| match b {
                        Block::Text { text } | Block::Thinking { text } => text.push_str(&chunk),
                        _ => {}
                    });
                } else {
                    self.push(if thought {
                        Block::Thinking { text: chunk }
                    } else {
                        Block::Text { text: chunk }
                    });
                    *self.streaming.lock() = true;
                }
                if thought {
                    self.set(|i| i.activity = "thinking".into());
                }
            }
            "tool_call" => {
                let id = u["toolCallId"].as_str().unwrap_or("").to_string();
                let title = u["title"].as_str().unwrap_or("tool").to_string();
                let kind = u["kind"].as_str().unwrap_or("other").to_string();
                let (output, diff) = acp_content(u);
                self.set(|i| i.activity = title.clone());
                let idx = self.push(Block::Tool {
                    id: id.clone(),
                    kind,
                    title,
                    detail: acp_detail(u),
                    state: acp_state(u),
                    output,
                    diff,
                });
                self.tools.lock().insert(id, idx);
            }
            "tool_call_update" => {
                let id = u["toolCallId"].as_str().unwrap_or("");
                let Some(idx) = self.tools.lock().get(id).copied() else {
                    return;
                };
                let (out, d) = acp_content(u);
                let st = u.get("status").map(|_| acp_state(u));
                let t = u["title"].as_str().map(String::from);
                self.update(idx, |b| {
                    if let Block::Tool {
                        state,
                        output,
                        diff,
                        title,
                        ..
                    } = b
                    {
                        if let Some(s) = st {
                            *state = s;
                        }
                        if !out.is_empty() {
                            *output = out;
                        }
                        if d.is_some() {
                            *diff = d;
                        }
                        if let Some(t) = t {
                            *title = t;
                        }
                    }
                });
            }
            "plan" => {
                let items: Vec<PlanItem> = u["entries"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .map(|e| PlanItem {
                                text: e["content"].as_str().unwrap_or("").into(),
                                state: e["status"].as_str().unwrap_or("pending").into(),
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                let last_plan = self
                    .blocks
                    .lock()
                    .iter()
                    .rposition(|b| matches!(b, Block::Plan { .. }));
                match last_plan {
                    Some(i) => self.update(i as u32, |b| *b = Block::Plan { items }),
                    None => {
                        self.push(Block::Plan { items });
                    }
                }
            }
            _ => {}
        }
    }
}

fn acp_state(u: &Value) -> ToolState {
    match u["status"].as_str().unwrap_or("") {
        "completed" => ToolState::Done,
        "failed" => ToolState::Failed,
        _ => ToolState::Running,
    }
}

fn acp_detail(tc: &Value) -> String {
    if let Some(l) = tc["locations"].as_array().and_then(|a| a.first()) {
        if let Some(p) = l["path"].as_str() {
            return p.to_string();
        }
    }
    match &tc["rawInput"] {
        Value::Null => String::new(),
        Value::String(s) => trim(s, 300),
        v => [
            "CommandLine",
            "command",
            "AbsolutePath",
            "file_path",
            "path",
            "Query",
            "query",
            "url",
            "Url",
            "toolSummary",
        ]
        .iter()
        .find_map(|k| v.get(*k).and_then(|c| c.as_str()))
        .map(|s| trim(s, 600))
        .unwrap_or_else(|| trim(&v.to_string(), 300)),
    }
}

fn acp_content(u: &Value) -> (String, Option<FileDiff>) {
    let mut out = String::new();
    let mut diff = None;
    for c in u["content"].as_array().into_iter().flatten() {
        match c["type"].as_str().unwrap_or("") {
            "diff" => {
                diff = Some(make_diff(
                    c["path"].as_str().unwrap_or(""),
                    c["oldText"].as_str().unwrap_or(""),
                    c["newText"].as_str().unwrap_or(""),
                ));
            }
            "content" => {
                if let Some(t) = c["content"]["text"].as_str() {
                    out.push_str(t);
                }
            }
            _ => {}
        }
    }
    (trim(&out, OUTPUT_MAX), diff)
}

/// (kind, title, detail, diff) for one Claude tool call.
fn describe_claude_tool(
    name: &str,
    input: &Value,
    cwd: &str,
) -> (String, String, String, Option<FileDiff>) {
    let s = |k: &str| input[k].as_str().unwrap_or("").to_string();
    let path = short_path(&s("file_path"), cwd);
    match name {
        "Read" => ("read".into(), format!("Read {path}"), String::new(), None),
        "Write" => (
            "write".into(),
            format!("Write {path}"),
            String::new(),
            Some(make_diff(&path, "", &s("content"))),
        ),
        "Edit" => (
            "edit".into(),
            format!("Edit {path}"),
            String::new(),
            Some(make_diff(&path, &s("old_string"), &s("new_string"))),
        ),
        "MultiEdit" => ("edit".into(), format!("Edit {path}"), String::new(), None),
        "Bash" => {
            let d = s("description");
            let title = if d.is_empty() {
                "Run command".to_string()
            } else {
                d
            };
            ("bash".into(), title, trim(&s("command"), 600), None)
        }
        "Grep" => (
            "search".into(),
            format!("Search {}", s("pattern")),
            s("path"),
            None,
        ),
        "Glob" => (
            "search".into(),
            format!("Find {}", s("pattern")),
            s("path"),
            None,
        ),
        "WebFetch" => ("fetch".into(), "Fetch page".into(), s("url"), None),
        "WebSearch" => (
            "fetch".into(),
            format!("Search web: {}", s("query")),
            String::new(),
            None,
        ),
        "Task" | "Agent" => (
            "task".into(),
            format!("Subagent: {}", s("description")),
            String::new(),
            None,
        ),
        "TodoWrite" => ("plan".into(), "Update plan".into(), String::new(), None),
        _ => (
            "other".into(),
            name.to_string(),
            trim(&input.to_string(), 300),
            None,
        ),
    }
}

/// Line diff of two texts, as hunks with 3 lines of context.
pub fn make_diff(path: &str, old: &str, new: &str) -> FileDiff {
    let d = similar::TextDiff::from_lines(old, new);
    let mut hunks = Vec::new();
    let (mut added, mut removed) = (0, 0);
    for g in d.grouped_ops(3) {
        let mut lines = Vec::new();
        for op in &g {
            for ch in d.iter_changes(op) {
                let tag = match ch.tag() {
                    similar::ChangeTag::Equal => ' ',
                    similar::ChangeTag::Insert => {
                        added += 1;
                        '+'
                    }
                    similar::ChangeTag::Delete => {
                        removed += 1;
                        '-'
                    }
                };
                lines.push((tag, ch.value().trim_end_matches('\n').to_string()));
            }
        }
        let first = &g[0];
        hunks.push(Hunk {
            header: format!(
                "@@ -{} +{} @@",
                first.old_range().start + 1,
                first.new_range().start + 1
            ),
            lines,
        });
    }
    FileDiff {
        path: path.to_string(),
        added,
        removed,
        hunks,
    }
}

/// A self-contained briefing for the next agent: goal, recent work, git state.
pub fn briefing(info: &RunInfo, blocks: &[Block], note: &str) -> String {
    const CAP: usize = 12_000;
    let goal = blocks
        .iter()
        .find_map(|b| match b {
            Block::User { text, .. } => Some(text.clone()),
            _ => None,
        })
        .unwrap_or_else(|| info.title.clone());
    let mut log: Vec<String> = Vec::new();
    for b in blocks.iter().rev() {
        let line = match b {
            Block::User { text, .. } => format!("USER: {text}"),
            Block::Text { text, .. } => format!("AGENT: {text}"),
            Block::Tool { title, state, .. } => format!("TOOL {state:?}: {title}"),
            Block::Notice { text, .. } => format!("NOTE: {text}"),
            _ => continue,
        };
        log.push(line);
        if log.iter().map(|l| l.len()).sum::<usize>() > CAP {
            break;
        }
    }
    log.reverse();
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .args(args)
            .current_dir(&info.cwd)
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .unwrap_or_default()
    };
    let status = git(&["status", "--short", "--branch"]);
    let stat = git(&["diff", "--stat", "HEAD"]);
    let mut out = format!(
        "You are taking over a task from another coding agent ({:?}) in {}.\n\n## Goal\n{goal}\n",
        info.kind, info.cwd
    );
    if !note.trim().is_empty() {
        out += &format!("\n## Note from the person handing off\n{note}\n");
    }
    out += &format!(
        "\n## What happened so far (most recent last)\n{}\n",
        trim(&log.join("\n"), CAP)
    );
    if !status.is_empty() {
        out += &format!("\n## git status\n```\n{status}\n```\n");
    }
    if !stat.is_empty() {
        out += &format!("\n## Uncommitted changes\n```\n{stat}\n```\n");
    }
    out += "\nRead the changed files first, then continue the goal. Do not redo finished work.";
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_text() {
        assert!(is_limit_text("Claude AI usage limit reached|1764600000"));
        assert!(is_limit_text("You've hit your limit · resets 5pm"));
        assert!(!is_limit_text("error: file not found"));
    }

    #[test]
    fn briefing_has_goal_log_note() {
        let info = RunInfo {
            id: 1,
            kind: AgentKind::Claude,
            role: Role::Solo,
            task: None,
            cwd: "/nonexistent".into(),
            title: "t".into(),
            status: AgentStatus::Idle,
            model: String::new(),
            activity: String::new(),
            cost_usd: 0.0,
            blocks: 0,
            started_at: 0,
            alive: true,
        };
        let blocks = vec![
            Block::User {
                text: "fix the parser".into(),
            },
            Block::Tool {
                id: "a".into(),
                kind: "edit".into(),
                title: "Edit src/p.rs".into(),
                detail: String::new(),
                state: ToolState::Done,
                output: String::new(),
                diff: None,
            },
        ];
        let b = briefing(&info, &blocks, "tests still fail");
        assert!(
            b.contains("fix the parser")
                && b.contains("Edit src/p.rs")
                && b.contains("tests still fail")
        );
    }
}

/// v39: a model string from a client, "model" or "model@effort". Only plain model-name
/// characters; effort must be one Claude Code knows. Anything else is dropped (default model).
pub fn clean_model(m: Option<String>) -> Option<String> {
    let m = m?.trim().to_string();
    let (name, effort) = m.split_once('@').unwrap_or((m.as_str(), ""));
    let ok = |s: &str| !s.is_empty() && s.len() <= 64 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-:".contains(c)) && !s.starts_with('-');
    if !ok(name) {
        return None;
    }
    if effort.is_empty() {
        return Some(name.to_string());
    }
    if !EFFORTS.contains(&effort) {
        return Some(name.to_string());
    }
    Some(format!("{name}@{effort}"))
}

/// agy model id for ACP session/set_model: "gemini-4-neon@high" → "gemini-4-neon-high";
/// a full id ("gemini-4-neon-high") passes through. Empty → agy's default.
fn agy_model(m: &str) -> Option<String> {
    let m = m.trim();
    if m.is_empty() {
        return None;
    }
    Some(match m.split_once('@') {
        Some((n, e)) if !e.is_empty() && !n.ends_with(&format!("-{e}")) => format!("{n}-{e}"),
        Some((n, _)) => n.to_string(),
        None => m.to_string(),
    })
}

pub const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];

/// v39: mark `dir` trusted for Claude Code (~/.claude.json projects.<dir>.hasTrustDialogAccepted),
/// so a session started there doesn't stop on the "trust this folder?" screen. Only under ~/work.
pub fn trust(dir: &str) {
    let home = crate::sys::home();
    let work = home.join("work");
    let d = std::path::Path::new(dir);
    let Ok(d) = d.canonicalize() else { return };
    if !d.starts_with(&work) {
        return;
    }
    let f = home.join(".claude.json");
    let _l = TRUST_LOCK.lock();
    let Ok(txt) = std::fs::read_to_string(&f) else { return };
    let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&txt) else { return };
    let key = d.to_string_lossy().to_string();
    let projects = &mut v["projects"];
    if !projects.is_object() {
        *projects = serde_json::json!({});
    }
    let p = &mut projects[&key];
    if p.get("hasTrustDialogAccepted").and_then(|x| x.as_bool()) == Some(true) {
        return;
    }
    if !p.is_object() {
        *p = serde_json::json!({});
    }
    p["hasTrustDialogAccepted"] = serde_json::json!(true);
    let tmp = f.with_extension("json.bramble-tmp");
    if let Ok(out) = serde_json::to_string_pretty(&v) {
        if std::fs::write(&tmp, out).is_ok() {
            let _ = std::fs::rename(&tmp, &f);
        }
    }
}
pub const MODES: [&str; 4] = ["default", "acceptEdits", "plan", "bypassPermissions"];

static TRUST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
mod model_tests {
    #[test]
    fn agy_models() {
        assert_eq!(super::agy_model("gemini-4-neon@high").as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(super::agy_model("gemini-4-neon-high").as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(super::agy_model("gemini-4-neon-high@high").as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(super::agy_model(""), None);
    }
    #[test]
    fn clean() {
        use super::clean_model as c;
        assert_eq!(c(Some("claude-opus-5-5@high".into())).as_deref(), Some("claude-opus-5-5@high"));
        assert_eq!(c(Some("sonnet@bogus".into())).as_deref(), Some("sonnet"));
        assert_eq!(c(Some("--dangerously-skip-permissions".into())), None);
        assert_eq!(c(Some("a b".into())), None);
        assert_eq!(c(None), None);
    }
}
