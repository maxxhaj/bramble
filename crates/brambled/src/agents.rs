//! Agents as structured runs, not terminals.
//!
//! Claude Code is driven through its stream-json protocol (the same one the
//! Agent SDK uses, with `--permission-prompt-tool stdio`), Antigravity through
//! ACP (`agy acp`). Both are reduced to one transcript of `Block`s that every
//! device draws natively. Official CLIs and logins only; nothing is proxied.

use std::collections::HashMap;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use bramble_proto::{
    AgentKind, AgentStatus, Block, FileDiff, Hunk, PlanItem, Role, RunId, RunInfo, ServerMsg,
    TaskId, ToolState,
};
use parking_lot::Mutex;
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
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
}

#[derive(Default)]
pub struct Runs {
    pub map: Mutex<HashMap<RunId, Arc<Run>>>,
    next: Mutex<RunId>,
}

impl Runs {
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
        let id = {
            let mut n = self.next.lock();
            *n += 1;
            *n
        };
        let mut cmd = match kind {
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
                if let Some(m) = &model {
                    c.args(["--model", m]);
                }
                c
            }
            AgentKind::Agy => {
                let mut c = Command::new("agy");
                c.arg("acp");
                c
            }
        };
        cmd.current_dir(&cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env_remove("HERDR_ENV")
            .env_remove("CLAUDECODE")
            .process_group(0)
            .kill_on_drop(true);
        let mut child: Child = cmd.spawn().with_context(|| format!("start {kind:?}"))?;
        let pid = child.id();
        let (stdin_tx, mut stdin_rx) = mpsc::unbounded_channel::<String>();
        let mut stdin = child.stdin.take().context("stdin")?;
        tokio::spawn(async move {
            while let Some(line) = stdin_rx.recv().await {
                if stdin.write_all(line.as_bytes()).await.is_err()
                    || stdin.write_all(b"\n").await.is_err()
                {
                    break;
                }
                let _ = stdin.flush().await;
            }
        });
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
        });
        self.map.lock().insert(id, run.clone());

        let stdout = child.stdout.take().context("stdout")?;
        let stderr = child.stderr.take().context("stderr")?;
        {
            let run = run.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stdout).lines();
                while let Ok(Some(l)) = lines.next_line().await {
                    let Ok(v) = serde_json::from_str::<Value>(&l) else {
                        continue;
                    };
                    match kind {
                        AgentKind::Claude => run.on_claude(v),
                        AgentKind::Agy => run.on_acp(v),
                    }
                }
            });
        }
        {
            let run = run.clone();
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                let mut tail = Vec::new();
                while let Ok(Some(l)) = lines.next_line().await {
                    tail.push(l);
                    if tail.len() > 20 {
                        tail.remove(0);
                    }
                }
                let status = child.wait().await.ok();
                let ok = status.map(|s| s.success()).unwrap_or(false);
                if !ok && !tail.is_empty() {
                    run.push(Block::Notice {
                        text: tail.join("\n"),
                        error: true,
                    });
                }
                run.set(|i| {
                    i.alive = false;
                    i.status = AgentStatus::Idle;
                    i.activity.clear();
                });
            });
        }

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
        let _ = self.stdin.send(v.to_string());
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
    fn push(&self, b: Block) -> u32 {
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
                self.push(Block::User { text: text.clone() });
                self.send(json!({"type":"user","message":{"role":"user","content":text},"parent_tool_use_id":null}));
                self.begin_turn();
            }
            AgentKind::Agy => {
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
        // Only the agent's own process group, by exact pid.
        if let Some(pid) = self.pid {
            let me = std::process::id();
            if pid > 1 && pid != me {
                unsafe {
                    libc::kill(-(pid as i32), libc::SIGTERM);
                }
            }
        }
    }

    /// Answer Ask block `idx` with option `opt`.
    pub fn answer(&self, idx: u32, opt: u8) {
        let Some(p) = self.pending.lock().remove(&idx) else {
            return;
        };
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
