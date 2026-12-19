//! brambler — the laptop window onto bramble. Everything runs on the VM
//! (brambled); this app draws the runs and tasks it is sent, natively, and
//! sends your words and decisions back.

mod accounts;
mod activity;
mod apps;
mod boot;
mod brand;
mod cc;
mod cod;
mod ext;
mod chat;
mod knife;
mod moment;
mod mesh;
mod vault;
mod race;
mod company;
mod files_ops;
mod projects;
mod tunnel;
mod recent;
mod control;
mod client;
mod demo;
mod den;
mod home;
mod launch;
#[allow(dead_code)] // wired to the editor next
mod lsp;
mod pair;
mod palette;
mod predict;
mod replay;
mod review;
mod pr;
mod radial;
mod restore;
mod doc;
mod fx;
mod git;
mod side;
mod spaces;
mod sys;
mod team;
mod term;
mod termrender;
mod termview;
mod tools;
mod transport;
mod view;
mod web;

use std::collections::{HashMap, HashSet, VecDeque};

use bramble_proto::{
    AgentKind, AgentStatus, Block, ClientMsg, Machine, Port, Repo, RunId, RunInfo, ServerMsg, SessionId, SessionInfo, TmuxSession, TaskInfo, VERSION,
};
use futures::StreamExt;
use gpui_kit::*;
use tokio::sync::mpsc::UnboundedSender;
use transport::Event;

#[derive(PartialEq)]
enum Conn {
    Connecting,
    Online,
    Lost(String),
}

#[derive(Clone, Copy, PartialEq)]
enum View {
    Board,
    Run(RunId),
    Term(SessionId),
    /// The pane grid with nothing attached yet.
    Live,
}

struct Brambler {
    host: String,
    net: UnboundedSender<ClientMsg>,
    conn: Conn,
    server: String,
    demo: bool,
    runs: Vec<RunInfo>,
    tasks: Vec<TaskInfo>,
    /// Who started each task: Minhaj, Claude app, Claude chat, schedule (server v38).
    task_by: std::collections::HashMap<u32, String>,
    repos: Vec<Repo>,
    ports: Vec<Port>,
    machine: Option<Machine>,
    /// Real terminals on the VM (PTYs), drawn as cells.
    sessions: Vec<SessionInfo>,
    screens: HashMap<SessionId, term::Screen>,
    /// Live panes in the grid, lead first; View::Term(id) is the focused one.
    panes: Vec<SessionId>,
    zoom: bool,
    sent_sizes: HashMap<SessionId, (u16, u16)>,
    win_h: f32,
    auto_opened: bool,
    tmux: Vec<TmuxSession>,
    /// tmux session name → the PTY session attached to it from this app.
    tmux_att: HashMap<String, SessionId>,
    /// names waiting for their Spawned reply, in send order
    attach_q: VecDeque<String>,
    /// Highlighted option of the open permission prompt.
    ask_sel: usize,
    win_w: f32,
    /// "quic" or "ssh": the link this connection uses.
    via: &'static str,
    drawer_open: bool,
    started: std::time::Instant,
    /// The home feed: (seconds since start, colour, text), newest first.
    events: VecDeque<(f32, u32, String)>,
    cpu_hist: VecDeque<f32>,
    net_hist: VecDeque<f32>,
    net_rate: Option<(u64, u64)>,
    /// When the last vitals sample arrived (the graph slides between samples).
    sampled: Option<std::time::Instant>,
    prev_status: HashMap<String, AgentStatus>,
    _home_tick: Option<Task<()>>,
    boot: Option<boot::Boot>,
    _boot_tick: Option<Task<()>>,
    font: String,
    font_size: f32,
    cell: (f32, f32),
    /// Selection in the focused pane: (anchor, head) cells of its buffer.
    sel: Option<(termview::Cell, termview::Cell)>,
    /// Button held in a pane since this cell: a drag selects, a click goes to the program.
    press: Option<(SessionId, termview::Cell)>,
    pstate: HashMap<SessionId, termview::PaneState>,
    /// Commands run on the VM for the panes (tmux info and history).
    execs: HashMap<u32, (termview::Ask, Vec<u8>)>,
    next_exec: u32,
    new_menu: bool,
    mouse: (f32, f32),
    radial: Option<radial::Radial>,
    /// Bumped on every opening of a ring, launcher or palette so their motion plays again.
    anim_gen: u32,
    /// The saved layout was applied (or there was none); only then does launch open things by itself.
    restore_done: bool,
    last_layout: String,
    deferred_state: Option<(String, bool, Option<String>)>,
    save_tick: u8,
    /// Bumped when the screen changes, and what the last one was.
    screen_gen: u32,
    last_screen: (sys::Mode, bool),
    notice_n: u32,
    palette: Option<palette::Palette>,
    pair: Option<pair::Pair>,
    /// The extension library (~/.config/bramble/ext) and whether its card is open.
    exts: Vec<ext::Ext>,
    ext_open: bool,
    race_open: bool,
    /// Session page: the checkpoint being looked at, and when each session's list was last asked for
    cp_sel: Option<u64>,
    cp_asked: std::collections::HashMap<String, std::time::Instant>,
    /// A race winner being merged, and the losers to drop once the merge has landed
    race_keep: Option<(bramble_proto::TaskId, Vec<bramble_proto::TaskId>)>,
    /// What each agent did in the last 8 hours (Home cards), and the `ts` it was asked with
    den_since: Vec<bramble_proto::SinceItem>,
    den_since_ts: i64,
    /// `--race` sample contestants, to check the board without a server
    demo_tasks: Vec<TaskInfo>,
    /// dropped files waiting for their folder on the VM: exec id -> (session, paths, stamp)
    drop_wait: std::collections::HashMap<u32, (SessionId, Vec<std::path::PathBuf>, u128)>,
    /// --paste-test=PNG: attach `paste-test` and paste that picture into it (used to check image paste)
    paste_test: Option<String>,
    /// images waiting for their folder on the VM: exec id -> (session, bytes, extension)
    paste_wait: std::collections::HashMap<u32, (SessionId, Vec<u8>, String)>,
    rp: replay::Replay,
    since_asked: bool,
    ctl: control::Control,
    act: activity::Activity,
    review: review::Review,
    accts: accounts::Accounts,
    /// language server for the file open in the editor, and the last id we gave one
    lsp: Option<lsp::Client>,
    lsp_n: u32,
    /// set by the server's Bye: shown instead of "lost" while it restarts
    restarting: bool,
    /// (load1, cores) from the server's Health, every 5 s
    health: Option<(f32, u32)>,
    git: git::Git,
    commit_input: Entity<gpui_kit::component::input::InputState>,
    web: web::Web,
    transfers: std::collections::VecDeque<apps::Transfer>,
    /// A dropped file that would replace one on the VM, waiting for a second drop.
    replace_armed: Option<String>,
    /// Clipboard text from another device, and its name.
    clip_offer: Option<(String, String)>,
    logs: apps::Logs,
    client: client::Client,
    prs: pr::Prs,
    ptasks: Vec<bramble_proto::ProjectTask>,
    launch: launch::Launch,
    spaces: spaces::Spaces,
    pj: projects::Pj,
    fs: files_ops::Fs,
    /// New panes go after this one (how many more to place there).
    split_after: Option<(SessionId, u8)>,
    /// First messages waiting for their agent to start: (session, text).
    pending_prompts: Vec<(String, String)>,
    /// Lead/worker messages by team, and the strip that shows them.
    team_msgs: HashMap<String, Vec<bramble_proto::TeamMessage>>,
    team_input: Entity<gpui_kit::component::input::InputState>,
    team_to: Option<String>,
    team_hidden: bool,
    team_scroll: ScrollHandle,
    /// The command box on Home and what the last command printed.
    runner: Entity<gpui_kit::component::input::InputState>,
    /// Steer: the say-it box on the session page, the panel tab, and the standing rails set per agent
    steer: Entity<gpui_kit::component::input::InputState>,
    steer_tab: bool,
    kn: knife::Knife,
    recent: Vec<(char, String)>,
    mesh: bramble_proto::MeshView,
    vault: vault::Vault,
    server_ver: u16,
    mesh_peer: usize,
    mesh_in: Entity<gpui_kit::component::input::InputState>,
    mesh_t: Option<std::time::Instant>,
    kn_asked: std::time::Instant,
    /// Agent session shown as a chat (true) or as the raw terminal; what each chat looks like; which tool groups are open
    chat_mode: bool,
    /// The session page (title, moment, steer, scrubber) around an agent's terminal; off, the terminal fills the window
    session_ui: bool,
    chats: HashMap<String, chat::Chat>,
    chat_open: std::collections::HashSet<String>,
    chat_scroll: ScrollHandle,
    chat_for: Option<SessionId>,
    run_out: Vec<bramble_proto::Row>,
    running: Option<u32>,
    run_title: String,
    /// VM port -> (local forwarder process, local port).
    tunnels: HashMap<u16, (transport::Forward, u16)>,
    art_next: Option<std::time::Instant>,
    notice_at: std::time::Instant,
    /// pane receiving mouse reports while the button is held
    mouse_down_in: Option<SessionId>,
    last_motion: Option<termview::Cell>,
    wheel_acc: f32,
    /// Transcripts, only for runs this device has opened.
    blocks: HashMap<RunId, Vec<Block>>,
    opened: HashSet<RunId>,
    view: View,
    /// Collapsed-by-default rows (thinking, tool output) that the user opened.
    expanded: HashSet<(RunId, u32)>,
    /// Run view: tool rows 0 compact / 1 open / 2 hidden, thinking shown, prose size.
    cc_tools: u8,
    cc_think: bool,
    cc_size: f32,
    /// Allow every permission question that is a plain Allow/Always/Deny (never a real question).
    cc_auto: bool,
    /// Mirror of the composer's text (kept in sync on every change).
    draft: String,
    composer: Entity<gpui_kit::component::input::TextareaState>,
    /// Focus to apply on the next render: Some(true) composer, Some(false) the app.
    want_focus: Option<bool>,
    new_kind: AgentKind,
    placeholder: String,
    repo_pick: usize,
    scroll: ScrollHandle,
    focus: FocusHandle,
    /// Last server reply worth seeing: (is_error, text). Shown in the status line.
    notice: Option<(bool, String)>,
    mode: sys::Mode,
    sys: sys::Sys,
    confirm: Option<sys::Confirm>,
    size_owner: HashMap<SessionId, (bool, String)>,
    /// The pane that already took the size back this time it came into focus.
    taken: Option<SessionId>,
    _rx: Task<()>,
}

impl Brambler {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // the red button hides the app instead of ending it: tunnels (artifact links) and sessions keep running; ⌘Q quits
        window.on_window_should_close(cx, |_, cx| {
            cx.hide();
            false
        });
        let host = std::env::args().skip(1).find(|a| !a.starts_with("--")).or_else(|| std::env::var("BRAMBLE_HOST").ok()).unwrap_or("bramble".into());
        let demo = std::env::var("BRAMBLER_DEMO").is_ok() || std::env::args().any(|a| a == "--demo");
        let (ui_tx, mut ui_rx) = futures::channel::mpsc::unbounded::<Event>();
        let net = if demo {
            tokio::sync::mpsc::unbounded_channel().0 // demo: nothing listens, sends are dropped
        } else {
            transport::start(host.clone(), ui_tx)
        };
        if !demo && tunnel::enabled() {
            let h = host.clone();
            std::thread::spawn(move || {
                let _ = tunnel::install(&h);
            });
        }
        let rx = cx.spawn(async move |this, cx| {
            while let Some(ev) = ui_rx.next().await {
                if this
                    .update(cx, |app, cx| {
                        app.on_event(ev, cx);
                        app.start_waiting_preview(cx);
                        app.ensure_artifact_tunnel(cx);
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mesh_in = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("write to a friend's agent, one line"));
        let composer = cx.new(|cx| {
            gpui_kit::component::input::TextareaState::new(window, cx).auto_grow(1, 10).submit_on_enter(true).placeholder("Describe the work.")
        });
        cx.subscribe_in(&composer, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, window, cx| {
            use gpui_kit::component::input::InputEvent;
            match ev {
                InputEvent::Change => this.draft = st.read(cx).value().to_string(),
                InputEvent::PressEnter { shift: false, .. } => {
                    this.draft = st.read(cx).value().to_string();
                    if this.submit(cx) {
                        st.update(cx, |s, cx| s.set_value("", window, cx));
                        this.draft.clear();
                    }
                }
                _ => {}
            }
            cx.notify();
        })
        .detach();
        let runner = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("run a command on the VM..."));
        cx.subscribe_in(&runner, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, window, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                let cmd = st.read(cx).value().trim().to_string();
                if !cmd.is_empty() {
                    this.run_command(cmd);
                    st.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.notify();
                }
            }
        })
        .detach();
        let steer = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("say it to this agent..."));
        cx.subscribe_in(&steer, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, window, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                let text = st.read(cx).value().trim().to_string();
                if !text.is_empty() && this.steer_say(text) {
                    st.update(cx, |s, cx| s.set_value("", window, cx));
                }
                cx.notify();
            }
        })
        .detach();
        let commit_input = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("commit message..."));
        cx.subscribe_in(&commit_input, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, window, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                let msg = st.read(cx).value().trim().to_string();
                if !msg.is_empty() && this.git_commit(msg) {
                    st.update(cx, |s, cx| s.set_value("", window, cx));
                }
                cx.notify();
            }
        })
        .detach();
        let team_input = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("message the team..."));
        cx.subscribe_in(&team_input, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, window, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                let msg = st.read(cx).value().trim().to_string();
                if !msg.is_empty() {
                    this.send_team_message(msg);
                    st.update(cx, |s, cx| s.set_value("", window, cx));
                }
                cx.notify();
            }
        })
        .detach();
        let address = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("port or address, then enter"));
        cx.subscribe_in(&address, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                let text = st.read(cx).value().to_string();
                this.preview_enter(text, cx);
                cx.notify();
            }
        })
        .detach();
        let log_filter = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("filter (regex)"));
        cx.subscribe_in(&log_filter, window, |_: &mut Self, _, _: &gpui_kit::component::input::InputEvent, _, cx| cx.notify()).detach();
        let log_source = cx.new(|cx| gpui_kit::component::input::InputState::new(window, cx).placeholder("file or unit:NAME"));
        cx.subscribe_in(&log_source, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                let source = st.read(cx).value().trim().to_string();
                if !source.is_empty() {
                    this.open_logs(source);
                }
                cx.notify();
            }
        })
        .detach();
        let launch = launch::Launch::new(window, cx);
        cx.subscribe_in(&launch.filter, window, |_: &mut Self, _, _: &gpui_kit::component::input::InputEvent, _, cx| cx.notify()).detach();
        cx.subscribe_in(&launch.wt_name, window, |_: &mut Self, _, _: &gpui_kit::component::input::InputEvent, _, cx| cx.notify()).detach();
        let spaces = spaces::Spaces::new(window, cx);
        cx.subscribe_in(&spaces.filter, window, |_: &mut Self, _, _: &gpui_kit::component::input::InputEvent, _, cx| cx.notify()).detach();
        cx.subscribe_in(&spaces.rename, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, window, cx| {
            use gpui_kit::component::input::InputEvent;
            match ev {
                InputEvent::PressEnter { .. } => {
                    if let Some(old) = this.spaces.renaming.take() {
                        let new = st.read(cx).value().trim().to_string();
                        if new != old {
                            this.rename_session(old, new);
                        }
                    }
                    window.focus(&this.focus, cx);
                }
                InputEvent::Blur => this.spaces.renaming = None,
                _ => {}
            }
            cx.notify();
        })
        .detach();
        let pj = projects::Pj::new(window, cx);
        cx.subscribe_in(&pj.new, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                let v = st.read(cx).value().to_string();
                this.create_project(&v);
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&pj.wt, window, |this: &mut Self, st, ev: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                if let Some(repo) = this.pj.wt_for.clone() {
                    let v = st.read(cx).value().to_string();
                    this.create_worktree(repo, &v);
                }
            }
            cx.notify();
        })
        .detach();
        let fs = files_ops::Fs::new(window, cx);
        cx.subscribe_in(&fs.name, window, |this: &mut Self, _, ev: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                this.fs_commit(cx);
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&fs.q, window, |this: &mut Self, _, _: &gpui_kit::component::input::InputEvent, _, cx| {
            this.fs_search(cx);
            cx.notify();
        })
        .detach();
        let client = client::Client::new(window, cx);
        cx.subscribe_in(&client.url, window, |this: &mut Self, _, ev: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                this.send_request(cx);
                cx.notify();
            }
        })
        .detach();
        for area in [client.sql.clone()] {
            cx.subscribe_in(&area, window, |this: &mut Self, _, ev: &gpui_kit::component::input::InputEvent, _, cx| {
                if let gpui_kit::component::input::InputEvent::PressEnter { secondary: true, .. } = ev {
                    this.run_sql(cx);
                    cx.notify();
                }
            })
            .detach();
        }
        cx.subscribe_in(&client.db, window, |this: &mut Self, _, ev: &gpui_kit::component::input::InputEvent, _, cx| {
            if let gpui_kit::component::input::InputEvent::PressEnter { .. } = ev {
                this.run_sql(cx);
                cx.notify();
            }
        })
        .detach();
        dark_theme(cx);
        let mut s = Self {
            host,
            net,
            conn: if demo { Conn::Online } else { Conn::Connecting },
            server: String::new(),
            demo,
            runs: Vec::new(),
            tasks: Vec::new(),
            task_by: Default::default(),
            repos: Vec::new(),
            ports: Vec::new(),
            machine: None,
            sessions: Vec::new(),
            screens: HashMap::new(),
            panes: Vec::new(),
            zoom: false,
            sent_sizes: HashMap::new(),
            win_h: 860.0,
            auto_opened: false,
            tmux: Vec::new(),
            tmux_att: HashMap::new(),
            attach_q: VecDeque::new(),
            ask_sel: 0,
            win_w: 1360.0,
            via: "",
            drawer_open: false,
            started: std::time::Instant::now(),
            events: VecDeque::new(),
            cpu_hist: VecDeque::new(),
            net_hist: VecDeque::new(),
            sampled: None,
            net_rate: None,
            prev_status: HashMap::new(),
            _home_tick: None,
            boot: None,
            _boot_tick: None,
            font: std::env::var("BRAMBLER_FONT").unwrap_or(view::MONO.into()),
            font_size: std::env::var("BRAMBLER_FONT_SIZE").ok().and_then(|v| v.parse().ok()).unwrap_or(12.0),
            cell: (8.0, 18.0),
            sel: None,
            press: None,
            pstate: HashMap::new(),
            execs: HashMap::new(),
            next_exec: 0,
            new_menu: false,
            mouse: (0.0, 0.0),
            radial: None,
            anim_gen: 0,
            restore_done: false,
            last_layout: String::new(),
            deferred_state: None,
            save_tick: 0,
            screen_gen: 0,
            last_screen: (sys::Mode::Work, false),
            notice_n: 0,
            palette: None,
            pair: None,
            exts: ext::load(),
            ext_open: false,
            race_open: false,
            cp_sel: None,
            cp_asked: std::collections::HashMap::new(),
            race_keep: None,
            den_since: Vec::new(),
            den_since_ts: -1,
            demo_tasks: Vec::new(),
            drop_wait: Default::default(),
            paste_test: std::env::args().find_map(|a| a.strip_prefix("--paste-test=").map(String::from)),
            paste_wait: Default::default(),
            rp: replay::Replay::new(),
            since_asked: false,
            ctl: control::Control::new(window, cx),
            act: activity::Activity::new(window, cx),
            review: review::Review::new(window, cx),
            accts: accounts::Accounts::new(window, cx),
            lsp: None,
            lsp_n: 0,
            restarting: false,
            health: None,
            git: git::Git::default(),
            commit_input,
            web: web::Web::new(address),
            transfers: Default::default(),
            replace_armed: None,
            clip_offer: None,
            logs: apps::Logs::new(log_filter, log_source),
            client,
            prs: pr::Prs::new(window, cx),
            ptasks: Vec::new(),
            launch,
            spaces,
            pj,
            fs,
            split_after: None,
            pending_prompts: Vec::new(),
            team_msgs: HashMap::new(),
            team_input,
            team_to: None,
            team_hidden: false,
            team_scroll: ScrollHandle::new(),
            runner,
            steer,
            steer_tab: false,
            kn: knife::Knife::default(),
            recent: recent::load(),
            mesh: Default::default(),
            vault: vault::Vault::new(window, cx),
            server_ver: 0,
            mesh_peer: 0,
            mesh_in,
            mesh_t: None,
            kn_asked: std::time::Instant::now() - std::time::Duration::from_secs(60),
            chat_mode: false,
            session_ui: std::env::args().any(|a| a == "--session-ui") || std::env::var("BRAMBLE_PANEL").is_ok(),
            chats: HashMap::new(),
            chat_open: std::collections::HashSet::new(),
            chat_scroll: ScrollHandle::new(),
            chat_for: None,
            run_out: Vec::new(),
            running: None,
            run_title: String::new(),
            tunnels: HashMap::new(),
            art_next: None,
            notice_at: std::time::Instant::now(),
            mouse_down_in: None,
            last_motion: None,
            wheel_acc: 0.0,
            blocks: HashMap::new(),
            opened: HashSet::new(),
            view: View::Board,
            expanded: HashSet::new(),
            cc_tools: 0,
            cc_think: false,
            cc_size: 13.,
            cc_auto: crate::tools::auto_on(),
            draft: String::new(),
            composer,
            want_focus: Some(true),
            new_kind: AgentKind::Claude,
            placeholder: String::new(),
            repo_pick: 0,
            scroll: ScrollHandle::new(),
            focus,
            notice: None,
            mode: sys::Mode::Work,
            sys: sys::Sys::default(),
            confirm: None,
            size_owner: HashMap::new(),
            taken: None,
            _rx: rx,
        };
        s._home_tick = Some(Self::home_ticker(cx));
        s.review_subscribe(window, cx);
        s.activity_subscribe(window, cx);
        s.control_subscribe(window, cx);
        // --home: open on the dashboard instead of filling the grid with running agents
        if std::env::args().any(|a| a == "--home" || a.starts_with("--edit=") || a.starts_with("--mode=")) {
            s.auto_opened = true;
            s.restore_done = true;
        }
        if demo {
            demo::fill(&mut s);
        } else if !std::env::args().any(|a| a == "--no-boot") {
            s.boot = Some(boot::Boot::new(&s.host));
            s._boot_tick = Some(Self::boot_ticker(cx));
        }
        // BRAMBLER_MODE=procs|units|files opens that tab (used to check screens)
        match std::env::args().find_map(|a| a.strip_prefix("--mode=").map(String::from)).or_else(|| std::env::var("BRAMBLER_MODE").ok()).as_deref() {
            Some("procs") => s.set_mode(sys::Mode::Procs),
            Some("units") => s.set_mode(sys::Mode::Units),
            Some("files") => s.set_mode(sys::Mode::Files),
            Some("git") => s.set_mode(sys::Mode::Git),
            Some("web") => s.set_mode(sys::Mode::Web),
            Some("prs") => s.open_prs(),
            Some("logs") => s.open_logs("system:".into()),
            Some("client") => s.set_mode(sys::Mode::Client),
            _ => {}
        }
        // --edit=PATH opens a VM file in the editor (used to check the language server)
        if let Some(path) = std::env::args().find_map(|a| a.strip_prefix("--edit=").map(String::from)) {
            s.show_file(path.clone());
            cx.spawn_in(window, async move |this, cx| {
                for _ in 0..60 {
                    cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                    let done = this.update_in(cx, |s, w, cx| {
                        let ready = s.sys.file.as_ref().map_or(false, |f| f.path == path);
                        if ready {
                            s.set_mode(sys::Mode::Files);
                            s.start_edit(w, cx);
                        }
                        ready
                    });
                    if done.unwrap_or(true) {
                        break;
                    }
                }
            })
            .detach();
        }
        // --http=URL and --sql=DB::SQL fill the client and run (used to check screens)
        for a in std::env::args() {
            if let Some(url) = a.strip_prefix("--http=") {
                s.client.url.update(cx, |st, cx| st.set_value(url.to_string(), window, cx));
                s.set_mode(sys::Mode::Client);
                s.send_request(cx);
            } else if let Some((db, sql)) = a.strip_prefix("--sql=").and_then(|x| x.split_once("::")) {
                s.client.db.update(cx, |st, cx| st.set_value(db.to_string(), window, cx));
                s.client.sql.update(cx, |st, cx| st.set_value(sql.to_string(), window, cx));
                s.client.tab = client::Tab::Sql;
                s.set_mode(sys::Mode::Client);
                s.run_sql(cx);
            }
        }
        // --launch / --launch=team opens the launcher (used to check screens)
        if let Some(a) = std::env::args().find(|a| a.starts_with("--launch")) {
            let who = if a.ends_with("team") { launch::Who::Team(AgentKind::Claude, vec![Some(AgentKind::Claude), None]) } else { launch::Who::Solo(Some(AgentKind::Claude)) };
            s.open_launcher(who, None);
        }
        // --launch-wt opens the launcher on "new worktree" with that box focused (used to check typing)
        if std::env::args().any(|a| a == "--launch-wt") {
            s.open_launcher(launch::Who::Solo(Some(AgentKind::Claude)), None);
            s.launch_new_worktree(None);
            s.launch.focus = false;
            s.launch.wt_name.update(cx, |st, cx| st.focus(window, cx));
        }
        // --radial=start|go opens the ring in the middle (used to check screens)
        if let Some(k) = std::env::args().find_map(|a| a.strip_prefix("--radial=").map(String::from)) {
            s.mouse = (700.0, 420.0);
            s.open_radial(if k == "go" { radial::Kind::Go } else { radial::Kind::Start });
        }
        // --review-demo shows the review screen on a made-up diff (used to check screens)
        if std::env::args().any(|a| a == "--review-demo") {
            use bramble_proto::{FileDiff, Hunk};
            s.git.file = Some(("src/lib.rs".into(), false, Some(FileDiff { path: "src/lib.rs".into(), added: 2, removed: 1, hunks: vec![Hunk { header: "@@ -10,3 +10,4 @@".into(), lines: vec![(' ', "fn total(xs: &[u32]) -> u32 {".into()), ('-', "    xs.iter().sum()".into()), ('+', "    let mut t = 0;".into()), ('+', "    for x in xs { t += x }".into()), (' ', "}".into())] }] })));
            s.review.comments.push(review::Comment { path: "src/lib.rs".into(), line: 10, tag: '+', code: "let mut t = 0;".into(), text: "sum() was fine, why the loop?".into() });
            s.review.sel = Some(("src/lib.rs".into(), 11, '+'));
            s.set_mode(sys::Mode::Git);
        }
        // --activity[=usage|rewind] shows the activity card with made-up data (used to check screens)
        if let Some(a) = std::env::args().find(|a| a.starts_with("--activity")) {
            use bramble_proto::{AccountUsage, InboxItem, InboxKind, SessionUsage, Tokens, UsageReport};
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            if !a.contains("live") {
            s.act.inbox = vec![
                InboxItem { id: 2, ts: t - 120, kind: InboxKind::NeedsYou, title: "herd-vm asks to run a command".into(), body: "Bash(cargo test --release)\n\nDo you want to proceed?\n1. Yes\n2. Yes, and don't ask again\n3. No".into(), tmux: Some("herd-vm-claude".into()), cwd: "/home/herd/work/herd-vm".into(), options: vec!["1. Yes".into(), "2. Yes, and don't ask again".into(), "3. No".into()] },
                InboxItem { id: 1, ts: t - 3600, kind: InboxKind::Done, title: "swan finished".into(), body: "All 14 tests pass.".into(), tmux: Some("swan-brownie".into()), cwd: "/home/herd/work/swan".into(), options: vec![] },
            ];
            let tk = |n: u64| Tokens { input: n, output: n / 8, cache_read: n * 20, cache_write: n / 3 };
            s.act.usage = Some(UsageReport { ts: t, accounts: vec![AccountUsage { id: "default".into(), w5h: tk(900_000), d7: tk(7_000_000), usd_5h: 31.4, usd_7d: 212.8, window_ends: Some(t + 5400), limited_until: None }, AccountUsage { id: "work".into(), w5h: tk(120_000), d7: tk(900_000), usd_5h: 4.1, usd_7d: 33.0, window_ends: None, limited_until: Some(t + 1800) }], sessions: vec![SessionUsage { name: "herd-vm-claude".into(), account: "default".into(), cwd: "/home/herd/work/herd-vm".into(), model: "opus".into(), total: tk(2_000_000), w5h: tk(500_000), usd: 88.2, context: 142_000, last: t - 30 }, SessionUsage { name: "swan-brownie".into(), account: "work".into(), cwd: "/home/herd/work/swan".into(), model: "sonnet".into(), total: tk(300_000), w5h: tk(50_000), usd: 6.9, context: 41_000, last: t - 3600 }] });
            }
            s.open_activity(if a.contains("mission") { activity::Tab::Mission } else if a.contains("usage") { activity::Tab::Usage } else if a.contains("rewind") { activity::Tab::Rewind } else { activity::Tab::Inbox });
        }
        // --control[=devices|audit] opens the control card (used to check screens)
        if let Some(a) = std::env::args().find(|a| a.starts_with("--control")) {
            s.open_control(if a.contains("devices") { control::Tab::Devices } else if a.contains("audit") { control::Tab::Audit } else { control::Tab::Rules });
        }
        // --replay opens the replay card (used to check screens)
        if std::env::args().any(|a| a == "--replay") {
            s.open_replay();
        }
        // --ask shows the needs-you banner on a made-up item (used to check screens)
        if std::env::args().any(|a| a == "--ask") {
            use bramble_proto::{InboxItem, InboxKind};
            s.act.inbox = vec![InboxItem { id: 9, ts: 0, kind: InboxKind::NeedsYou, title: "herd-vm asks to run a command".into(), body: "Bash(cargo test --release)\n\nDo you want to proceed?\n1. Yes\n2. Yes, and don't ask again\n3. No".into(), tmux: Some("herd-vm-claude".into()), cwd: "/home/herd/work/herd-vm".into(), options: vec!["1. Yes".into(), "2. Yes, and don't ask again".into(), "3. No".into()] }];
        }
        // --accounts opens the accounts card (used to check screens)
        if std::env::args().any(|a| a == "--accounts") {
            s.open_accounts();
        }
        if std::env::args().any(|a| a == "--digest") {
            let now = activity::now_s() as u64;
            let t = |id, title: &str, repo: &str, state, a, r, f| bramble_proto::DigestTask { id, title: title.into(), repo: repo.into(), state, added: a, removed: r, files: f };
            s.on_knife(ServerMsg::Digest(bramble_proto::Digest {
                since: now - 12 * 3600,
                now,
                headline: "2 tasks ready for review, 1 scheduled job failed".into(),
                tasks: vec![t(1, "Split the scheduler into its own crate", "work/bramble", bramble_proto::TaskState::Review, 412, 96, 9), t(2, "Fix the beam listing sort", "work/bramble", bramble_proto::TaskState::Review, 18, 4, 2), t(3, "Port the phone cards screen", "work/lookout", bramble_proto::TaskState::Working, 0, 0, 0)],
                done: vec![bramble_proto::JobDone { id: 4, at: now - 5 * 3600, what: "cargo test".into(), ok: false, tail: "error[E0432]: unresolved import `bramble_beam`".into() }, bramble_proto::JobDone { id: 5, at: now - 7 * 3600, what: "task \"night tests\" started".into(), ok: true, tail: String::new() }],
                pending: 1,
                cards: 0,
                needs_you: vec![],
                dropped: vec!["notes.pdf".into()],
            }));
        }
        if std::env::args().any(|a| a == "--mesh") {
            let now = activity::now_s() as u64;
            let m = |from: &str, to: &str, kind: &str, text: &str, unread| bramble_proto::MeshMsg { from: from.into(), to: to.into(), at: now, kind: kind.into(), text: text.into(), context: String::new(), task: String::new(), link: None, brief: None, unread };
            s.mesh = bramble_proto::MeshView {
                up: true,
                peers: vec![bramble_proto::MeshPeer { name: "friend-a".into(), ip: "10.7.0.2".into() }, bramble_proto::MeshPeer { name: "friend-b".into(), ip: "10.7.0.3".into() }],
                recent: vec![m("friend-a", "", "result", "Branch ready: fixed the flaky parser test in /home/friend/work/parser", true), m("you", "friend-a", "chat", "Can your agent look at the lexer error handling?", false)],
            };
        }
        if std::env::args().any(|a| a == "--vault-live") {
            s.vault.open = true;
        }
        if std::env::args().any(|a| a == "--vault") {
            let m = |n: &str, g: &str, k: &[&str]| bramble_proto::VaultModule { name: n.into(), group: g.into(), keys: k.iter().map(|x| x.to_string()).collect() };
            s.server_ver = 36;
            s.vault.mods = vec![m("infra", "infra", &["mesh.my_mesh_ip", "vm.public_ip"]), m("PostMortem", "projects", &["OPENAI_API_KEY", "DB_URL"]), m("bramble", "projects", &["GITHUB_TOKEN"]), m("ntfy", "local", &["token"])];
            s.open_vault();
            s.vault.mods_unfold_demo();
        }
        // --library opens the extension library; --palette=QUERY opens cmd+K with a query (used to check screens)
        if std::env::args().any(|a| a == "--cards") {
            let now = activity::now_s() as u64;
            s.on_knife(ServerMsg::Card(bramble_proto::AskCard { id: 1, from: "herd-vm".into(), title: "ship?".into(), at: now - 300, body: bramble_proto::CardBody::Question { text: "The migration drops a column. Run it on the live database now?".into(), options: vec!["Run it".into(), "Wait for me".into()], free: false } }));
            s.on_knife(ServerMsg::Card(bramble_proto::AskCard { id: 4, from: "Claude chat (connector)".into(), title: "allow: connect a Claude chat to bramble?".into(), at: now - 5, body: bramble_proto::CardBody::Question { text: "allow: connect a Claude chat to bramble? Type the 6-character code the sign-in page shows.".into(), options: vec!["deny".into()], free: true } }));
            s.task_by.insert(1, "Claude chat".into());
            s.task_by.insert(2, "Minhaj".into());
            s.on_knife(ServerMsg::Card(bramble_proto::AskCard { id: 3, from: "Claude app (drive)".into(), title: "allow: run a command?".into(), at: now - 20, body: bramble_proto::CardBody::Question { text: "allow: run `cargo test` in bramble?".into(), options: vec!["allow".into(), "deny".into()], free: false } }));
            s.on_knife(ServerMsg::Card(bramble_proto::AskCard { id: 2, from: "refactor".into(), title: "plan".into(), at: now - 60, body: bramble_proto::CardBody::Plan { text: "My plan for the auth cleanup. Strike what you do not want.".into(), items: ["Split auth.rs in three modules", "Move the token tests next to the code", "Delete the old session cache", "Update the docs"].iter().map(|t| bramble_proto::PlanItem { text: t.to_string(), state: "pending".into() }).collect() } }));
            s.on_knife(ServerMsg::Schedules(vec![bramble_proto::Scheduled { id: 9, at: now + 6 * 3600, job: bramble_proto::Job::Task { repo: "/work/herd-vm".into(), title: "update all the dependencies".into(), prompt: String::new(), kind: AgentKind::Claude }, by: "mac".into() }]));
        }
        if std::env::args().any(|a| a == "--beam") {
            s.kn.beam_open = true;
            s.kn.beam_dir = "/home/herd/beam".into();
            s.kn.beam_seen = true;
            let now = activity::now_s() as u64;
            s.kn.beam = vec![bramble_proto::BeamFile { name: "invoice-nov.pdf".into(), size: 482_113, mtime: now - 600 }, bramble_proto::BeamFile { name: "screenshot-2026-12-08.png".into(), size: 2_911_004, mtime: now - 7200 }];
        }
        if std::env::args().any(|a| a == "--steer") {
            s.steer_tab = true;
        }
        if std::env::args().any(|a| a == "--race") {
            s.race_open = true;
            {
                for (i, (st, a, r, f)) in [(bramble_proto::TaskState::Review, 41, 12, 4), (bramble_proto::TaskState::Review, 14, 3, 2), (bramble_proto::TaskState::Working, 5, 0, 1)].into_iter().enumerate() {
                    s.demo_tasks.push(bramble_proto::TaskInfo { id: i as u32 + 1, title: format!("fix the flaky reconnect test (race {}/3)", i + 1), repo: "/r".into(), worktree: String::new(), branch: format!("bramble/fix-flaky-{}", i + 1), base: "main".into(), state: st, runs: vec![], added: a, removed: r, files: f, created_at: 1 });
                }
            }
        }
        if std::env::args().any(|a| a == "--library") {
            s.ext_open = true;
        }
        if let Some(q) = std::env::args().find_map(|a| a.strip_prefix("--palette=").map(str::to_string)) {
            s.open_palette();
            if let Some(p) = &mut s.palette {
                p.query = q;
            }
        }
        // --pair shows the pairing card with a sample link (no server needed)
        if std::env::args().any(|a| a == "--pair") {
            let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            s.pair = Some(pair::Pair { link: "bramble://pair?server=00e14ec2a687e22ca6bf425bf2a9fe159942b2cc4b304a5688f8fb41c5905f28&token=SAMPLEONLY".into(), expires: t + 600 });
        }
        // --spaces pins the workspace list (used to check screens)
        if std::env::args().any(|a| a == "--spaces") {
            s.spaces.pinned = true;
        }
        // --preview=PORT opens the preview on a VM port
        if let Some(port) = std::env::args().find_map(|a| a.strip_prefix("--preview=").and_then(|p| p.parse().ok())) {
            s.set_mode(sys::Mode::Web);
            s.web.waiting = Some(port);
        }
        // BRAMBLER_VIEW=run:N|term:N opens that directly (used to check screens)
        if let Some(v) = std::env::args().find_map(|a| a.strip_prefix("--view=").map(String::from)).or_else(|| std::env::var("BRAMBLER_VIEW").ok()) {
            match v.split_once(':').and_then(|(k, n)| Some((k, n.parse::<u32>().ok()?))) {
                Some(("term", n)) => s.go(View::Term(n)),
                Some(("run", n)) => s.go(View::Run(n)),
                _ => {}
            }
        }
        s
    }

    pub(crate) fn say(&mut self, err: bool, text: String) {
        self.notice = Some((err, tools::tidy(&text)));
        self.notice_n += 1;
        self.notice_at = std::time::Instant::now();
    }

    fn send(&self, m: ClientMsg) {
        let _ = self.net.send(m);
    }

    fn on_event(&mut self, ev: Event, cx: &mut Context<Self>) {
        if std::env::var("BRAMBLER_LOG").is_ok() {
            // ponytail: ground truth for tests when the window is covered and not repainting
            let what = match &ev {
                Event::Connecting => "connecting".to_string(),
                Event::Via(v) => format!("via {v}"),
                Event::Connected => "connected".to_string(),
                Event::Lost(e) => format!("lost: {e}"),
                Event::Msg(ServerMsg::Artifacts { items, .. }) => format!("Artifacts: {} files", items.len()),
                // tokens, clipboard text and file contents stay out of logs
                Event::Msg(ServerMsg::Jupyter { port, .. }) => format!("Jupyter on :{port}"),
                Event::Msg(ServerMsg::Clip { from, .. }) => format!("Clip from {from}"),
                Event::Msg(ServerMsg::VaultValue { module, key, .. }) => format!("VaultValue {module}/{key} (value hidden)"),
                Event::Msg(ServerMsg::Chunk { offset, data, .. }) => format!("Chunk at {offset}, {} bytes", data.len()),
                Event::Msg(ServerMsg::TailLines { lines, .. }) => format!("TailLines: {}", lines.len()),
                Event::Msg(ServerMsg::HttpResp { status, ms, .. }) => format!("HttpResp {status} in {ms} ms"),
                Event::Msg(ServerMsg::DbResult { rows, error, .. }) => format!("DbResult: {} rows{}", rows.len(), if error.is_some() { ", error" } else { "" }),
                Event::Msg(m) => format!("{:?}", m).chars().take(if std::env::var("BRAMBLER_LOG").as_deref() == Ok("full") { 4000 } else { 60 }).collect(),
            };
            eprintln!("[brambler] {what}");
        }
        if let Some(b) = self.boot.as_mut() {
            match &ev {
                Event::Connecting => b.step(0, format!("dialing {} over ssh", self.host)),
                Event::Via(v) => b.log(format!("transport: {}", if *v == "quic" { "quic (iroh, survives network switches)" } else { "ssh bridge" }), 1),
                Event::Connected => b.step(1, "link up / brambled answered".into()),
                Event::Lost(e) => b.log(format!("link lost: {e} (retrying)"), 2),
                Event::Msg(ServerMsg::Welcome { server, version }) => b.step(2, format!("handshake ok / {server} speaks v{version}")),
                Event::Msg(ServerMsg::Machine(m)) => b.step(3, format!("vitals / {} cores, {} ram, load {:.2}", m.cores, crate::view::human_bytes(m.mem_total), m.load1)),
                Event::Msg(ServerMsg::Tmux(v)) => b.step(4, format!("{} sessions on the wire / {} agents", v.len(), v.iter().filter(|t| t.agent.is_some()).count())),
                Event::Msg(ServerMsg::Repos(v)) => b.step(5, format!("{} projects indexed", v.len())),
                _ => {}
            }
        }
        match ev {
            Event::Connecting => {
                if !matches!(self.conn, Conn::Lost(_)) {
                    self.conn = Conn::Connecting
                }
            }
            Event::Connected => {
                self.conn = Conn::Online;
                self.restarting = false;
                self.activity_online();
                // The server forgot what this device had open.
                self.opened.clear();
                self.attach_q.clear();
                self.sent_sizes.clear();
                self.taken = None;
                self.execs.clear();
                self.team_msgs.clear();
                self.pstate.clear();
                for id in self.panes.clone() {
                    self.query_info(id);
                }
                for id in self.panes.clone() {
                    self.send(ClientMsg::Subscribe { session: id });
                }
                self.watch();
                self.send(ClientMsg::WatchNet { on: true });
                self.event(view::GREEN, format!("link up / {}", self.host));
                if self.mode == sys::Mode::Files {
                    let p = self.sys.dir.as_ref().map_or("~".to_string(), |d| d.0.clone());
                    self.send(ClientMsg::ListDir { path: p });
                }
                self.open_needed();
                self.scan_spaces();
                self.ask_layout();
                while !self.transfers.is_empty() {
                    self.end_transfer(Err("the link dropped; try again".into()));
                }
                if self.mode == sys::Mode::Logs {
                    self.logs_start();
                }
            }
            Event::Via(v) => self.via = v,
            Event::Lost(e) => {
                self.event(view::RED, format!("link lost: {e}"));
                self.conn = Conn::Lost(e)
            }
            Event::Msg(m) => match m {
                ServerMsg::Welcome { server, version } => {
                    self.server = server;
                    self.server_ver = version;
                }
                ServerMsg::Runs(r) => {
                    self.runs = r;
                    self.open_needed();
                }
                ServerMsg::RunInfo(r) => {
                    match self.runs.iter_mut().find(|x| x.id == r.id) {
                        Some(x) => *x = r,
                        None => self.runs.push(r),
                    }
                    self.open_needed();
                }
                ServerMsg::Sessions(v) => {
                    self.sessions = v;
                    let dead: Vec<SessionId> = self.panes.iter().copied().filter(|p| !self.sessions.iter().any(|s| s.id == *p && s.alive)).collect();
                    for d in dead {
                        self.close_pane(d);
                    }
                }
                ServerMsg::Spawned { session } => {
                    if let Some(name) = self.attach_q.pop_front() {
                        self.tmux_att.insert(name, session);
                    }
                    // the "attaching..." / "starting..." notice is done once the pane exists
                    if self.notice.as_ref().map_or(false, |(err, t)| !err && (t.starts_with("attaching") || t.starts_with("starting"))) {
                        self.notice = None;
                    }
                    self.go(View::Term(session));
                }
                ServerMsg::Team { lead, workers } => {
                    for n in std::iter::once(lead).chain(workers) {
                        self.open_tmux(&n);
                    }
                }
                ServerMsg::Tmux(v) => {
                    // agents changing state become feed lines
                    for t in v.iter().filter(|t| t.agent.is_some()) {
                        let was = self.prev_status.insert(t.name.clone(), t.status);
                        if was.is_some() && was != Some(t.status) {
                            let (c, st) = match t.status {
                                AgentStatus::NeedsYou => (view::RED, "needs you"),
                                AgentStatus::Working => (view::AMBER, "started working"),
                                AgentStatus::Idle => (view::GREEN, "finished"),
                                AgentStatus::Unknown => (view::FAINT, "is ready"),
                            };
                            self.event(c, format!("{} {st}", side::pretty(t)));
                            // attention feed: the Mac tells you when an agent needs you or finishes, unless you are looking at it
                            let looking = matches!(self.view, View::Term(id) if self.tmux_att.get(&t.name) == Some(&id));
                            let done = t.status == AgentStatus::Idle && was == Some(AgentStatus::Working);
                            if !looking && !self.demo && (t.status == AgentStatus::NeedsYou || done) {
                                tools::notify_mac(&format!("{} {st}", side::pretty(t)), if done { "ready for review" } else { "waiting on you" });
                            }
                        }
                    }
                    self.tmux = v;
                    self.deliver_prompts();
                    // on launch the saved layout comes back; with none, whatever needs you
                    if let Some((k, sh, d)) = self.deferred_state.take() {
                        self.on_state(k, sh, d);
                    }
                    if self.restore_done {
                        self.auto_open();
                    }
                }
                ServerMsg::State { key, shared, data, .. } => self.on_state(key, shared, data),
                ServerMsg::Frame(f) => self.screens.entry(f.session).or_default().apply(f),
                ServerMsg::Exited { .. } => self.send(ClientMsg::ListSessions),
                ServerMsg::Tasks(t) => {
                    self.tasks = t;
                    self.race_settle();
                }
                ServerMsg::Mesh(v) => self.mesh = v,
                ServerMsg::TaskOrigins(v) => self.task_by.extend(v.into_iter().map(|o| (o.task, o.by))),
                ServerMsg::ProjectDone { path } => self.on_project_done(path),
                ServerMsg::ArtifactNew { .. } => self.list_artifacts(),
                ServerMsg::MeshCode { code } => {
                    cx.write_to_clipboard(ClipboardItem::new_string(code));
                    self.say(false, "Your code is copied. Send it to your friend; they press Join.".into());
                }
                m @ (ServerMsg::Vault(_) | ServerMsg::VaultValue { .. }) => self.on_vault(m, cx),
                ServerMsg::Repos(r) => {
                    self.set_repos(r);
                    if self.mode == sys::Mode::Files && self.sys.root.is_none() {
                        let last = self.recent.iter().find(|(k, _)| *k == 'w').map(|(_, n)| n.clone());
                        if let Some(root) = last.or_else(|| self.repos.get(self.repo_pick).map(|r| r.path.clone())) {
                            self.open_workspace(root, false);
                        }
                    }
                }
                ServerMsg::Ports(p) => self.ports = p,
                ServerMsg::Machine(m) => {
                    let push = |q: &mut VecDeque<f32>, v: f32| {
                        q.push_back(v);
                        while q.len() > home::HIST {
                            q.pop_front();
                        }
                    };
                    push(&mut self.cpu_hist, m.cpu);
                    self.sampled = Some(std::time::Instant::now());
                    self.machine = Some(m);
                }
                ServerMsg::ExecOut { id, data, stderr } => self.exec_out(id, data, stderr),
                ServerMsg::ExecDone { id, .. } => self.exec_done(id),
                ServerMsg::Git(info) => self.git.info = Some(info),
                ServerMsg::Prs { repo, items } => self.on_prs(repo, items),
                ServerMsg::PrDetail { repo, pr, body, diff, diff_truncated, checks, comments } => self.on_pr_detail(pr::PrDetail { repo, pr, body, diff, diff_truncated, checks, comments }),
                ServerMsg::PrDone { repo, number, ok, msg } => self.on_pr_done(repo, number, ok, msg),
                ServerMsg::ProjectTasks { items, .. } => self.ptasks = items,
                ServerMsg::PairLink { link, expires } => self.on_pair_link(link, expires),
                ServerMsg::Bye { .. } => self.restarting = true,
                ServerMsg::Recordings(v) => self.on_recordings(v),
                ServerMsg::ReplayStart { stream, cols, rows, .. } => self.on_replay_start(stream, cols, rows),
                ServerMsg::ReplayFrame { stream, t_ms, data } => self.on_replay_frame(stream, t_ms, data),
                ServerMsg::ReplayResize { stream, t_ms, cols, rows } => self.on_replay_resize(stream, t_ms, cols, rows),
                ServerMsg::ReplayEnd { stream } => self.on_replay_end(stream),
                ServerMsg::Since { ts, items } => self.on_since(ts, items),
                ServerMsg::Policy(p) => self.on_policy(p),
                ServerMsg::RuleSuggestions { scope, rules } => {
                    if scope == self.ctl.scope {
                        self.ctl.sugg = rules;
                    }
                }
                ServerMsg::Devices(d) => self.ctl.devices = d,
                ServerMsg::Audit(a) => self.ctl.audit = a,
                ServerMsg::Inbox(v) => self.on_inbox(v),
                m @ (ServerMsg::Card(_) | ServerMsg::CardAnswered { .. } | ServerMsg::Schedules(_) | ServerMsg::Rails(_) | ServerMsg::Heard { .. } | ServerMsg::Beam { .. } | ServerMsg::TaskExtras(_) | ServerMsg::Ext { .. } | ServerMsg::Digest(_) | ServerMsg::ScheduleDone(_)) => self.on_knife(m),
                ServerMsg::Checkpoints { tmux, list } => self.on_checkpoints(tmux, list),
                ServerMsg::CheckpointDone { ok, msg } => self.on_checkpoint_done(ok, msg),
                ServerMsg::Usage(u) => self.act.usage = Some(u),
                ServerMsg::AccountList(l) => self.on_accounts(l),
                ServerMsg::AccountLoginUrl { id, url, tmux } => self.on_account_login_url(id, url, tmux),
                ServerMsg::AccountDone { ok, msg } => self.on_account_done(ok, msg),
                ServerMsg::LspOut { id, data } => self.on_lsp_out(id, &data, cx),
                ServerMsg::LspExit { id, stderr_tail, .. } => {
                    if self.lsp.as_ref().map_or(false, |c| c.id() == id) {
                        self.lsp = None;
                        self.say(true, format!("language server stopped: {}", stderr_tail.lines().last().unwrap_or("")));
                    }
                }
                ServerMsg::Health { load1, cores, .. } => self.health = Some((load1, cores)),
                ServerMsg::Worktrees { all, repos } => self.on_trees(all, repos),
                ServerMsg::WorktreeDone { ok, msg, path, .. } => self.on_worktree_done(ok, msg, path),
                ServerMsg::TmuxDone { ok, msg, .. } => self.on_done(ok, msg),
                ServerMsg::Artifacts { base, items } => {
                    self.web.files = Some((base, items));
                    self.web_autoreload(cx);
                    self.web_news();
                }
                ServerMsg::GitDiff { path, staged, diff, .. } => {
                    if self.git.file.as_ref().map_or(false, |f| f.0 == path && f.1 == staged) {
                        self.git.file = Some((path, staged, diff));
                    }
                }
                ServerMsg::TaskDiff { task, files } => {
                    if self.git.task.as_ref().map_or(false, |t| t.0 == task) {
                        self.git.task = Some((task, files));
                    }
                }
                ServerMsg::SearchResults { query, hits, .. } => {
                    if !self.fs_hits(&query, &hits) {
                        self.palette_results(query, hits)
                    }
                }
                ServerMsg::TeamMsg(m) => {
                    if m.from != "you" && !m.delivered {
                        self.event(view::AMBER, format!("{} queued a message for {}", m.from, m.to));
                    }
                    team::upsert(self.team_msgs.entry(m.team.clone()).or_default(), m);
                    self.team_scroll.scroll_to_bottom();
                }
                ServerMsg::TeamLog { team, msgs } => {
                    self.team_msgs.insert(team, msgs);
                    self.team_scroll.scroll_to_bottom();
                }
                ServerMsg::Net(n) => {
                    // log scale so a quiet link still shows and a burst doesn't flatten history
                    let f = ((1.0 + (n.rx_bps + n.tx_bps) as f32).ln() / (1.0 + 50e6f32).ln()).clamp(0.0, 1.0);
                    self.net_hist.push_back(f);
                    while self.net_hist.len() > home::HIST {
                        self.net_hist.pop_front();
                    }
                    self.net_rate = Some((n.rx_bps, n.tx_bps));
                }
                ServerMsg::Transcript { run, start, blocks } => {
                    let stick = self.at_bottom();
                    let v = self.blocks.entry(run).or_default();
                    v.truncate(start as usize);
                    v.extend(blocks);
                    if stick {
                        self.scroll.scroll_to_bottom();
                    }
                    self.auto_answer();
                }
                ServerMsg::Block { run, index, block } => {
                    let stick = self.at_bottom(); // follow the stream only if the reader is already at the end
                    let v = self.blocks.entry(run).or_default();
                    match v.get_mut(index as usize) {
                        Some(b) => *b = block,
                        None => v.push(block),
                    }
                    if stick {
                        self.scroll.scroll_to_bottom();
                    }
                    self.auto_answer();
                }
                ServerMsg::RunStarted { run } => {
                    self.opened.insert(run); // the starter receives its transcript unasked
                    self.view = View::Run(run);
                }
                ServerMsg::Error(e) => {
                    if self.vault.open {
                        self.vault_note(Some((e.clone(), true)));
                    }
                    self.event(view::RED, e.clone());
                    self.say(true, e)
                }
                ServerMsg::Done { what } => {
                    self.say(false, what);
                    if self.mode == sys::Mode::Git {
                        self.git_refresh();
                        if let Some((path, staged, _)) = self.git.file.clone() {
                            if let Some(repo) = self.repos.get(self.repo_pick).map(|r| r.path.clone()) {
                                self.send(ClientMsg::GitDiff { repo, path, staged });
                            }
                        }
                    }
                }
                ServerMsg::Procs(v) => self.sys.procs = v,
                ServerMsg::Units(v) => self.sys.units = v,
                ServerMsg::Journal { unit, lines, .. } => self.sys.journal = Some((unit, lines)),
                ServerMsg::Dir { path, entries } => {
                    let mut e = entries;
                    e.sort_by_key(|x| (!matches!(x.kind, bramble_proto::EntryKind::Dir), x.name.starts_with('.'), x.name.to_lowercase()));
                    self.sys.tree.insert(path.clone(), e.clone());
                    self.sys.dir = Some((path, e));
                    self.sys.file_sel = self.sys.file_sel.min(self.sys.dir.as_ref().map_or(0, |d| d.1.len()));
                }
                ServerMsg::File { path, data, size, mtime, truncated } => {
                    let binary = data.iter().take(8000).any(|b| *b == 0);
                    let text = String::from_utf8_lossy(&data).into_owned();
                    if !binary {
                        self.remember('f', &path);
                    }
                    if !self.sys.tabs.contains(&path) {
                        self.sys.tabs.push(path.clone());
                        if self.sys.tabs.len() > 12 {
                            self.sys.tabs.remove(0);
                        }
                    }
                    match self.sys.goto.clone() {
                        Some((p, line)) if p == path => self.sys.view_scroll.scroll_to_item((line as usize).saturating_sub(6)),
                        _ => self.sys.goto = None,
                    }
                    self.sys.file = Some(sys::OpenFile { path, text, size, mtime, truncated, binary });
                }
                ServerMsg::Chunk { path, offset, data, size, eof } => self.on_chunk(path, offset, data, size, eof),
                ServerMsg::ChunkAck { path, received } => self.on_chunk_ack(&path, received),
                ServerMsg::ChunkErr { path, error } => {
                    if self.transfers.front().map_or(false, |t| apps::same_file(&t.remote, &path)) {
                        self.end_transfer(Err(error));
                    } else {
                        self.say(true, error);
                    }
                }
                ServerMsg::Clip { text, from } => {
                    if from != transport::device_name() {
                        self.clip_offer = Some((text, from));
                    }
                }
                ServerMsg::TailLines { id, lines } => self.on_tail(id, lines),
                ServerMsg::HttpResp { id, status, headers, body, truncated, ms, error } => {
                    let body = String::from_utf8_lossy(&body).into_owned();
                    self.on_http(id, client::Reply { status, headers, body, truncated, ms, error })
                }
                ServerMsg::DbResult { id, columns, rows, affected, truncated, ms, error } => {
                    self.on_db(id, client::Rows { columns, rows: std::rc::Rc::new(rows), affected, truncated, ms, error })
                }
                ServerMsg::TailEnd { id, error } => self.on_tail_end(id, error),
                ServerMsg::Jupyter { url, .. } => match apps::loopback_target(&url) {
                    Some(target) => self.web.jump = Some(target),
                    None => self.say(true, "the VM sent a JupyterLab address this app does not understand".into()),
                },
                ServerMsg::Show { url, title, .. } => match apps::loopback_target(&url) {
                    Some(target) => {
                        self.web.jump = Some(target);
                        self.web.title = title;
                        cx.activate(true);
                    }
                    None => self.say(true, "the VM sent an artifact address this app does not understand".into()),
                },
                ServerMsg::Wrote { path, .. } if self.on_uploaded(&path) => {}
                ServerMsg::Wrote { path, mtime } => {
                    if let Some(f) = self.sys.file.as_mut().filter(|f| f.path == path) {
                        f.mtime = mtime;
                    }
                    self.say(false, format!("saved {}", tools::short_path(&path)));
                }
                ServerMsg::Notify { title, body, tmux } => {
                    // a real macOS notification, so an agent that finished or needs you reaches you anywhere
                    tools::notify_mac(&title, &body);
                    self.event(if title.to_lowercase().contains("need") { view::RED } else { view::GREEN }, format!("{title}: {body}"));
                    self.say(title.to_lowercase().contains("need"), format!("{title}: {body}"));
                    let _ = tmux;
                }
                ServerMsg::SizeOwner { session, you, device } => {
                    if you && self.taken == Some(session) {
                        self.sent_sizes.remove(&session);
                    }
                    self.size_owner.insert(session, (you, device));
                }
                _ => {} // layout: later
            },
        }
    }

    fn at_bottom(&self) -> bool {
        let (o, m) = (self.scroll.offset(), self.scroll.max_offset());
        f32::from(m.y) <= 0.0 || f32::from(-o.y) + 40.0 >= f32::from(m.y)
    }

    /// Runs whose blocks this device needs: the one on screen, and any
    /// waiting on a decision (so the Board can show the question itself).
    fn wanted_runs(&self) -> Vec<RunId> {
        let mut v: Vec<RunId> = self.runs.iter().filter(|r| r.status == AgentStatus::NeedsYou).map(|r| r.id).collect();
        if let View::Run(id) = self.view {
            v.push(id);
        }
        v
    }

    /// Auto mode: say Allow to plain permission questions (first option Allow). Real questions are left for you.
    pub(crate) fn auto_answer(&mut self) {
        if !self.cc_auto {
            return;
        }
        let mut todo = Vec::new();
        for (run, v) in &self.blocks {
            for (i, b) in v.iter().enumerate() {
                if let Block::Ask { title, options, answered: None, .. } = b {
                    if options.first().map_or(false, |o| o.eq_ignore_ascii_case("allow")) {
                        todo.push((*run, i as u32, title.clone()));
                    }
                }
            }
        }
        for (run, i, title) in todo {
            self.answer(run, i, 0);
            self.say(false, format!("auto mode allowed: {title}"));
        }
    }

    fn open_needed(&mut self) {
        for id in self.wanted_runs() {
            self.open(id);
        }
    }

    fn open(&mut self, id: RunId) {
        if self.opened.insert(id) {
            self.send(ClientMsg::OpenRun { run: id });
        }
    }

    fn go(&mut self, v: View) {
        self.set_mode(sys::Mode::Work);
        if let View::Run(old) = self.view {
            let needs = self.runs.iter().any(|r| r.id == old && r.status == AgentStatus::NeedsYou);
            if v != View::Run(old) && !needs && self.opened.remove(&old) {
                self.send(ClientMsg::CloseRun { run: old });
            }
        }
        if let View::Term(id) = v {
            if !self.panes.contains(&id) {
                self.place_pane(id);
                self.send(ClientMsg::Subscribe { session: id });
                self.query_info(id);
                if self.panes.len() > 9 {
                    let drop = self.panes[0];
                    self.close_pane(drop);
                }
            }
            if self.view != v {
                self.sel = None;
            }
        }
        self.view = v;
        if let View::Run(id) = v {
            self.open(id);
            self.scroll.scroll_to_bottom();
        }
        // runs and the new-task view type into the composer; terminals take raw keys
        self.want_focus = Some(!matches!(v, View::Term(_)));
    }

    fn answer(&mut self, run: RunId, block: u32, option: u8) {
        self.send(ClientMsg::Answer { run, block, option });
        if let Some(Block::Ask { answered, .. }) = self.blocks.get_mut(&run).and_then(|v| v.get_mut(block as usize)) {
            *answered = Some(option); // optimistic; the server's replacement block confirms
        }
    }

    /// Latest unanswered Ask in a run, if any.
    fn pending_ask(&self, run: RunId) -> Option<(u32, &Block)> {
        self.blocks.get(&run)?.iter().enumerate().rev().find(|(_, b)| matches!(b, Block::Ask { answered: None, .. })).map(|(i, b)| (i as u32, b))
    }

    /// Send what's in the composer. True when it was consumed (clear the box).
    fn submit(&mut self, cx: &mut Context<Self>) -> bool {
        let text = self.draft.trim().to_string();
        if text.is_empty() {
            // empty Enter on a waiting question answers it with the highlighted option
            if let View::Run(run) = self.view {
                if let Some((idx, _)) = self.pending_ask(run) {
                    let s = self.ask_sel as u8;
                    self.answer(run, idx, s);
                    self.ask_sel = 0;
                }
            }
            return false;
        }
        match self.view {
            View::Term(_) | View::Live => return false, // a terminal has no composer; keys go straight to the shell
            View::Run(run) => {
                if text.starts_with('/') && self.slash(run, &text, cx) {
                    return true;
                }
                self.blocks.entry(run).or_default().push(Block::User { text: text.clone() }); // shown at once; the server's copy replaces by index
                self.send(ClientMsg::Prompt { run, text });
                self.scroll.scroll_to_bottom();
            }
            View::Board => {
                let names: Vec<String> = self.tmux.iter().filter(|t| t.agent.is_some()).map(|t| t.name.clone()).collect();
                if text.starts_with(';') {
                    let (hits, rest) = ext::by_trigger(self.ext_items(), &text);
                    match hits.first().cloned() {
                        Some(it) if it.needs_input() && rest.is_empty() => {
                            self.say(true, format!("{}: say what it is about, e.g. ;{} src/lib.rs", it.title, it.trigger));
                            return false;
                        }
                        Some(it) => self.ext_run(&it, &rest, cx),
                        None => {
                            self.say(true, "No recipe with that trigger. cmd+K > Your library lists them.".into());
                            return false;
                        }
                    }
                    return true;
                }
                match bramble_logic::intent::parse(&text, &names) {
                    Err(e) => {
                        self.say(true, e);
                        return false;
                    }
                    Ok(bramble_logic::intent::Intent::Run(cmd)) => self.run_command(cmd),
                    Ok(bramble_logic::intent::Intent::Later { h, m, text }) => match self.repos.get(self.repo_pick).map(|r| r.path.clone()) {
                        Some(repo) => {
                            let at = knife::next_at(activity::now_s(), den::tz_offset(), h, m);
                            let title: String = text.lines().next().unwrap_or("").chars().take(70).collect();
                            self.send(ClientMsg::Schedule { at: at as u64, job: bramble_proto::Job::Task { repo, title, prompt: text, kind: self.new_kind } });
                            self.say(false, format!("scheduled for {h:02}:{m:02}; the VM starts it, even if you are away"));
                        }
                        None => {
                            self.say(true, "No repository known yet.".into());
                            return false;
                        }
                    },
                    Ok(bramble_logic::intent::Intent::Tell { to, text }) => {
                        self.send(ClientMsg::TmuxPrompt { name: to.clone(), text, from: None });
                        self.say(false, format!("told {to}"));
                    }
                    Ok(bramble_logic::intent::Intent::All(text)) => {
                        for n in &names {
                            self.send(ClientMsg::TmuxPrompt { name: n.clone(), text: text.clone(), from: None });
                        }
                        self.say(false, format!("told {} agents", names.len()));
                    }
                    Ok(i @ (bramble_logic::intent::Intent::Hunt(_) | bramble_logic::intent::Intent::Race { .. })) => {
                        let (n, prompt) = match i {
                            bramble_logic::intent::Intent::Race { n, text } => (n, text),
                            bramble_logic::intent::Intent::Hunt(text) => (1, text),
                            _ => unreachable!(),
                        };
                        // A task, never a bare run: each agent works in its own worktree and branch,
                        // so the real checkout is untouched until a merge. A race is N of them on one prompt.
                        match self.repos.get(self.repo_pick).map(|r| r.path.clone()) {
                            Some(repo) => {
                                let title: String = prompt.lines().next().unwrap_or("").chars().take(70).collect();
                                for k in 1..=n {
                                    let title = if n > 1 { format!("{title} (race {k}/{n})") } else { title.clone() };
                                    self.send(ClientMsg::NewTask { repo: repo.clone(), title, prompt: prompt.clone(), kind: self.new_kind });
                                }
                                let kind = if self.new_kind == AgentKind::Agy { "agy" } else { "Claude" };
                                self.say(false, if n > 1 { format!("racing {n} {kind} hunts...") } else { format!("starting a {kind} task...") });
                            }
                            None => {
                                self.say(true, "No repository known yet. Waiting for the server's repo list.".into());
                                return false;
                            }
                        }
                    }
                }
            }
        }
        true
    }



    fn spawn_shell(&mut self) {
        self.new_session(None);
    }

    /// Open the n-th sidebar item (attaching tmux sessions as needed).
    fn open_item(&mut self, n: usize) {
        if let Some((name, pty)) = self.side_items().get(n).cloned() {
            match pty {
                Some(id) => self.go(View::Term(id)),
                None => self.open_tmux(&name),
            }
        }
    }

    fn step(&mut self, down: bool) {
        let items = self.side_items();
        let cur = match self.view {
            View::Term(id) => items.iter().position(|(n, p)| *p == Some(id) || self.tmux_att.get(n) == Some(&id)),
            _ => None,
        };
        let next = match (down, cur) {
            (true, None) => 0,
            (true, Some(i)) => (i + 1).min(items.len().saturating_sub(1)),
            (false, None) => items.len().saturating_sub(1),
            (false, Some(i)) => i.saturating_sub(1),
        };
        self.open_item(next);
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.boot.take().is_some() {
            cx.notify();
            return;
        }
        let k = &ev.keystroke;
        let m = &k.modifiers;
        if self.radial.is_some() {
            self.radial_key(&k.key, window, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        // Overlays with text boxes (launcher, accounts, rules, inbox reply): only the keys we use are
        // swallowed. Stopping every key would stop the text boxes from receiving typed characters.
        if self.new_menu {
            if k.key == "escape" {
                self.close_launcher(window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.rp.open {
            match ev.keystroke.key.as_str() {
                "escape" => self.replay_close(),
                "space" => self.rp.playing = !self.rp.playing,
                _ => return,
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.ctl.open {
            if ev.keystroke.key == "escape" {
                self.ctl.open = false;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.act.open {
            if ev.keystroke.key == "escape" {
                self.usage_closed();
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.accts.open {
            if ev.keystroke.key == "escape" {
                self.accts.open = false;
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.vault.open {
            if ev.keystroke.key == "escape" {
                self.close_vault(window, cx);
                cx.stop_propagation();
                cx.notify();
            }
            return;
        }
        if self.ext_open || self.race_open || self.kn.beam_open {
            if ev.keystroke.key == "escape" {
                self.kn.beam_open = false;
                self.ext_open = false;
                self.race_open = false;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.pair.is_some() {
            if ev.keystroke.key == "escape" {
                self.pair = None;
            }
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.palette.is_some() {
            self.palette_key(ev, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.platform && k.key == "k" {
            self.open_palette();
            window.focus(&self.focus, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.platform && m.shift && k.key == "r" {
            self.open_palette();
            if let Some(p) = &mut self.palette {
                p.query = "run".into();
            }
            window.focus(&self.focus, cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.platform && m.shift && k.key == "o" && self.mode == crate::sys::Mode::Web && !self.web.url.is_empty() {
            cx.open_url(&self.web.url);
            cx.stop_propagation();
            return;
        }
        if m.platform && m.shift && k.key == "c" {
            self.send_clipboard(cx);
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if m.platform && !m.shift {
            let to = match k.key.as_str() {
                "j" => Some(sys::Mode::Work),
                "p" => Some(sys::Mode::Procs),
                "u" => Some(sys::Mode::Units),
                "o" => Some(sys::Mode::Files),
                "g" => Some(sys::Mode::Git),
                "b" => Some(sys::Mode::Web),
                _ => None,
            };
            if let Some(to) = to {
                self.set_mode(to);
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if self.mode != sys::Mode::Work {
            if self.sys_key(ev, window, cx) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if !m.platform {
                return;
            }
            // ⌘T, ⌘N, ⌘1–9 … still work from any tab; they lead back to work
        }
        let typing = [&self.runner, &self.steer, &self.team_input, &self.commit_input, &self.web.address, &self.logs.input, &self.logs.filter, &self.client.url, &self.client.db, &self.spaces.filter, &self.spaces.rename, &self.pj.new, &self.pj.wt, &self.fs.name, &self.fs.q, &self.act.reply].iter().any(|i| i.focus_handle(cx).is_focused(window)) || [&self.composer, &self.client.headers, &self.client.body, &self.client.sql, &self.prs.body].iter().any(|i| i.focus_handle(cx).is_focused(window));
        if typing {
            // the composer edits text itself; we only take a few keys
            match (k.key.as_str(), m.platform) {
                ("escape", false) => {
                    if let (View::Run(r), true) = (self.view, self.draft.is_empty()) {
                        if self.runs.iter().any(|x| x.id == r && x.status == AgentStatus::Working) {
                            self.send(ClientMsg::Interrupt { run: r });
                            self.say(false, "interrupt sent".into());
                        }
                    }
                    self.want_focus = Some(false);
                }
                ("up" | "down", false) if self.draft.is_empty() => {
                    if let View::Run(r) = self.view {
                        if self.run_key(r, ev) {
                            cx.stop_propagation();
                        }
                    }
                }
                (_, true) if matches!(k.key.as_str(), "t" | "n" | "j" | "p" | "u" | "o" | "\\" | "." | "up" | "down" | "[" | "]" | "w") || (k.key.len() == 1 && k.key.as_bytes()[0].is_ascii_digit()) => {}
                _ => return,
            }
            if !m.platform {
                cx.notify();
                return;
            }
        }
        if let View::Run(r) = self.view {
            if self.run_key(r, ev) {
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        // In a terminal every key belongs to the shell, Esc included.
        if let View::Term(id) = self.view {
            // cmd+left/right/backspace: line start, line end, delete line (as in a Mac terminal)
            let line_edit: Option<&[u8]> = match (m.platform, k.key.as_str()) {
                (true, "left") => Some(b"\x01"),
                (true, "right") => Some(b"\x05"),
                (true, "backspace") => Some(b"\x15"),
                _ => None,
            };
            if let Some(data) = line_edit {
                self.leave_history(id);
                self.send(ClientMsg::Input { session: id, data: data.to_vec() });
                cx.stop_propagation();
                cx.notify();
                return;
            }
        }
        if let (View::Term(id), false) = (self.view, m.platform) {
            if let Some(data) = term::key_bytes(ev) {
                self.leave_history(id);
                self.sel = None;
                if let Some(sc) = self.screens.get_mut(&id) {
                    let one = std::str::from_utf8(&data).ok().filter(|s| s.chars().count() == 1).and_then(|s| s.chars().next());
                    match one {
                        Some(ch) if !ch.is_control() => sc.pred.typed(ch, (sc.cursor.row, sc.cursor.col), sc.cols, sc.alt_screen || sc.mouse, std::time::Instant::now()),
                        _ => sc.pred.reset(),
                    }
                }
                self.send(ClientMsg::Input { session: id, data });
                cx.stop_propagation();
            }
            return;
        }
        if m.platform {
            match k.key.as_str() {
                "\\" => self.toggle_spaces(),
                "[" | "]" if !self.panes.is_empty() => {
                    let i = match self.view {
                        View::Term(id) => self.panes.iter().position(|p| *p == id).unwrap_or(0),
                        _ => 0,
                    };
                    let n = self.panes.len();
                    let j = if k.key == "]" { (i + 1) % n } else { (i + n - 1) % n };
                    self.view = View::Term(self.panes[j]);
                }
                "enter" if matches!(self.view, View::Term(_)) => self.zoom = !self.zoom,
                "w" => {
                    if let View::Term(id) = self.view {
                        self.close_pane(id);
                    }
                }
                "t" => self.spawn_shell(),
                "n" => self.go(View::Board), // the new-task composer
                "up" => self.step(false),
                "down" => self.step(true),
                "c" => match self.selected_text() {
                    Some(t) => cx.write_to_clipboard(ClipboardItem::new_string(t)),
                    None => return,
                },
                "l" if self.mode == sys::Mode::Web => self.web.address.focus_handle(cx).focus(window, cx),
                "=" | "+" if self.mode == sys::Mode::Web => self.web_zoom(0.1, cx),
                "-" if self.mode == sys::Mode::Web => self.web_zoom(-0.1, cx),
                "=" | "+" => self.font_size = (self.font_size + 1.0).min(28.0),
                "-" => self.font_size = (self.font_size - 1.0).max(9.0),
                "v" => {
                    if let Some(item) = cx.read_from_clipboard() {
                        // a picture (a screenshot, a copied image) goes to the VM as a file; text pastes as before
                        let image = item.entries().iter().find_map(|e| match e {
                            gpui_kit::ClipboardEntry::Image(i) => Some(i.clone()),
                            _ => None,
                        });
                        // files copied in Finder paste like a drop
                        let files: Vec<std::path::PathBuf> = item.entries().iter().filter_map(|e| match e {
                            gpui_kit::ClipboardEntry::ExternalPaths(p) => Some(p.paths().to_vec()),
                            _ => None,
                        }).flatten().collect();
                        if let (View::Term(id), false) = (self.view, files.is_empty()) {
                            self.leave_history(id);
                            self.drop_into(id, &files);
                            cx.notify();
                            return;
                        }
                        match (self.view, item.text(), image) {
                            (View::Term(id), None, Some(img)) => {
                                self.leave_history(id);
                                self.paste_image(id, &img);
                            }
                            (View::Term(id), Some(t), _) => {
                                self.leave_history(id);
                                let mut data = b"\x1b[200~".to_vec();
                                data.extend_from_slice(t.as_bytes());
                                data.extend_from_slice(b"\x1b[201~");
                                self.send(ClientMsg::Input { session: id, data });
                            }
                            _ => {}
                        }
                    }
                }
                "." => {
                    if let View::Run(run) = self.view {
                        self.send(ClientMsg::Interrupt { run });
                    }
                }
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0" => {
                    // 1…9 answers the open question of the run on screen, or the first one waiting
                    let n = d.parse::<u8>().unwrap() - 1;
                    let run = match self.view {
                        View::Run(r) => Some(r),
                        _ => self.runs.iter().find(|r| r.status == AgentStatus::NeedsYou).map(|r| r.id),
                    };
                    let ask = run.and_then(|r| self.pending_ask(r).map(|(i, b)| (r, i, b)));
                    match ask {
                        Some((r, idx, Block::Ask { options, .. })) => {
                            if (n as usize) < options.len() {
                                self.answer(r, idx, n);
                            }
                        }
                        // nothing is asking: ⌘1…9 switches shells, as before
                        _ => {
                            // ⌘1…9: the n-th pane when panes are open, else the n-th session
                            match self.panes.get(n as usize).copied() {
                                Some(id) => self.view = View::Term(id),
                                None => self.open_item(n as usize),
                            }
                        }
                    }
                }
                _ => return,
            }
        } else {
            match k.key.as_str() {
                "up" | "down" => self.step(k.key == "down"),
                "escape" => self.go(View::Board),
                "enter" => self.want_focus = Some(true),
                _ => match k.key_char.as_deref() {
                    // a printable key while nothing is focused: jump into the composer
                    Some(c) if !m.control && !c.chars().any(|c| c.is_control()) && !matches!(self.view, View::Term(_)) => {
                        let c = c.to_string();
                        self.composer.update(cx, |st, cx| {
                            let v = format!("{}{}", st.value(), c);
                            st.set_value(v, window, cx);
                            st.focus(window, cx);
                        });
                    }
                    _ => return,
                },
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Brambler {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.win_w = f32::from(window.viewport_size().width) - self.rail_w();
        self.win_h = f32::from(window.viewport_size().height);
        self.vault_fill(window, cx);
        let ph = match self.view {
            View::Run(r) if self.pending_ask(r).is_some() => "up/down choose · enter or 1-9 answers · or type what to do instead".to_string(),
            View::Run(r) if self.runs.iter().any(|x| x.id == r && x.status == AgentStatus::Working) => "type to queue a message · esc interrupts".to_string(),
            View::Run(_) => "Reply...  (enter send · shift+enter newline)".to_string(),
            _ => "describe a task, enter starts it".to_string(),
        };
        if ph != self.placeholder {
            self.placeholder = ph.clone();
            self.composer.update(cx, |s, cx| s.set_placeholder(ph, window, cx));
        }
        // a pinned "allow:" card that wants typed text (the connector sign-in code): put the cursor in it
        let code_card = self.kn.cards.iter().find(|c| knife::is_allow(c) && matches!(c.body, bramble_proto::CardBody::Question { free: true, .. })).map(|c| c.id);
        if code_card != self.kn.code_focus {
            self.kn.code_focus = code_card;
            let ph = if code_card.is_some() { "type the code, enter sends" } else { "reply to the agent, enter sends" };
            self.act.reply.update(cx, |s, cx| {
                s.set_placeholder(ph, window, cx);
                if code_card.is_some() {
                    s.focus(window, cx);
                }
            });
            if code_card.is_some() {
                self.want_focus = None;
            }
        }
        if let Some(c) = self.want_focus.take() {
            if c && self.mode == sys::Mode::Work && !matches!(self.view, View::Term(_)) {
                self.composer.update(cx, |s, cx| s.focus(window, cx));
            } else {
                window.focus(&self.focus, cx);
            }
        }
        if matches!(self.view, View::Term(_)) {
            self.fit_panes(window);
        }
        match self.session_page() {
            Some((id, _)) if self.chat_mode && self.chat_for != Some(id) => {
                self.chat_for = Some(id);
                self.steer.update(cx, |s, cx| s.focus(window, cx));
            }
            None => self.chat_for = None,
            _ => {}
        }
        let screen = (self.mode, self.mode == sys::Mode::Work && self.view == View::Board);
        if screen != self.last_screen {
            self.last_screen = screen;
            self.screen_gen += 1;
        }
        self.sync_team();
        if std::mem::take(&mut self.launch.focus) {
            self.launch.filter.update(cx, |s, cx| s.focus(window, cx));
        }
        self.sync_web(window, cx);
        let body = self.workbench(cx);
        let root = div()
            .size_full()
            .relative()
            .bg(rgb(view::BG))
            .font_family(view::UI)
            .text_color(rgb(view::FG))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| this.on_key(ev, window, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    if this.boot.take().is_some() || std::mem::take(&mut this.new_menu) {
                        cx.notify();
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.mouse = (f32::from(ev.position.x), f32::from(ev.position.y));
                if this.term_mouse_move(ev) {
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if this.radial.is_none() && this.boot.is_none() && !this.new_menu && this.palette.is_none() {
                        this.mouse = (f32::from(ev.position.x), f32::from(ev.position.y));
                        this.open_radial(radial::Kind::Go);
                        cx.notify();
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    this.term_mouse_up(ev);
                    cx.notify();
                }),
            )
            .child(body);
        root
    }
}

/// The text widgets' theme: Caelestia dark, same tokens as the rest of the app.
fn dark_theme(cx: &mut App) {
    use gpui_kit::component::theme::{Theme, ThemeMode};
    Theme::change(ThemeMode::Dark, None, cx);
    let t = Theme::global_mut(cx);
    let c = |v: u32| -> Hsla { rgb(v).into() };
    let mut sel: Hsla = rgb(0xc9d1d9).into();
    sel.a = 0.28;
    t.colors.background = c(0x0d1117);
    t.colors.foreground = c(0xc9d1d9);
    t.colors.caret = c(0xc9d1d9);
    t.colors.selection = sel;
    t.colors.muted_foreground = c(0x8b949e);
    t.colors.input = c(0x2d333b);
    t.colors.border = c(0x2d333b);
    t.colors.ring = c(0xc9d1d9);
    t.colors.primary = c(0xc9d1d9);
    t.colors.accent = c(0x1f2630);
}

fn main() {
    let _ = VERSION; // the transport sends it in Hello
    // a crash leaves its reason in ~/Library/Logs/brambler-crash.log
    std::panic::set_hook(Box::new(|info| {
        let path = std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Library/Logs/brambler-crash.log");
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        let text = format!("[{at}] {info}\n{}\n", std::backtrace::Backtrace::force_capture());
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
            use std::io::Write;
            let _ = f.write_all(text.as_bytes());
        }
        eprintln!("{text}");
    }));
    gpui_kit::application().with_assets(brand::Assets).run(|cx| {
        gpui_kit::init(cx);
        // one font for everything ships inside the app (Monaspace Krypton NF, OFL, see assets/fonts)
        let _ = cx.text_system().add_fonts(vec![
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/MonaspaceKryptonNF-Light.otf").as_slice()),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/MonaspaceKryptonNF-Regular.otf").as_slice()),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/MonaspaceKryptonNF-SemiBold.otf").as_slice()),
            std::borrow::Cow::Borrowed(include_bytes!("../assets/fonts/MonaspaceKryptonNF-Bold.otf").as_slice()),
        ]);
        let (w, h) = std::env::args()
            .find_map(|a| a.strip_prefix("--size=").and_then(|v| v.split_once('x')).and_then(|(w, h)| Some((w.parse::<f32>().ok()?, h.parse::<f32>().ok()?))))
            .unwrap_or((1360., 860.));
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("bramble".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(18.), px(14.))),
            }),
            // the app owns titlebar clicks (tabs live there) and drags the window itself
            app_owns_titlebar_drag: true,
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, |window, cx| cx.new(|cx| Brambler::new(window, cx))).expect("open window");
    });
}
