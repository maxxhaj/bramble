//! brambler — the laptop window onto bramble. Everything runs on the VM
//! (brambled); this app draws the runs and tasks it is sent, natively, and
//! sends your words and decisions back.

mod demo;
mod doc;
#[allow(dead_code)] // terminal cards come back later as one kind of card
mod term;
mod transport;
mod view;

use std::collections::{HashMap, HashSet};

use bramble_proto::{
    AgentKind, AgentStatus, Block, ClientMsg, Repo, RunId, RunInfo, ServerMsg, TaskAction, TaskId, TaskInfo, VERSION,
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
}

struct Brambler {
    host: String,
    net: UnboundedSender<ClientMsg>,
    conn: Conn,
    server: String,
    demo: bool,
    runs: Vec<RunInfo>,
    tasks: Vec<TaskInfo>,
    repos: Vec<Repo>,
    /// Transcripts, only for runs this device has opened.
    blocks: HashMap<RunId, Vec<Block>>,
    opened: HashSet<RunId>,
    view: View,
    /// Collapsed-by-default rows (thinking, tool output) that the user opened.
    expanded: HashSet<(RunId, u32)>,
    draft: String,
    repo_pick: usize,
    scroll: ScrollHandle,
    focus: FocusHandle,
    toast: Option<String>,
    _rx: Task<()>,
}

impl Brambler {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let host = std::env::args().nth(1).or_else(|| std::env::var("BRAMBLE_HOST").ok()).unwrap_or("bramble".into());
        let demo = std::env::var("BRAMBLER_DEMO").is_ok();
        let (ui_tx, mut ui_rx) = futures::channel::mpsc::unbounded::<Event>();
        let net = if demo {
            tokio::sync::mpsc::unbounded_channel().0 // demo: nothing listens, sends are dropped
        } else {
            transport::start(host.clone(), ui_tx)
        };
        let rx = cx.spawn(async move |this, cx| {
            while let Some(ev) = ui_rx.next().await {
                if this
                    .update(cx, |app, cx| {
                        app.on_event(ev);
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
        let mut s = Self {
            host,
            net,
            conn: if demo { Conn::Online } else { Conn::Connecting },
            server: String::new(),
            demo,
            runs: Vec::new(),
            tasks: Vec::new(),
            repos: Vec::new(),
            blocks: HashMap::new(),
            opened: HashSet::new(),
            view: View::Board,
            expanded: HashSet::new(),
            draft: String::new(),
            repo_pick: 0,
            scroll: ScrollHandle::new(),
            focus,
            toast: None,
            _rx: rx,
        };
        if demo {
            demo::fill(&mut s);
        }
        s
    }

    fn send(&self, m: ClientMsg) {
        let _ = self.net.send(m);
    }

    fn on_event(&mut self, ev: Event) {
        match ev {
            Event::Connecting => {
                if !matches!(self.conn, Conn::Lost(_)) {
                    self.conn = Conn::Connecting
                }
            }
            Event::Connected => {
                self.conn = Conn::Online;
                // The server forgot what this device had open.
                self.opened.clear();
                self.open_needed();
            }
            Event::Lost(e) => self.conn = Conn::Lost(e),
            Event::Msg(m) => match m {
                ServerMsg::Welcome { server, .. } => self.server = server,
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
                ServerMsg::Tasks(t) => self.tasks = t,
                ServerMsg::Repos(r) => self.repos = r,
                ServerMsg::Transcript { run, start, blocks } => {
                    let stick = self.at_bottom();
                    let v = self.blocks.entry(run).or_default();
                    v.truncate(start as usize);
                    v.extend(blocks);
                    if stick {
                        self.scroll.scroll_to_bottom();
                    }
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
                }
                ServerMsg::RunStarted { run } => {
                    self.opened.insert(run); // the starter receives its transcript unasked
                    self.view = View::Run(run);
                }
                ServerMsg::Error(e) => self.toast = Some(e),
                _ => {} // sessions, frames, machine, ports, layout: later cards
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
        if let View::Run(old) = self.view {
            let needs = self.runs.iter().any(|r| r.id == old && r.status == AgentStatus::NeedsYou);
            if v != View::Run(old) && !needs && self.opened.remove(&old) {
                self.send(ClientMsg::CloseRun { run: old });
            }
        }
        self.view = v;
        if let View::Run(id) = v {
            self.open(id);
            self.scroll.scroll_to_bottom();
        }
        self.draft.clear();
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

    fn submit(&mut self) {
        let text = self.draft.trim().to_string();
        if text.is_empty() {
            return;
        }
        match self.view {
            View::Run(run) => {
                self.blocks.entry(run).or_default().push(Block::User { text: text.clone() }); // shown at once; the server's copy replaces by index
                self.send(ClientMsg::Prompt { run, text });
                self.scroll.scroll_to_bottom();
            }
            View::Board => {
                // A task, never a bare run: the agent works in its own worktree and branch,
                // so the real checkout is untouched until a merge.
                match self.repos.get(self.repo_pick).map(|r| r.path.clone()) {
                    Some(repo) => {
                        let title: String = text.lines().next().unwrap_or("").chars().take(70).collect();
                        self.send(ClientMsg::NewTask { repo, title, prompt: text, kind: AgentKind::Claude });
                    }
                    None => {
                        self.toast = Some("No repository known yet. Waiting for the server's repo list.".into());
                        return;
                    }
                }
            }
        }
        self.draft.clear();
    }

    fn task_action(&mut self, task: TaskId, action: TaskAction) {
        self.send(ClientMsg::TaskAction { task, action });
    }

    fn on_key(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        if m.platform {
            match k.key.as_str() {
                "v" => {
                    if let Some(t) = cx.read_from_clipboard().and_then(|c| c.text()) {
                        self.draft.push_str(&t);
                    }
                }
                "." => {
                    if let View::Run(run) = self.view {
                        self.send(ClientMsg::Interrupt { run });
                    }
                }
                d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() && d != "0" => {
                    // ⌘1…9 answers the open question of the run on screen, or the first one on the Board
                    let n = d.parse::<u8>().unwrap() - 1;
                    let run = match self.view {
                        View::Run(r) => Some(r),
                        View::Board => self.runs.iter().find(|r| r.status == AgentStatus::NeedsYou).map(|r| r.id),
                    };
                    if let Some(r) = run {
                        if let Some((idx, Block::Ask { options, .. })) = self.pending_ask(r) {
                            if (n as usize) < options.len() {
                                self.answer(r, idx, n);
                            }
                        }
                    }
                }
                _ => return,
            }
        } else {
            match k.key.as_str() {
                "enter" if m.shift => self.draft.push('\n'),
                "enter" => self.submit(),
                "backspace" => {
                    self.draft.pop();
                }
                "escape" => {
                    if self.view != View::Board {
                        self.go(View::Board);
                    } else {
                        self.draft.clear();
                    }
                }
                _ => match k.key_char.as_deref() {
                    Some(c) if !m.control && !c.chars().any(|c| c.is_control()) => self.draft.push_str(c),
                    _ => return,
                },
            }
        }
        cx.stop_propagation();
        cx.notify();
    }
}

impl Render for Brambler {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.view {
            View::Board => self.board(cx),
            View::Run(id) => self.run_view(id, cx),
        };
        let mut root = div()
            .size_full()
            .relative()
            .bg(rgb(view::BG))
            .text_color(rgb(view::FG))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _, cx| this.on_key(ev, cx)))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| window.focus(&this.focus, cx)))
            .child(body);
        if let Some(t) = self.toast.clone() {
            root = root.child(self.toast_view(t, cx));
        }
        root
    }
}

fn main() {
    let _ = VERSION; // the transport sends it in Hello
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        let bounds = Bounds::centered(None, size(px(1180.), px(820.)), cx);
        let opts = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("bramble".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(18.), px(18.))),
            }),
            ..Default::default()
        };
        gpui_kit::open_window(opts, cx, |window, cx| cx.new(|cx| Brambler::new(window, cx))).expect("open window");
    });
}
