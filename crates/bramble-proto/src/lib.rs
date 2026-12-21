//! Wire protocol shared by brambled and every client.
//!
//! Framing: `u32 LE length` + `u8 flags` + payload. Payload is postcard; if
//! flags & 1 it is zstd-compressed first. The server sends *state*, never
//! pixels: session lists, and screen frames as changed rows since the last
//! frame this client received (mosh-style: always the newest state).

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// ALPN for the QUIC (iroh) transport. The stream carries the same frames as the unix socket.
pub const ALPN: &[u8] = b"bramble/1";
/// Port tunnel (paired devices only): every bi stream starts with the VM
/// port as 2 big-endian bytes, then carries raw TCP to 127.0.0.1:<port>.
pub const ALPN_FWD: &[u8] = b"bramble-fwd/1";

pub const VERSION: u16 = 41;
/// Oldest client version the server still talks to. v5/v6 only appended
/// variants, and newer server messages go only to clients that can decode them.
pub const MIN_VERSION: u16 = 4;
pub const MAX_FRAME: usize = 16 << 20;
const COMPRESS_OVER: usize = 512;

pub type SessionId = u32;

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceKind {
    Desktop,
    Phone,
    Cli,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ClientMsg {
    Hello {
        version: u16,
        device: String,
        kind: DeviceKind,
    },
    /// Start receiving frames for a session. The first frame is a full snapshot.
    Subscribe {
        session: SessionId,
    },
    Unsubscribe {
        session: SessionId,
    },
    Input {
        session: SessionId,
        data: Vec<u8>,
    },
    /// The sending device becomes the size owner of this session.
    Resize {
        session: SessionId,
        cols: u16,
        rows: u16,
    },
    /// View history: `offset` lines above the live bottom (0 = live).
    /// Per subscription; the server clamps it and keeps the view anchored
    /// while new output arrives, so reading never jumps.
    Scroll {
        session: SessionId,
        offset: u32,
    },
    Spawn {
        name: String,
        cwd: Option<String>,
        cmd: Vec<String>,
    },
    Kill {
        session: SessionId,
    },
    ListSessions,
    Ping(u64),
    /// Save the Field layout (whole set of cards); broadcast to every device.
    SetLayout(Vec<Card>),

    // ---- agents (structured, drawn natively; no terminal) ----
    /// Start an agent run in `cwd` with a first prompt.
    StartRun {
        kind: AgentKind,
        cwd: String,
        prompt: String,
        task: Option<TaskId>,
        model: Option<String>,
    },
    /// Receive this run's transcript: a full `Transcript`, then `Block`s.
    OpenRun {
        run: RunId,
    },
    CloseRun {
        run: RunId,
    },
    /// Send the next user message (queued if the agent is mid-turn).
    Prompt {
        run: RunId,
        text: String,
    },
    /// Answer a `Block::Ask` by option index.
    Answer {
        run: RunId,
        block: u32,
        option: u8,
    },
    /// Stop the current turn (the run stays open).
    Interrupt {
        run: RunId,
    },
    /// End the run and its process.
    StopRun {
        run: RunId,
    },

    // ---- tasks: one goal = one git worktree + a lead agent (+ workers) ----
    NewTask {
        repo: String,
        title: String,
        prompt: String,
        kind: AgentKind,
    },
    /// Ask for the task's diff against its base; answered with `TaskDiff`.
    GetDiff {
        task: TaskId,
    },
    /// Feedback on exact lines, sent to the task's lead as one message.
    Review {
        task: TaskId,
        notes: Vec<LineNote>,
    },
    TaskAction {
        task: TaskId,
        action: TaskAction,
    },

    // ---- v5: low-level control of the machine ----
    /// Opt in/out of the live lists. `Procs` comes every ~2 s and `Units`
    /// every ~5 s, only while on, and only to this client.
    Watch {
        procs: bool,
        units: bool,
    },
    /// Signal a process. Refused for other users' processes, pid 1 and the
    /// server itself; protected names (sshd, tailscaled, herdr, brambled…)
    /// need `force`. Answered with `Done` or `Error`.
    Signal {
        pid: u32,
        signal: Sig,
        force: bool,
    },
    /// Start/stop/restart a unit. User units only; system units are read-only
    /// (answered with `Error`). Answered with `Done`.
    UnitAction {
        unit: String,
        scope: UnitScope,
        action: UnitOp,
    },
    /// Last `lines` journal lines of a unit; answered with `Journal`.
    GetJournal {
        unit: String,
        scope: UnitScope,
        lines: u16,
    },
    /// Answered with `Dir`.
    ListDir {
        path: String,
    },
    /// Answered with `File`. Reads at most `max` bytes (server caps at 8 MiB).
    ReadFile {
        path: String,
        max: u32,
    },
    /// Write a whole file (atomic: temp file + rename). Only under $HOME, never
    /// ~/.ssh. If `expect_mtime` is set and the file changed since, it's
    /// refused so you don't clobber someone else's edit. Answered with `Wrote`.
    WriteFile {
        path: String,
        data: Vec<u8>,
        expect_mtime: Option<i64>,
    },
    /// Make this client the size owner of a session (see `SizeOwner`).
    TakeSize {
        session: SessionId,
    },
    // ---- v6
    /// Open a tmux session that already runs on the VM as a normal PTY
    /// session (`tmux attach -t name`), answered with `Spawned`. Killing that
    /// session only detaches; the tmux session keeps running.
    AttachTmux {
        name: String,
    },
    /// Start a new tmux session on the VM and attach it (answered with
    /// `Spawned`). It survives brambled restarts and shows in `Tmux`, so use it
    /// for anything you'd hate to lose: `cmd` empty = login shell, or e.g.
    /// ["claude"] / ["agy"]. A taken `name` gets a numeric suffix.
    NewTmux {
        name: String,
        cwd: String,
        cmd: Vec<String>,
    },
    // ---- v7 (replies go only to the client that asked)
    /// Working-tree status of one repo, answered with `Git`.
    GitStatus {
        repo: String,
    },
    /// Diff of one file (`staged` = index vs HEAD, else worktree vs index;
    /// untracked files diff against nothing). Answered with `GitDiff`.
    GitDiff {
        repo: String,
        path: String,
        staged: bool,
    },
    /// Stage/unstage/commit/push/pull, answered with `Done` + a fresh `Git`,
    /// or `Error`. Never force-pushes; pull is `--ff-only`.
    GitAct {
        repo: String,
        op: GitOp,
    },
    /// File names (and with `content`, matching lines via ripgrep) under
    /// `root`, honouring .gitignore. Answered with `SearchResults`.
    Search {
        root: String,
        query: String,
        content: bool,
        max: u16,
    },
    // ---- v8
    /// Start a lead + workers as persistent tmux sessions in `cwd`, named
    /// `<name>-lead`, `<name>-w1`, ... (each `kind` runs claude / agy; `None`
    /// is a shell). Answered with `Team`; attach each pane with `AttachTmux`.
    NewTeam {
        name: String,
        cwd: String,
        lead: Option<AgentKind>,
        workers: Vec<Option<AgentKind>>,
    },
    // ---- v9 (replies go only to the client that asked, except Notify)
    /// Run `bash -lc cmd` in `cwd` without a PTY; output streams back as
    /// `ExecOut` and ends with `ExecDone`. `id` is picked by the client.
    /// Killed after `timeout_s` (default 300, max 3600). Our uid only.
    Exec {
        id: u32,
        cwd: String,
        cmd: String,
        timeout_s: u32,
    },
    /// Kill a running `Exec` (its whole process group).
    ExecKill {
        id: u32,
    },
    /// Sizes under `path` (`du -x`, same filesystem), `depth` levels deep
    /// (1-4). Answered with `DiskUsage`. Can take a while on big trees.
    DiskUsage {
        path: String,
        depth: u8,
    },
    /// User systemd timers + crontab, answered with `Timers`.
    GetTimers,
    /// Enable+start or disable+stop a user timer.
    TimerToggle {
        unit: String,
        on: bool,
    },
    /// Network view every 2 s while on: `Net` (rx/tx rates + sockets).
    WatchNet {
        on: bool,
    },
    // ---- v10: language servers run on the VM next to the code
    /// Start a language server in `root` (a dir under $HOME). `server` is one
    /// of "rust-analyzer", "pyright", "typescript", "gopls", "clangd". Its
    /// stdio is piped raw (LSP framing included) via LspIn / LspOut. Stopped
    /// with LspStop or when this client disconnects.
    LspStart {
        id: u32,
        root: String,
        server: String,
    },
    LspIn {
        id: u32,
        data: Vec<u8>,
    },
    LspStop {
        id: u32,
    },
    // ---- v12: lead/worker messaging (tmux is the bus)
    /// Type `text` into tmux session `name` as a prompt (bracketed paste +
    /// Enter). Short names resolve inside the sender's team (`w2` from
    /// `alpha-lead` is `alpha-w2`). A busy agent gets it when it goes idle.
    /// `from` is the sending session; None means the human ("you").
    TmuxPrompt {
        name: String,
        text: String,
        from: Option<String>,
    },
    /// Screen + scrollback of a tmux session -> `TmuxHistory`.
    TmuxRead {
        name: String,
        lines: u32,
        ansi: bool,
    },
    /// Recent messages of a team -> `TeamLog`.
    TeamLog {
        team: String,
    },
    // ---- v11: accounts + handoffs ----
    /// List logged-in Claude account slots (herd-account). Reply: Accounts.
    GetAccounts,
    /// Continue a Claude run on another account (`None` = next logged-in one):
    /// the session is copied there and resumed with --resume. Runs that hit a
    /// usage limit do this by themselves. Reply: RunMoved.
    SwitchAccount {
        run: RunId,
        account: Option<String>,
    },
    /// Hand a run over to another agent (any vendor): a new run starts in the
    /// same dir/task with a briefing (goal, what was done, git state, `note`).
    /// Reply: RunMoved.
    Handoff {
        run: RunId,
        to: AgentKind,
        note: String,
    },
    // ---- v13 (appended: postcard encodes the variant index, so new variants go last)
    /// QUIC only, and only as the very first frame from a device that is
    /// not paired yet: the one-time token from `brambled pair-qr` pairs it
    /// (as `name`), then the connection carries on as usual (Hello next).
    /// A bad or expired token closes the connection.
    Pair {
        token: String,
        name: String,
    },
    // ---- v14: artifacts
    /// Recent viewable files under ~/work (html, svg, images, pdf, notebooks,
    /// markdown in out/ or artifacts/). Reply: Artifacts.
    Artifacts {
        days: u16,
        max: u32,
    },
    // ---- v15: apps besides the IDE
    /// Download any file in pieces: `len` bytes (server caps at 4 MiB) from
    /// `offset`. Reply: Chunk.
    ReadChunk {
        path: String,
        offset: u64,
        len: u32,
    },
    /// Upload in pieces. `offset` 0 starts a fresh `.<name>.bramble-part`
    /// next to `path` (under $HOME, never ~/.ssh); every later piece must
    /// start where the last ended. `last` moves it over `path`.
    /// Reply: ChunkAck per piece, then Wrote after the last.
    WriteChunk {
        path: String,
        offset: u64,
        data: Vec<u8>,
        last: bool,
    },
    /// Shared clipboard: sets it and broadcasts `Clip` to every client
    /// (on the VM: `bramble clip`). Text only.
    ClipSet {
        text: String,
    },
    /// Reply: Clip with the current text.
    ClipGet,
    /// API client: one HTTP request made FROM the VM (so localhost means the
    /// VM's dev servers). Reply: HttpResp with the same id.
    Http {
        id: u32,
        method: String,
        url: String,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        timeout_ms: u32,
    },
    /// Database client. `db`: a sqlite file path (under $HOME) or a
    /// `postgres://user:pass@host/db` URL. `sql` may hold several statements;
    /// the last result set comes back, cut at `max_rows`. Reply: DbResult.
    DbQuery {
        id: u32,
        db: String,
        sql: String,
        max_rows: u32,
    },
    /// Logs viewer: follow a file (`path`) or a journal (`unit:NAME` for a
    /// user unit, `system:NAME` for a system unit, `system:` for all).
    /// Starts with the last `lines`, then streams TailLines until TailStop
    /// or disconnect.
    Tail {
        id: u32,
        source: String,
        lines: u32,
    },
    TailStop {
        id: u32,
    },
    /// Start (or find) JupyterLab on the VM, rooted at ~/work, and get the
    /// URL that opens `path` (a dir or .ipynb). Reply: Jupyter.
    Jupyter {
        path: String,
    },
    // ---- v17: pull-request review (gh, the VM's GitHub login)
    /// Open PRs of the repo checked out at `repo` (a dir under $HOME).
    /// Reply: Prs.
    Prs {
        repo: String,
    },
    /// One PR: description, unified diff, checks, comments. Reply: PrDetail.
    PrGet {
        repo: String,
        number: u32,
    },
    /// Review, comment, check out or merge. Reply: PrDone.
    PrAct {
        repo: String,
        number: u32,
        action: PrAction,
    },
    // ---- v18
    /// NewTeam with per-member options: a model and an own folder (e.g. one
    /// worktree per worker). Same reply and session names as NewTeam.
    NewTeam2 {
        name: String,
        cwd: String,
        lead: Member,
        workers: Vec<Member>,
    },
    // ---- v19: workspace restore
    /// Store a client blob (usually JSON: open panes, tabs, files, cursors,
    /// saved connections) on the VM, so any reconnect or a new device can put
    /// the workspace back. `key`: [A-Za-z0-9._-], 1..=64 chars; `data` ≤ 1 MiB;
    /// empty `data` deletes it. `shared` = one copy for all devices (and it is
    /// broadcast as `State` to the other v19 clients); else per device name.
    PutState {
        key: String,
        data: String,
        shared: bool,
    },
    /// Reply: State (data None when nothing is stored).
    GetState {
        key: String,
        shared: bool,
    },
    // ---- v20: workspace management (Orca model)
    /// Kill a tmux session by exact name. Reply: TmuxDone; Tmux is rebroadcast.
    KillTmux {
        name: String,
    },
    /// Rename (`to` is cleaned to [A-Za-z0-9_-]; refused if taken).
    /// Reply: TmuxDone; Tmux is rebroadcast.
    RenameTmux {
        name: String,
        to: String,
    },
    /// Git repos and their worktrees. `repo` empty = every repo under ~/work
    /// (depth ≤ 2); the client is then subscribed and gets a fresh
    /// `Worktrees` whenever any of it changes (checked every 10 s).
    Worktrees {
        repo: String,
    },
    /// `git worktree add -b bramble/NAME ~/work/.wt/REPO/NAME BASE`
    /// (`base` empty = the repo's HEAD). Reply: WorktreeDone.
    WorktreeAdd {
        repo: String,
        name: String,
        base: String,
    },
    /// Kill tmux sessions whose cwd is inside it, `git worktree remove`
    /// (`force` drops uncommitted changes), then `git branch -d` (keeps an
    /// unmerged branch). Never the main worktree. Reply: WorktreeDone.
    WorktreeRemove {
        repo: String,
        path: String,
        force: bool,
    },
    // ---- v21: live reload
    /// Replace this client's watch set (≤ 256 files under $HOME; empty stops).
    /// The server checks them every second and sends `FileChanged` when a
    /// file's size or mtime moves, or it disappears / comes back.
    WatchFiles {
        paths: Vec<String>,
    },
    // ---- v22: project tasks + blame
    /// Runnable tasks of the project at `root`: `.zed/tasks.json` (Zed's
    /// format), package.json scripts, Cargo, Makefile targets, pytest, just.
    /// Reply: ProjectTasks. Run one with Exec (output pane) or NewTmux
    /// (terminal) using its `command` and `cwd`.
    ProjectTasks {
        root: String,
    },
    /// `git blame` of `path` (repo-relative) at HEAD. Reply: Blame.
    Blame {
        repo: String,
        path: String,
    },
    /// v23. `AttachTmux` with a choice: `ignore_size: true` attaches as a
    /// viewer whose size tmux ignores (`attach -f ignore-size`), so this
    /// device never reflows the session for others. `false` = `AttachTmux`.
    AttachTmuxView {
        name: String,
        ignore_size: bool,
    },
    /// v24. Ask for a one-time pairing link for a new device (what
    /// `brambled pair-qr` prints). Reply: PairLink. Show it as a QR.
    PairLink,
    // ---- v26: accounts (slots = CLAUDE_CONFIG_DIRs, see herd-account)
    /// Subscribe (true) / stop (false): `AccountList` now and on every change.
    WatchAccounts(bool),
    /// New slot `id` ([a-z0-9-]{1,24}) + `AccountLogin` on it. Reply: AccountDone.
    AccountAdd {
        id: String,
        label: String,
    },
    /// tmux `login-<id>` running claude under the slot; `AccountLoginUrl`
    /// once the OAuth link shows. Attach it to paste the code back.
    AccountLogin {
        id: String,
    },
    AccountLabel {
        id: String,
        label: String,
    },
    /// Never `default`; the dir is renamed aside, not deleted.
    AccountRemove {
        id: String,
    },
    /// NewTmux with `CLAUDE_CONFIG_DIR` of `account` ("" = default).
    NewTmuxAs {
        name: String,
        cwd: String,
        cmd: Vec<String>,
        account: String,
    },
    /// Running claude in tmux `tmux` continues on slot `to`: transcript
    /// copied, `claude --resume` in the same window; else a handoff session.
    AccountSwitch {
        tmux: String,
        to: String,
    },
    // ---- v28 attention, checkpoints, usage
    /// Subscribe to the attention feed -> `Inbox` now and on every change.
    WatchInbox(bool),
    /// Answer an inbox item: `text` goes to its tmux agent (a digit picks a
    /// menu option, anything else is typed + Enter). The item is cleared.
    InboxReply {
        id: u64,
        text: String,
    },
    /// Clear one item, or all with id 0.
    InboxDismiss {
        id: u64,
    },
    /// Checkpoints of one tmux agent session -> `Checkpoints`.
    ListCheckpoints {
        tmux: String,
    },
    /// Go back to a checkpoint. `code`: tracked files return to that moment
    /// (the current state is checkpointed first, so this is undoable).
    /// `chat`: claude restarts in the same pane on a copy of the conversation
    /// cut before that prompt. -> `CheckpointDone`.
    RestoreCheckpoint {
        id: u64,
        code: bool,
        chat: bool,
    },
    /// Subscribe to token/cost usage -> `Usage` now and every 30 s.
    WatchUsage(bool),
    // ---- v29
    /// Auto-approve rules for a project dir ("" = global) -> `Policy`.
    GetPolicy {
        scope: String,
    },
    /// Replace the rules of `policy.scope` -> `Policy`.
    SetPolicy(Policy),
    /// Rules worth adding, from what you approved by hand -> `RuleSuggestions`.
    SuggestRules {
        scope: String,
    },
    /// Recorded sessions -> `Recordings`.
    ListRecordings,
    /// Play back a recording between two unix times (0 = start/end) at
    /// `speed` (1.0 real time, 0 = as fast as possible) -> `ReplayStart`,
    /// `ReplayFrame`s (v31+: `ReplayResize` when the pane changed size),
    /// `ReplayEnd`. `from`/`to` are unix seconds; values above 10^11 are
    /// taken as unix ms.
    Replay {
        tmux: String,
        from: i64,
        to: i64,
        speed: f32,
    },
    ReplayStop {
        stream: u32,
    },
    /// What happened since `ts` (unix s) -> `Since`.
    Since {
        ts: i64,
    },
    /// Paired devices -> `Devices`.
    ListDevices,
    SetRole {
        id: String,
        role: DeviceRole,
    },
    RevokeDevice {
        id: String,
    },
    /// Audit log, newest first, entries older than `before` (0 = now) -> `Audit`.
    GetAudit {
        before: i64,
        limit: u32,
    },
    // ---- v30: push (UnifiedPush / Web Push, RFC 8291)
    /// This device's push setup -> `Push`.
    GetPush,
    /// Register (or, with an empty endpoint, remove) this device's push
    /// endpoint -> `Push`.
    SetPush(PushConfig),
    /// Send a test notification to this device -> `PushResult`.
    TestPush,
    // ---- v32
    /// Put a file under ~/work up on every connected screen (`bramble show`,
    /// `herd-view web`). Broadcast as `Show`; v15..v31 clients get `Jupyter`.
    Show { path: String },
    // ---- v33: the swiss-knife set
    /// The VM's extension library (`~/.config/bramble/ext/*/ext.toml`) -> `Ext`. Read-only.
    ExtList,
    /// Turn checkpoint `id` into a new git branch `name` (no checkout, nothing
    /// in the working tree changes) -> `CheckpointDone`.
    CheckpointBranch { id: u64, name: String },
    /// Files in the beam drop folder (`~/beam`) -> `Beam`. New files are
    /// announced to every v33 client with the same message.
    BeamList,
    /// Put a card up on every screen (agents use `bramble card`). id 0 =
    /// let the server pick. Broadcast as `Card`.
    PostCard(AskCard),
    /// Answer (or dismiss, with an empty answer) an open card. Broadcast as
    /// `CardAnswered`; the asker gets it back.
    CardAnswer { id: u64, answer: String },
    /// Run `job` at unix time `at` (seconds), even with no client connected.
    /// Broadcast as `Schedules`.
    Schedule { at: u64, job: Job },
    /// Drop a scheduled job -> `Schedules`.
    Unschedule { id: u64 },
    /// Pending scheduled jobs -> `Schedules`.
    ListSchedules,
    /// Standing rules for the agent in tmux session `tmux`: sent now (when it
    /// is idle) and again after every `/clear` or new agent session there.
    /// Empty `rules` clears them. Broadcast as `Rails`.
    SetRails { tmux: String, rules: Vec<String> },
    // ---- v34
    /// What happened since `since` (unix seconds; 0 = last 12h) -> `Digest`.
    Digest { since: u64 },
    /// Results of finished scheduled jobs, newest first -> `JobsDone`.
    ListDone,
    // ---- v35 Pip Mesh
    /// Peers and recent mesh mail -> `Mesh`.
    Mesh,
    /// Send mail to a teammate's agent. `kind`: chat | handoff | status | result.
    /// Replies `Mesh` on success, `Error` otherwise (e.g. text looks like a secret).
    MeshSend { peer: String, text: String, kind: String, context: String, task: String },
    /// v36 vault: list modules and key names (never values).
    VaultList,
    /// v36: one value, answered only to the asking client.
    VaultGet { module: String, key: String },
    /// v36: set a key (new module lands in local/); answers Vault.
    VaultSet { module: String, key: String, value: String },
    /// v36: remove a key; answers Vault.
    VaultDelete { module: String, key: String },
    /// v37 reaper: idle plain-shell and dead tmux sessions. dry_run lists, else kills; answers Reaped.
    Reap { dry_run: bool },
    /// v37: mkdir ~/work/<name> (+ git init and an empty first commit); answers ProjectDone.
    ProjectNew { name: String, git: bool },
    /// v37 mesh: get this machine's join code; answers MeshCode.
    MeshInvite,
    /// v37 mesh: add the peer in a friend's code (WireGuard peer + peers.json + hello); answers Mesh.
    MeshJoin { code: String },
    /// v37 mesh: remove a peer by name; answers Mesh.
    MeshLeave { peer: String },
    /// v37 viewer: PNG of a page, `target` is a URL or a local port number; answers SnapPng.
    Snap { target: String },
    /// v39: NewTask with the lead's model ("model" or "model@effort"); same answers as NewTask.
    NewTaskWith { repo: String, title: String, prompt: String, kind: AgentKind, model: Option<String> },
    /// v40: Claude Code permission mode for a live claude run: default | acceptEdits | plan | bypassPermissions.
    /// Answered with ModeSet (to the asker) and RunModes (to everyone).
    SetMode { run: u32, mode: String },
    /// v41: server-side auto-allow, so plain permission questions are answered even when no
    /// app has the run open. run None = every run (the default for runs with no own setting),
    /// Some(id) = one run. on None clears a run's own setting (it follows the default again).
    SetAuto { run: Option<u32>, on: Option<bool> },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub enum ServerMsg {
    Welcome {
        version: u16,
        server: String,
    },
    Sessions(Vec<SessionInfo>),
    Spawned {
        session: SessionId,
    },
    Frame(Frame),
    Exited {
        session: SessionId,
        code: Option<u32>,
    },
    Pong(u64),
    Error(String),
    /// Machine vitals, about every 2 s while they change.
    Machine(Machine),
    /// Git repos under ~/work (whole list, sent when anything changes).
    Repos(Vec<Repo>),
    /// TCP servers listening on bramble (whole list, sent on change).
    Ports(Vec<Port>),
    /// The Field layout, shared by all devices.
    Layout(Vec<Card>),

    /// Every agent run (whole list, sent on change).
    Runs(Vec<RunInfo>),
    /// One run changed (status, activity, cost).
    RunInfo(RunInfo),
    /// Every task (whole list, sent on change).
    Tasks(Vec<TaskInfo>),
    /// A run's transcript from block `start` on (full on OpenRun).
    Transcript {
        run: RunId,
        start: u32,
        blocks: Vec<Block>,
    },
    /// Block `index` of a run was appended or changed (streaming text,
    /// tool finished, question answered...). Replace or push.
    Block {
        run: RunId,
        index: u32,
        block: Block,
    },
    TaskDiff {
        task: TaskId,
        files: Vec<FileDiff>,
    },
    /// A run started because this device asked (so it can open it).
    RunStarted {
        run: RunId,
    },

    // ---- v5 (only sent to clients that sent the matching v5 request) ----
    Procs(Vec<Proc>),
    Units(Vec<Unit>),
    Journal {
        unit: String,
        scope: UnitScope,
        lines: Vec<String>,
    },
    Dir {
        path: String,
        entries: Vec<DirEntry>,
    },
    /// `size` is the whole file; `truncated` when `data` is shorter.
    File {
        path: String,
        data: Vec<u8>,
        size: u64,
        mtime: i64,
        truncated: bool,
    },
    Wrote {
        path: String,
        mtime: i64,
    },
    /// A v5 action finished (`what` says which, e.g. "TERM 1234").
    Done {
        what: String,
    },
    /// Who sets a session's size. Only the owner's `Resize` applies; others
    /// see the owner's size in `Frame` and scale or scroll it. The owner is
    /// the first client to `Resize` it, until that client leaves or another
    /// sends `TakeSize`. Broadcast to v5+ clients whenever it changes.
    SizeOwner {
        session: SessionId,
        you: bool,
        device: String,
    },
    // ---- v6
    /// Every tmux session on the VM (agent-deck, herd, plain shells). Sent on
    /// Hello and whenever the list or an agent status changes. v6+ only.
    Tmux(Vec<TmuxSession>),
    // ---- v7
    Git(GitInfo),
    GitDiff {
        repo: String,
        path: String,
        staged: bool,
        diff: Option<FileDiff>,
    },
    SearchResults {
        root: String,
        query: String,
        hits: Vec<SearchHit>,
        truncated: bool,
    },
    // ---- v8 (reply to NewTeam only)
    Team {
        lead: String,
        workers: Vec<String>,
    },
    // ---- v9
    ExecOut {
        id: u32,
        data: Vec<u8>,
        stderr: bool,
    },
    /// `code` is None when it was killed (timeout, ExecKill, signal).
    ExecDone {
        id: u32,
        code: Option<i32>,
        timed_out: bool,
    },
    /// (path, bytes), biggest first; `path` itself is the first entry.
    DiskUsage {
        path: String,
        entries: Vec<(String, u64)>,
        errors: u32,
    },
    Timers {
        timers: Vec<Timer>,
        crontab: Vec<String>,
    },
    Net(Net),
    /// Something worth a desktop notification: a tmux agent finished
    /// (Working -> Idle) or needs Minhaj. Broadcast to v9+ clients.
    Notify {
        title: String,
        body: String,
        tmux: Option<String>,
    },
    // ---- v10
    /// Raw stdout bytes of a language server (LSP framing included).
    LspOut {
        id: u32,
        data: Vec<u8>,
    },
    LspExit {
        id: u32,
        code: Option<i32>,
        stderr_tail: String,
    },
    // ---- v12
    TmuxHistory {
        name: String,
        text: String,
        alt_screen: bool,
        status_line: String,
    },
    /// Broadcast whenever a team message is sent or a queued one delivered.
    TeamMsg(TeamMessage),
    TeamLog {
        team: String,
        msgs: Vec<TeamMessage>,
    },
    // ---- v11 ----
    /// Logged-in account slots, and the default one first.
    Accounts(Vec<String>),
    /// A run continues as another run (account switch or handoff). The old
    /// run is stopped; clients should follow `to`.
    RunMoved {
        from: RunId,
        to: RunId,
        reason: String,
    },
    // ---- v14
    /// `base` + `Artifact.rel` is the file's URL on the VM's artifact server
    /// (127.0.0.1:8421, reach it through the port tunnel). Newest first.
    Artifacts {
        base: String,
        items: Vec<Artifact>,
    },
    // ---- v15
    Chunk {
        path: String,
        offset: u64,
        data: Vec<u8>,
        /// Whole file size.
        size: u64,
        eof: bool,
    },
    /// Upload progress: bytes in the part file so far.
    ChunkAck {
        path: String,
        received: u64,
    },
    /// Clipboard text; broadcast on every ClipSet. `from` = device name.
    Clip {
        text: String,
        from: String,
    },
    HttpResp {
        id: u32,
        /// 0 when the request failed (see `error`).
        status: u16,
        headers: Vec<(String, String)>,
        /// Capped at 8 MiB (`truncated`).
        body: Vec<u8>,
        truncated: bool,
        ms: u32,
        error: Option<String>,
    },
    DbResult {
        id: u32,
        columns: Vec<String>,
        /// Text form of each value; None = NULL. Blobs show as "<blob N bytes>".
        rows: Vec<Vec<Option<String>>>,
        /// Rows changed by the last statement (when it wasn't a query).
        affected: u64,
        truncated: bool,
        ms: u32,
        error: Option<String>,
    },
    TailLines {
        id: u32,
        lines: Vec<String>,
    },
    /// The tail stopped (file gone, unit unknown, ...).
    TailEnd {
        id: u32,
        error: Option<String>,
    },
    /// JupyterLab: forward `port` through the tunnel and open `url`.
    Jupyter {
        port: u16,
        url: String,
    },
    // ---- v16
    /// A ReadChunk / WriteChunk failed (v16+ clients; older ones get Error).
    ChunkErr {
        path: String,
        error: String,
    },
    // ---- v17
    Prs {
        repo: String,
        items: Vec<Pr>,
    },
    PrDetail {
        repo: String,
        pr: Pr,
        body: String,
        /// Unified diff, capped at 4 MiB (`diff_truncated`).
        diff: String,
        diff_truncated: bool,
        checks: Vec<PrCheck>,
        /// Conversation + review + line comments, oldest first.
        comments: Vec<PrComment>,
    },
    PrDone {
        repo: String,
        number: u32,
        ok: bool,
        /// gh's output, or the error.
        msg: String,
    },
    // ---- v19
    State {
        key: String,
        shared: bool,
        data: Option<String>,
        /// Device that last wrote it.
        from: String,
    },
    // ---- v20
    TmuxDone {
        name: String,
        ok: bool,
        msg: String,
    },
    /// Repos with their worktrees. A full list after `Worktrees{repo:""}` and
    /// on changes (`all: true`); one repo after a single-repo ask or an
    /// add/remove (`all: false`: merge by `root`).
    Worktrees {
        all: bool,
        repos: Vec<RepoTrees>,
    },
    WorktreeDone {
        repo: String,
        path: String,
        ok: bool,
        msg: String,
    },
    // ---- v21
    FileChanged {
        path: String,
        /// Unix ms; 0 when deleted.
        mtime: i64,
        size: u64,
        deleted: bool,
    },
    // ---- v22
    ProjectTasks {
        root: String,
        items: Vec<ProjectTask>,
    },
    Blame {
        repo: String,
        path: String,
        /// One per line of the file, in order.
        lines: Vec<BlameLine>,
    },
    // ---- v24
    /// `bramble://pair?server=..&token=..`, one use, valid until `expires` (unix s).
    PairLink {
        link: String,
        expires: u64,
    },
    // ---- v25
    /// Sent to every client just before brambled exits (deploy / stop).
    /// Sessions live in tmux and agent runs in their own scopes, so they
    /// keep going: show "server restarting", reconnect, keep view state.
    Bye {
        reason: String,
    },
    /// Every 5 s: server health for the title bar.
    Health {
        uptime_s: u64,
        load1: f32,
        cores: u32,
        sessions: u32,
        clients: u32,
    },
    // ---- v26
    AccountList(Vec<AccountInfo>),
    AccountLoginUrl {
        id: String,
        url: String,
        tmux: String,
    },
    /// Reply to AccountAdd/Label/Remove/Switch/NewTmuxAs errors.
    AccountDone {
        ok: bool,
        msg: String,
    },
    /// v27: the server's direct UDP addresses ("ip:port"), sent after Welcome so a client
    /// can dial them next time instead of waiting on relay discovery + holepunching.
    /// An entry starting with "http" is the server's own relay: clients add it to their
    /// relay map (it is far closer than n0's) and dial the server through it.
    Addrs(Vec<String>),
    // ---- v28
    /// The whole attention feed, newest first (replaces the previous one).
    Inbox(Vec<InboxItem>),
    Checkpoints {
        tmux: String,
        list: Vec<Checkpoint>,
    },
    CheckpointDone {
        ok: bool,
        msg: String,
    },
    Usage(UsageReport),
    // ---- v29
    Policy(Policy),
    RuleSuggestions {
        scope: String,
        /// Rule and how many times you approved something it covers.
        rules: Vec<(PermRule, u32)>,
    },
    Recordings(Vec<Recording>),
    ReplayStart {
        stream: u32,
        cols: u16,
        rows: u16,
        /// unix ms of the first frame
        start: i64,
    },
    ReplayFrame {
        stream: u32,
        /// ms since `start`
        t_ms: u32,
        data: Vec<u8>,
    },
    ReplayEnd {
        stream: u32,
    },
    Since {
        ts: i64,
        items: Vec<SinceItem>,
    },
    Devices(Vec<Device>),
    Audit(Vec<AuditEntry>),
    // ---- v30
    Push(PushConfig),
    PushResult { ok: bool, msg: String },
    // ---- v31
    /// The recorded pane changed size at `t_ms` (same clock as ReplayFrame).
    ReplayResize { stream: u32, t_ms: u32, cols: u16, rows: u16 },
    // ---- v32
    /// Open `url` (on the VM's 127.0.0.1:`port`, so through the port tunnel)
    /// in the preview. `title` is the file name. Sent to every client.
    Show { port: u16, url: String, title: String },
    // ---- v33
    /// The VM's extension manifests, raw TOML (same format as the Mac's
    /// library; the client parses it).
    Ext { exts: Vec<ExtFile> },
    /// Extra per-task facts that don't fit the frozen `TaskInfo`. Sent right
    /// after every `Tasks` to v33+ clients.
    TaskExtras(Vec<TaskExtra>),
    /// Contents of the beam drop folder, newest first.
    Beam { dir: String, files: Vec<BeamFile> },
    /// An open card (on connect: every open card, one message each).
    Card(AskCard),
    /// A card was answered (empty `answer` = dismissed) and is closed.
    CardAnswered { id: u64, answer: String, by: String },
    /// Pending scheduled jobs, soonest first.
    Schedules(Vec<Scheduled>),
    /// Every tmux session's standing rules (on connect and on change).
    Rails(Vec<RailSet>),
    /// Receipt: the agent in `tmux` picked up a prompt and started working on
    /// it (checkpoint `checkpoint` was taken just before). `prompt` is the
    /// first 200 chars of what it read, to match against what was sent.
    Heard { tmux: String, checkpoint: u64, prompt: String, at: u64 },
    // ---- v34
    /// Reply to `Digest`: the morning card.
    Digest(Digest),
    /// A scheduled job finished (broadcast). Task and Tell jobs finish when
    /// they start; Run jobs when the command exits.
    ScheduleDone(JobDone),
    /// Reply to `ListDone`.
    JobsDone(Vec<JobDone>),
    // ---- v35
    /// Reply to `Mesh` / `MeshSend`; also broadcast when new mail lands.
    Mesh(MeshView),
    /// v36 vault modules, names only.
    Vault(Vec<VaultModule>),
    /// v36: a revealed value, only ever sent to the client that asked.
    VaultValue { module: String, key: String, value: String },
    /// v37 reaper result: what was (or, on dry_run, would be) killed.
    Reaped(Vec<ReapItem>),
    /// v37: project made; `path` like "~/work/name".
    ProjectDone { path: String },
    /// v37 mesh join code for this machine.
    MeshCode { code: String },
    /// v37 viewer: a file just landed in a project's out/, artifacts/, dist/, build/, public/ or target/doc.
    ArtifactNew { project: String, rel: String, kind: String, mtime: i64 },
    /// v37 viewer: screenshot for Snap.
    SnapPng { target: String, png: Vec<u8> },
    /// v38: who started each task ("Minhaj", "Claude app", "Claude chat", "schedule"). Full list on connect and on change.
    TaskOrigins(Vec<TaskOrigin>),
    /// v40: result of SetMode.
    ModeSet { run: u32, mode: String, ok: bool, msg: String },
    /// v40: permission mode of each live claude run that has one set (run, mode). Full list on connect and on change.
    RunModes(Vec<(u32, String)>),
    /// v41: auto-allow state: the default for all runs, and runs with their own setting. On connect and on change.
    Auto { all: bool, runs: Vec<(u32, bool)> },
}

/// v29 auto-approve. Rules use Claude Code's permission syntax
/// (`Bash(cargo test:*)`, `Edit`, `WebFetch(domain:docs.rs)`) and are written to the
/// project's `.claude/settings.local.json` (global: `~/.claude/settings.json`), so
/// Claude Code itself applies them; the server also answers prompts that slip through.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum RuleAction {
    Allow,
    Deny,
    Ask,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct PermRule {
    pub rule: String,
    pub action: RuleAction,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    /// Project dir, "" for global.
    pub scope: String,
    pub rules: Vec<PermRule>,
    /// Server answers matching permission prompts on screen (and logs an Info item).
    pub auto_answer: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Recording {
    pub tmux: String,
    /// unix s of the oldest and newest frame kept
    pub start: i64,
    pub end: i64,
    pub bytes: u64,
    pub cols: u16,
    pub rows: u16,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SinceItem {
    pub tmux: String,
    pub state: AgentStatus,
    /// prompts run since ts
    pub turns: u32,
    /// tracked files changed since ts
    pub files: u32,
    pub usd: f64,
    pub last_prompt: String,
    pub last_lines: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceRole {
    Full,
    /// Can watch everything, can't type, run, write or kill.
    ViewOnly,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Device {
    /// iroh endpoint id
    pub id: String,
    pub name: String,
    pub role: DeviceRole,
    /// unix s
    pub paired: i64,
    pub last_seen: i64,
    pub online: bool,
    /// "direct" / "relay" / "" while offline
    pub path: String,
    /// the device asking
    pub me: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct AuditEntry {
    pub ts: i64,
    /// device name (or "local")
    pub device: String,
    pub action: String,
    pub detail: String,
}

/// v26 account slot as clients see it: no secrets, no paths.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct AccountInfo {
    pub id: String,
    pub label: String,
    /// "claude" (agy has one Google login, not slotted yet).
    pub kind: String,
    pub email: Option<String>,
    pub plan: Option<String>,
    pub logged_in: bool,
    /// tmux sessions whose claude runs on this slot.
    pub sessions: Vec<String>,
    /// One of those sessions shows usage/rate-limit text: offer a switch.
    pub limited: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ProjectTask {
    pub label: String,
    /// A `bash -lc` command line.
    pub command: String,
    pub cwd: String,
    /// "zed" | "npm" | "cargo" | "make" | "pytest" | "just"
    pub source: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct BlameLine {
    /// Short sha; "00000000" = not committed yet.
    pub commit: String,
    pub author: String,
    /// Unix seconds.
    pub time: i64,
    pub summary: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RepoTrees {
    /// Main worktree path.
    pub root: String,
    pub worktrees: Vec<Worktree>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Worktree {
    pub path: String,
    /// Short branch name; empty when detached.
    pub branch: String,
    pub head: String,
    pub main: bool,
    pub locked: bool,
    /// Its folder is gone (`git worktree prune` would drop it).
    pub prunable: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Pr {
    pub number: u32,
    pub title: String,
    pub author: String,
    pub head: String,
    pub base: String,
    pub draft: bool,
    /// "APPROVED" | "CHANGES_REQUESTED" | "REVIEW_REQUIRED" | ""
    pub review: String,
    /// "pass" | "fail" | "pending" | "" (no checks)
    pub checks: String,
    pub additions: u32,
    pub deletions: u32,
    /// "MERGEABLE" | "CONFLICTING" | "UNKNOWN"
    pub mergeable: String,
    pub url: String,
    /// RFC 3339.
    pub updated: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PrCheck {
    pub name: String,
    /// "pass" | "fail" | "pending" | "skipping" | "cancel"
    pub state: String,
    pub url: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PrComment {
    pub author: String,
    pub body: String,
    /// Set for line comments.
    pub path: Option<String>,
    pub line: Option<u32>,
    /// For reviews: "APPROVED" | "CHANGES_REQUESTED" | "COMMENTED"; else "".
    pub state: String,
    pub created: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum PrAction {
    Comment { body: String },
    /// On the new side of the diff (`line` in the PR's head version of `path`).
    LineComment { path: String, line: u32, body: String },
    Approve { body: String },
    RequestChanges { body: String },
    /// `gh pr checkout` in the repo dir (switches its branch).
    Checkout,
    /// "squash" | "merge" | "rebase"; deletes the branch after.
    Merge { method: String },
    Close,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Artifact {
    /// Path under ~/work, e.g. "herd-vm/out/team-v2/wide.png".
    pub rel: String,
    /// "html" | "svg" | "image" | "pdf" | "notebook" | "markdown"
    pub kind: String,
    /// First path part under ~/work/<area>/ ("herd-vm", "ml/foo", ...).
    pub project: String,
    pub size: u64,
    /// Unix seconds.
    pub mtime: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Timer {
    pub unit: String,
    pub activates: String,
    /// unix seconds, 0 = never / not scheduled
    pub next: i64,
    pub last: i64,
    pub enabled: bool,
    pub active: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Net {
    /// bytes/s over all non-loopback interfaces
    pub rx_bps: u64,
    pub tx_bps: u64,
    pub conns: Vec<Conn>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Conn {
    pub proto: String,
    pub state: String,
    pub local: String,
    pub remote: String,
    /// Only for our own processes (ss can't see others' without root).
    pub pid: Option<u32>,
    pub process: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TmuxSession {
    pub name: String,
    pub windows: u16,
    /// tmux clients attached right now (a bramble attach counts too).
    pub attached: u16,
    pub created: i64,
    /// cwd of the active pane.
    pub cwd: String,
    /// Command in the active pane ("claude", "bash", ...).
    pub command: String,
    /// Set when the active pane runs claude or agy.
    pub agent: Option<AgentKind>,
    /// From the active pane's screen, same rules as `SessionInfo.status`.
    pub status: AgentStatus,
}

pub type RunId = u32;
pub type TaskId = u32;

/// One team seat (v18).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Member {
    /// None = a shell.
    pub kind: Option<AgentKind>,
    /// Passed as `--model`; empty = the agent's default. Letters, digits,
    /// `.` `-` `_` `[` `]` only (e.g. "opus", "sonnet", "claude-opus-5-5").
    pub model: String,
    /// Folder for this seat; empty = the team's `cwd`. Must be under $HOME.
    pub cwd: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentKind {
    Claude,
    Agy,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Solo,
    Lead,
    Worker,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RunInfo {
    pub id: RunId,
    pub kind: AgentKind,
    pub role: Role,
    pub task: Option<TaskId>,
    pub cwd: String,
    /// First prompt, shortened; the agent may retitle it.
    pub title: String,
    pub status: AgentStatus,
    pub model: String,
    /// What it is doing right now ("Edit src/main.rs"), empty when idle.
    pub activity: String,
    pub cost_usd: f32,
    pub blocks: u32,
    pub started_at: u64,
    pub alive: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolState {
    Running,
    Done,
    Failed,
}

/// One drawable piece of an agent conversation.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Block {
    User {
        text: String,
    },
    /// Markdown from the agent; grows while streaming.
    Text {
        text: String,
    },
    Thinking {
        text: String,
    },
    Tool {
        id: String,
        /// read, edit, write, bash, search, fetch, task, other
        kind: String,
        /// "Edit src/main.rs", "Run cargo test"
        title: String,
        /// The command, pattern or path; short.
        detail: String,
        state: ToolState,
        /// Result text, trimmed to a few KB.
        output: String,
        /// For edits: the change as a diff.
        diff: Option<FileDiff>,
    },
    /// The agent needs a decision (permission or question).
    Ask {
        title: String,
        detail: String,
        options: Vec<String>,
        answered: Option<u8>,
    },
    Plan {
        items: Vec<PlanItem>,
    },
    Notice {
        text: String,
        error: bool,
    },
    TurnEnd {
        cost_usd: f32,
        duration_ms: u64,
    },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct PlanItem {
    pub text: String,
    /// pending, in_progress, completed
    pub state: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct FileDiff {
    pub path: String,
    pub added: u32,
    pub removed: u32,
    pub hunks: Vec<Hunk>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Hunk {
    pub header: String,
    /// (' ' | '+' | '-', line text)
    pub lines: Vec<(char, String)>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Working,
    NeedsYou,
    /// The lead finished; changes wait for review.
    Review,
    Merged,
    Discarded,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TaskInfo {
    pub id: TaskId,
    pub title: String,
    pub repo: String,
    pub worktree: String,
    pub branch: String,
    pub base: String,
    pub state: TaskState,
    pub runs: Vec<RunId>,
    pub added: u32,
    pub removed: u32,
    pub files: u32,
    pub created_at: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct LineNote {
    pub path: String,
    pub line: u32,
    pub text: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskAction {
    /// Commit everything in the worktree (message written by the lead).
    Commit,
    /// Push the branch and open a PR with gh.
    PullRequest,
    /// Merge the branch into base locally and remove the worktree.
    Merge,
    /// Remove the worktree and branch.
    Discard,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sig {
    Term,
    Kill,
    Stop,
    Cont,
    Int,
    Hup,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitScope {
    User,
    System,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitOp {
    Start,
    Stop,
    Restart,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Proc {
    pub pid: u32,
    pub ppid: u32,
    pub user: String,
    /// share of ONE core since the last sample (2.0 = two cores busy)
    pub cpu: f32,
    /// resident bytes
    pub mem: u64,
    /// R running, S sleeping, D disk, T stopped, Z zombie
    pub state: char,
    /// unix seconds
    pub started_at: i64,
    /// full command line (argv joined by spaces), or [comm] for kernel threads
    pub command: String,
    /// empty when not readable (other users)
    pub cwd: String,
    /// true when the server refuses to signal it (other user, pid 1, itself)
    pub locked: bool,
    /// true when a signal needs `force` (sshd, tailscaled, herdr, brambled…)
    pub protected: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Unit {
    pub name: String,
    pub scope: UnitScope,
    pub description: String,
    /// loaded / not-found / masked
    pub load: String,
    /// active / inactive / failed / activating / deactivating
    pub active: String,
    /// running / exited / dead / auto-restart …
    pub sub: String,
    /// false for system units (read-only from bramble)
    pub controllable: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    Link,
    Other,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct DirEntry {
    pub name: String,
    pub kind: EntryKind,
    pub size: u64,
    pub mtime: i64,
    /// unix permission bits, e.g. 0o644
    pub mode: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct Machine {
    pub host: String,
    /// 0..=1 across all cores since the last sample.
    pub cpu: f32,
    pub cores: u16,
    pub load1: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    pub uptime_s: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub path: String,
    pub name: String,
    pub branch: String,
    /// changed + untracked files
    pub dirty: u32,
    pub ahead: u32,
    pub behind: u32,
    pub last_commit: String,
    /// unix seconds of the last commit
    pub last_commit_at: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Port {
    pub port: u16,
    /// true when bound to loopback only
    pub local_only: bool,
    pub pid: Option<u32>,
    pub process: String,
    pub cwd: String,
}

/// One card on the Field. `key` names what it shows:
/// "session:<id>", "repo:<path>", "port:<n>", "machine", "file:<path>".
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Card {
    pub key: String,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct SessionInfo {
    pub id: SessionId,
    pub name: String,
    pub cwd: String,
    pub title: String,
    pub cols: u16,
    pub rows: u16,
    pub alive: bool,
    pub status: AgentStatus,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentStatus {
    Unknown,
    Idle,
    Working,
    NeedsYou,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Frame {
    pub session: SessionId,
    pub seq: u64,
    pub cols: u16,
    pub rows: u16,
    /// true: every row is present and the client must drop what it had.
    pub full: bool,
    pub cursor: Cursor,
    pub title: Option<String>,
    pub changed: Vec<(u16, Row)>,
    /// Current view offset above the live bottom (0 = live).
    pub offset: u32,
    /// Lines of history available above the screen.
    pub history: u32,
    /// The app is on the alternate screen (vim, less, full-screen TUIs):
    /// wheel should become arrow keys / mouse reports, not scrollback.
    pub alt_screen: bool,
    /// The app asked for mouse reporting (send SGR mouse sequences as Input).
    pub mouse: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Cursor {
    pub row: u16,
    pub col: u16,
    pub visible: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct Row {
    pub runs: Vec<Run>,
}

impl Row {
    pub fn text(&self) -> String {
        self.runs.iter().map(|r| r.text.as_str()).collect()
    }
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub text: String,
    pub style: Style,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Style {
    pub fg: Color,
    pub bg: Color,
    pub flags: u8,
}

impl Style {
    pub const BOLD: u8 = 1;
    pub const ITALIC: u8 = 2;
    pub const UNDERLINE: u8 = 4;
    pub const INVERSE: u8 = 8;
    pub const DIM: u8 = 16;
    pub const STRIKE: u8 = 32;
    /// This run is ONE cell of width 2 (CJK / emoji). The server decides
    /// widths, so clients never guess with their own unicode tables.
    pub const WIDE: u8 = 64;
    /// This run is ONE cell holding a grapheme cluster (base + combining marks).
    /// Every other run is exactly one cell per `char`.
    pub const CLUSTER: u8 = 128;
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Color {
    #[default]
    Default,
    Indexed(u8),
    Rgb(u8, u8, u8),
}

pub fn encode<T: Serialize>(msg: &T) -> Result<Vec<u8>> {
    let raw = postcard::to_stdvec(msg)?;
    let (flags, body) = if raw.len() > COMPRESS_OVER {
        (1u8, zstd::bulk::compress(&raw, 3)?)
    } else {
        (0u8, raw)
    };
    let mut out = Vec::with_capacity(body.len() + 5);
    out.extend_from_slice(&((body.len() + 1) as u32).to_le_bytes());
    out.push(flags);
    out.extend_from_slice(&body);
    Ok(out)
}

pub fn decode<T: for<'de> Deserialize<'de>>(flags: u8, body: &[u8]) -> Result<T> {
    if flags & 1 == 1 {
        let raw = zstd::bulk::decompress(body, MAX_FRAME)?;
        Ok(postcard::from_bytes(&raw)?)
    } else {
        Ok(postcard::from_bytes(body)?)
    }
}

pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(w: &mut W, msg: &T) -> Result<()> {
    w.write_all(&encode(msg)?).await?;
    w.flush().await?;
    Ok(())
}

/// Returns Ok(None) on clean EOF.
pub async fn read_msg<R: AsyncRead + Unpin, T: for<'de> Deserialize<'de>>(
    r: &mut R,
) -> Result<Option<T>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len).await {
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e.into()),
    }
    let len = u32::from_le_bytes(len) as usize;
    if len == 0 || len > MAX_FRAME {
        bail!("bad frame length {len}");
    }
    let mut buf = vec![0u8; len];
    r.read_exact(&mut buf).await?;
    Ok(Some(decode(buf[0], &buf[1..])?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_small_and_compressed() {
        let row = Row {
            runs: vec![Run {
                text: "x".repeat(2000),
                style: Style::default(),
            }],
        };
        let f = ServerMsg::Frame(Frame {
            session: 1,
            seq: 9,
            cols: 80,
            rows: 24,
            full: true,
            cursor: Cursor::default(),
            title: None,
            changed: vec![(0, row)],
            offset: 0,
            history: 0,
            alt_screen: false,
            mouse: false,
        });
        let bytes = encode(&f).unwrap();
        assert!(bytes.len() < 200, "compressed to {}", bytes.len());
        let back: ServerMsg = decode(bytes[4], &bytes[5..]).unwrap();
        match back {
            ServerMsg::Frame(fr) => assert_eq!(fr.changed[0].1.text().len(), 2000),
            _ => panic!(),
        }
        let p = encode(&ClientMsg::Ping(5)).unwrap();
        assert_eq!(p[4], 0);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GitOp {
    Stage(Vec<String>),
    /// Empty = everything.
    StageAll,
    Unstage(Vec<String>),
    Commit {
        message: String,
    },
    Push,
    Pull,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitInfo {
    pub repo: String,
    pub branch: String,
    /// e.g. "origin/main"; empty when the branch has no upstream.
    pub upstream: String,
    pub ahead: u32,
    pub behind: u32,
    pub files: Vec<GitFile>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GitFile {
    pub path: String,
    /// porcelain v1 X and Y: 'M' 'A' 'D' 'R' '?' ' ' ...
    pub staged: char,
    pub unstaged: char,
    /// worktree+index vs HEAD line counts (0/0 for binary)
    pub added: u32,
    pub removed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchHit {
    /// relative to `root`
    pub path: String,
    /// set for content hits
    pub line: Option<u32>,
    pub text: String,
}

/// One lead/worker message. `team` is the session name minus `-lead`/`-wN`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TeamMessage {
    pub at: u64,
    pub team: String,
    /// Sending tmux session, or "you".
    pub from: String,
    /// Target tmux session (full name).
    pub to: String,
    pub text: String,
    /// False while it waits for a busy agent.
    pub delivered: bool,
}

#[cfg(test)]
mod wire_order {
    use super::*;
    /// postcard writes the enum variant index first; old clients depend on it.
    fn idx(m: &ClientMsg) -> u8 {
        postcard::to_stdvec(m).unwrap()[0]
    }
    #[test]
    fn client_variant_indices_are_stable() {
        assert_eq!(idx(&ClientMsg::ListSessions), 8);
        assert_eq!(idx(&ClientMsg::TeamLog { team: String::new() }), 48);
        assert_eq!(idx(&ClientMsg::GetAccounts), 49);
        assert_eq!(idx(&ClientMsg::Pair { token: String::new(), name: String::new() }), 52);
        assert_eq!(idx(&ClientMsg::Artifacts { days: 1, max: 1 }), 53);
        assert_eq!(idx(&ClientMsg::Jupyter { path: String::new() }), 62);
        assert_eq!(idx(&ClientMsg::PrAct { repo: String::new(), number: 0, action: PrAction::Close }), 65);
        assert_eq!(idx(&ClientMsg::GetState { key: String::new(), shared: false }), 68);
        assert_eq!(idx(&ClientMsg::WorktreeRemove { repo: String::new(), path: String::new(), force: false }), 73);
        assert_eq!(idx(&ClientMsg::WatchFiles { paths: vec![] }), 74);
        assert_eq!(idx(&ClientMsg::Blame { repo: String::new(), path: String::new() }), 76);
        assert_eq!(idx(&ClientMsg::WatchUsage(true)), 91);
        assert_eq!(idx(&ClientMsg::GetAudit { before: 0, limit: 0 }), 102);
        assert_eq!(idx(&ClientMsg::TestPush), 105);
        assert_eq!(idx(&ClientMsg::AttachTmuxView { name: String::new(), ignore_size: true }), 77);
        assert_eq!(idx(&ClientMsg::PairLink), 78);
        assert_eq!(idx(&ClientMsg::WatchAccounts(true)), 79);
        assert_eq!(idx(&ClientMsg::AccountSwitch { tmux: String::new(), to: String::new() }), 85);
        assert_eq!(idx(&ClientMsg::NewTeam2 { name: String::new(), cwd: String::new(), lead: Member { kind: None, model: String::new(), cwd: String::new() }, workers: vec![] }), 66);
    }
}

// ---- v30 types

/// Where and when to push a device. The endpoint comes from the phone's
/// UnifiedPush distributor (ntfy app, self-hosted ntfy, ...); payloads are
/// Web Push encrypted (aes128gcm) to `p256dh`/`auth`, so the distributor
/// never sees them. Payload: JSON `InboxItem`.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct PushConfig {
    /// Empty: push off.
    pub endpoint: String,
    /// base64url, uncompressed P-256 public key (65 bytes).
    pub p256dh: String,
    /// base64url, 16 bytes.
    pub auth: String,
    /// Inbox kinds to push. Empty: NeedsYou, Limit, Failed.
    pub kinds: Vec<InboxKind>,
    /// Quiet hours in the device's local time, [from, to); equal = none.
    pub quiet_from: u8,
    pub quiet_to: u8,
    /// Device UTC offset in minutes.
    pub tz_min: i16,
}

// ---- v28 types

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxKind {
    /// Agent is waiting on a question / permission prompt.
    NeedsYou,
    /// Agent went Working -> Idle.
    Done,
    /// Usage limit hit (body says when it resets / what was switched).
    Limit,
    /// A run or task failed.
    Failed,
    Info,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct InboxItem {
    pub id: u64,
    /// unix seconds
    pub ts: i64,
    pub kind: InboxKind,
    pub title: String,
    /// Last lines of the agent's screen / the message.
    pub body: String,
    pub tmux: Option<String>,
    pub cwd: String,
    /// Quick replies parsed from a menu on screen ("1. Yes", "2. No"); a
    /// reply sends the leading number. Empty: free text only.
    pub options: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub id: u64,
    pub ts: i64,
    pub tmux: String,
    pub cwd: String,
    /// The prompt that was about to run (first 200 chars).
    pub prompt: String,
    /// HEAD at that moment and the snapshot commit of the work tree
    /// (`git stash create`, or HEAD when clean). Empty outside git.
    pub head: String,
    pub snap: String,
    /// Tracked files changed since the previous checkpoint of this session.
    pub files: u32,
    /// The conversation can be rewound to here.
    pub chat: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tokens {
    pub input: u64,
    pub output: u64,
    pub cache_read: u64,
    pub cache_write: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AccountUsage {
    /// Account slot id ("default", ...) as in `AccountInfo`.
    pub id: String,
    /// Rolling 5 h window and last 7 days.
    pub w5h: Tokens,
    pub d7: Tokens,
    /// List-price USD for the same windows (what the API would have cost).
    pub usd_5h: f64,
    pub usd_7d: f64,
    /// When the oldest message in the 5 h window ages out (unix s), if any.
    pub window_ends: Option<i64>,
    /// Set while the account is rate limited: when it resets (unix s; 0 if unknown).
    pub limited_until: Option<i64>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct SessionUsage {
    /// tmux session, or the transcript's short id when no tmux runs it.
    pub name: String,
    pub account: String,
    pub cwd: String,
    pub model: String,
    /// Whole conversation and the last 5 h.
    pub total: Tokens,
    pub w5h: Tokens,
    pub usd: f64,
    /// Context size of the last turn (input + cache), for a "context full" bar.
    pub context: u64,
    pub last: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct UsageReport {
    pub ts: i64,
    pub accounts: Vec<AccountUsage>,
    /// Sessions active in the last 7 days, most recent first.
    pub sessions: Vec<SessionUsage>,
}

// ---- v33 types

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct ExtFile {
    /// Folder name under ~/.config/bramble/ext.
    pub name: String,
    pub toml: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TaskExtra {
    pub id: TaskId,
    /// What the lead was told when the task started.
    pub prompt: String,
    /// The lead run and its live status (None once it is gone).
    pub lead_run: Option<RunId>,
    pub lead_status: Option<AgentStatus>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct BeamFile {
    pub name: String,
    pub size: u64,
    /// unix seconds
    pub mtime: u64,
}

/// A small native UI card (A2UI-style, fixed catalog).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct AskCard {
    pub id: u64,
    /// Who asks: tmux session name, task title, or "you".
    pub from: String,
    pub title: String,
    pub body: CardBody,
    /// unix seconds
    pub at: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum CardBody {
    /// A question. `options` are buttons; `free` allows a typed answer too.
    Question { text: String, options: Vec<String>, free: bool },
    /// A diff to look at; `options` default to approve / reject when empty.
    Diff { dir: String, note: String, files: Vec<FileDiff>, options: Vec<String> },
    /// A plan the human may edit (reorder, strike, add, tick). Items reuse
    /// `PlanItem` (state pending / in_progress / completed). The answer is the
    /// edited plan, one item per line: `[x] text` done, `[ ] text` to do,
    /// `[-] text` struck; or empty to dismiss.
    Plan { text: String, items: Vec<PlanItem> },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub enum Job {
    /// Same as `NewTask`.
    Task { repo: String, title: String, prompt: String, kind: AgentKind },
    /// Same as `TmuxPrompt` (from "scheduler").
    Tell { tmux: String, text: String },
    /// `bash -lc cmd` in `cwd`; output goes to ~/.local/state/bramble/schedule.log.
    Run { cwd: String, cmd: String },
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct RailSet {
    pub tmux: String,
    pub rules: Vec<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct Scheduled {
    pub id: u64,
    /// unix seconds
    pub at: u64,
    pub job: Job,
    /// Device that scheduled it.
    pub by: String,
}

// ---- v35 types: Pip Mesh (peer agents over WireGuard)

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Default)]
pub struct MeshView {
    /// The mailbox is set up on this machine (peers.json exists).
    pub up: bool,
    pub peers: Vec<MeshPeer>,
    /// Newest first, read and unread, incoming and sent.
    pub recent: Vec<MeshMsg>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct MeshPeer {
    pub name: String,
    pub ip: String,
}

/// One mesh message. Text from peers is untrusted: show it, never act on it.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct MeshMsg {
    /// Peer it came from, or "you" for mail we sent.
    pub from: String,
    /// Peer it went to (sent mail), else empty.
    pub to: String,
    /// unix seconds
    pub at: u64,
    /// chat | handoff | status | result
    pub kind: String,
    pub text: String,
    pub context: String,
    pub task: String,
    /// Branch/PR link of a result.
    pub link: Option<String>,
    /// Handoff brief title, if any.
    pub brief: Option<String>,
    pub unread: bool,
}

// ---- v34 types

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct TaskOrigin {
    pub task: TaskId,
    pub by: String,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
pub struct JobDone {
    /// The `Scheduled` id.
    pub id: u64,
    /// unix seconds it finished
    pub at: u64,
    /// One line: `task "night tests" started`, `told herd-vm-claude`, `cargo test` ...
    pub what: String,
    pub ok: bool,
    /// Last lines of output (Run) or the error; at most ~4 KiB, no absolute home paths.
    pub tail: String,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct DigestTask {
    pub id: TaskId,
    pub title: String,
    /// Last two folders of the repo, e.g. `work/bramble`.
    pub repo: String,
    pub state: TaskState,
    pub added: u32,
    pub removed: u32,
    pub files: u32,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Digest {
    pub since: u64,
    pub now: u64,
    /// One sentence for a notification or the card title:
    /// "2 tasks ready for review, 1 job failed, 3 questions waiting".
    pub headline: String,
    /// Open tasks: Review and NeedsYou first, then Working.
    pub tasks: Vec<DigestTask>,
    /// Scheduled jobs that finished since `since`.
    pub done: Vec<JobDone>,
    /// Scheduled jobs still pending.
    pub pending: u32,
    /// Open ask cards.
    pub cards: u32,
    /// tmux sessions whose agent is waiting on you.
    pub needs_you: Vec<String>,
    /// Files that landed in the drop folder since `since`.
    pub dropped: Vec<String>,
}

/// v36: one encrypted vault file. `name` like "PostMortem", `group` infra | projects | local.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct VaultModule {
    pub name: String,
    pub group: String,
    pub keys: Vec<String>,
}

/// v37: one tmux session the reaper kills (or would).
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct ReapItem {
    pub name: String,
    /// "idle shell" | "dead pane"
    pub why: String,
    pub idle_mins: u32,
}
