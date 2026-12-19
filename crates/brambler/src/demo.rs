//! BRAMBLER_DEMO=1: fixed sample data so every block kind and lane can be
//! drawn and checked without a live agent. The window says DEMO whenever
//! this is active; nothing here is ever shown in a normal run.

use bramble_proto::*;

use crate::Brambler;

fn run(id: RunId, task: Option<TaskId>, role: Role, title: &str, status: AgentStatus, activity: &str, cost: f32, blocks: u32) -> RunInfo {
    RunInfo {
        id,
        kind: AgentKind::Claude,
        role,
        task,
        cwd: "/home/herd/work/bramble".into(),
        title: title.into(),
        status,
        model: "claude-sonnet".into(),
        activity: activity.into(),
        cost_usd: cost,
        blocks,
        started_at: 0,
        alive: true,
    }
}

fn task(id: TaskId, title: &str, state: TaskState, runs: Vec<RunId>, added: u32, removed: u32, files: u32) -> TaskInfo {
    TaskInfo {
        id,
        title: title.into(),
        repo: "bramble".into(),
        worktree: format!("/home/herd/work/.wt/bramble/t{id}"),
        branch: format!("bramble/t{id}"),
        base: "master".into(),
        state,
        runs,
        added,
        removed,
        files,
        created_at: 0,
    }
}

pub fn fill(s: &mut Brambler) {
    // BRAMBLER_VIEW=run:1 and BRAMBLER_DRAFT=text let a screenshot reach any state
    if let Some(id) = std::env::var("BRAMBLER_VIEW").ok().and_then(|v| v.strip_prefix("run:").and_then(|n| n.parse().ok())) {
        s.view = crate::View::Run(id);
    }
    s.scroll.scroll_to_bottom();
    s.server = "demo".into();
    s.repos = vec![Repo {
        path: "/home/herd/work/bramble".into(),
        name: "bramble".into(),
        branch: "master".into(),
        dirty: 0,
        ahead: 0,
        behind: 0,
        last_commit: "demo".into(),
        last_commit_at: 0,
    }];
    s.machine = Some(Machine { host: "bramble".into(), cpu: 0.18, cores: 4, load1: 0.66, mem_used: 14_800_000_000, mem_total: 25_100_000_000, disk_used: 32_800_000_000, disk_total: 154_900_000_000, uptime_s: 213_794 });
    s.ports = vec![
        Port { port: 22, local_only: false, pid: Some(812), process: "sshd".into(), cwd: "/".into() },
        Port { port: 3000, local_only: true, pid: Some(4410), process: "node".into(), cwd: "/home/herd/work/bramble/web".into() },
        Port { port: 8443, local_only: false, pid: Some(977), process: "caddy".into(), cwd: "/etc/caddy".into() },
    ];
    s.repos.push(Repo { path: "/home/herd/work/herd-vm".into(), name: "herd-vm".into(), branch: "main".into(), dirty: 3, ahead: 1, behind: 0, last_commit: "patch cockpit scan timeout".into(), last_commit_at: 0 });
    let now = crate::activity::now_s();
    let art = |rel: &str, kind: &str, project: &str, ago: i64| bramble_proto::Artifact { rel: rel.into(), kind: kind.into(), project: project.into(), size: 1000, mtime: now - ago };
    s.web.files = Some(("http://127.0.0.1:8421/tok/".into(), vec![art("bramble/out/rail-v3.html", "html", "bramble", 240), art("bramble/out/home.png", "image", "bramble", 900), art("herd-vm/out/team-v2/wide.png", "image", "herd-vm", 7200), art("swan/out/resume.md", "markdown", "swan", 90000)]));
    s.web.seen = now - 3600;
    s.web.fresh = 2;
    s.repos[0].last_commit_at = now - 3600;
    s.repos[0].dirty = 2;
    s.repos.last_mut().unwrap().last_commit_at = now - 86400 * 2;
    for n in ["swan", "blackswan-brownie", "deck"] {
        s.repos.push(Repo { path: format!("/home/herd/work/{n}"), name: n.into(), branch: "main".into(), dirty: 0, ahead: 0, behind: 0, last_commit: "demo".into(), last_commit_at: now - 86400 * 5 });
    }
    s.spaces.trees.insert("/home/herd/work/bramble".into(), vec![("/home/herd/work/.wt/bramble/rail".into(), "bramble/rail".into())]);
    let t = |name: &str, cwd: &str, command: &str, agent: Option<AgentKind>, status: AgentStatus, attached: u16| TmuxSession { name: name.into(), windows: 1, attached, created: now - 7200, cwd: cwd.into(), command: command.into(), agent, status };
    s.tmux = vec![
        t("bramble-claude", "/home/herd/work/bramble", "claude", Some(AgentKind::Claude), AgentStatus::Working, 1),
        t("rail-claude", "/home/herd/work/.wt/bramble/rail", "claude", Some(AgentKind::Claude), AgentStatus::NeedsYou, 0),
        t("herd-vm-sh", "/home/herd/work/herd-vm", "bash", None, AgentStatus::Idle, 0),
        t("home2", "/home/herd", "bash", None, AgentStatus::Idle, 0),
    ];
    s.runs = vec![
        run(1, Some(1), Role::Lead, "Make scrollback anchor while output streams", AgentStatus::NeedsYou, "Waiting for permission", 0.31, 9),
        run(2, Some(2), Role::Lead, "Port the phone client to protocol v4", AgentStatus::Working, "Edit crates/phone/src/main.rs", 0.12, 4),
        run(3, Some(3), Role::Lead, "Fix card drag jitter at Orbit zoom", AgentStatus::Idle, "", 0.48, 14),
        run(4, None, Role::Solo, "Why does brambled hold a socket open after Ctrl-C?", AgentStatus::Idle, "", 0.05, 3),
    ];
    s.tasks = vec![
        task(1, "Make scrollback anchor while output streams", TaskState::NeedsYou, vec![1], 41, 7, 3),
        task(2, "Port the phone client to protocol v4", TaskState::Working, vec![2], 12, 0, 1),
        task(3, "Fix card drag jitter at Orbit zoom", TaskState::Review, vec![3], 86, 22, 4),
    ];
    let diff = FileDiff {
        path: "crates/brambled/src/session.rs".into(),
        added: 6,
        removed: 2,
        hunks: vec![Hunk {
            header: "@@ -118,7 +118,11 @@ impl Subscription".into(),
            lines: vec![
                (' ', "    fn on_output(&mut self, added: u32) {".into()),
                ('-', "        self.offset = self.offset.min(self.history);".into()),
                ('-', "        self.dirty = true;".into()),
                ('+', "        // Reading history: keep the same text under the eye.".into()),
                ('+', "        if self.offset > 0 {".into()),
                ('+', "            self.offset = (self.offset + added).min(self.history);".into()),
                ('+', "        }".into()),
                ('+', "        self.dirty = true;".into()),
                (' ', "    }".into()),
            ],
        }],
    };
    s.blocks.insert(
        1,
        vec![
            Block::User { text: "Scrolling up while output streams makes the text jump. Make the view anchor to what I'm reading.".into() },
            Block::Thinking { text: "The offset is measured from the live bottom, so every new line shifts the view by one. If the subscription is scrolled up, offset has to grow by the number of lines added. Let me look at where the server applies output.".into() },
            Block::Text {
                text: "## What is wrong\n\nI'll start with where a subscription learns that **new lines arrived**.\n\n- the offset is counted from the live bottom\n- so while you read history, every added line must raise it by the same amount\n\n| where | what it does | fix |\n|---|---|---|\n| `on_output` | appends lines | raise offset |\n| `Frame::full` | resets view | keep anchor |\n\n```rust\nif self.offset > 0 {\n    self.offset += added;\n}\n```\n\n- [x] find the cause\n- [ ] add a test\n\n> the change belongs in `Subscription::on_output`".into(),
            },
            Block::Tool { id: "t1".into(), kind: "search".into(), title: "Search on_output".into(), detail: "crates/brambled".into(), state: ToolState::Done, output: "crates/brambled/src/session.rs:121\ncrates/brambled/src/main.rs:204".into(), diff: None },
            Block::Tool { id: "t2".into(), kind: "read".into(), title: "Read session.rs".into(), detail: "lines 100-160".into(), state: ToolState::Done, output: String::new(), diff: None },
            Block::Plan {
                items: vec![
                    PlanItem { text: "Find where output reaches a subscription".into(), state: "completed".into() },
                    PlanItem { text: "Raise offset by the added lines while scrolled".into(), state: "in_progress".into() },
                    PlanItem { text: "Add a test for the anchored case".into(), state: "pending".into() },
                ],
            },
            Block::Tool { id: "t3".into(), kind: "edit".into(), title: "Edit crates/brambled/src/session.rs".into(), detail: "+6 -2".into(), state: ToolState::Done, output: String::new(), diff: Some(diff) },
            Block::Tool { id: "t4".into(), kind: "bash".into(), title: "Run cargo test -p brambled".into(), detail: "cargo test -p brambled".into(), state: ToolState::Failed, output: "error[E0599]: no method named `history` found for struct `Subscription`\n  --> crates/brambled/src/session.rs:124:41".into(), diff: None },
            Block::Notice { text: "The build failed once; retrying after fixing the field name.".into(), error: true },
            Block::Ask {
                title: "Run the full test suite?".into(),
                detail: "cargo test --workspace (about 40 s, writes target/)".into(),
                options: vec!["Allow".into(), "Allow always".into(), "Deny".into()],
                answered: None,
            },
        ],
    );
    s.blocks.insert(
        3,
        vec![
            Block::User { text: "Cards jitter when I drag at Orbit zoom. Find out why.".into() },
            Block::Text { text: "The drag delta is applied in screen pixels, but card positions are in world units, so at 0.3 zoom every pixel moves the card 3.3 units. I converted the delta by dividing by the current zoom.".into() },
            Block::TurnEnd { cost_usd: 0.48, duration_ms: 41_200 },
        ],
    );
}
