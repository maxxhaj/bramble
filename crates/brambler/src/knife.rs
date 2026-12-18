//! v33 on the Mac: cards agents put up (questions, diffs, editable plans), standing rules that survive /clear,
//! "heard" receipts, jobs scheduled for later, and the beam folder.

use std::collections::HashMap;

use bramble_proto::*;
use gpui_kit::*;

use crate::view::{alpha, icon, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, RED, UI};
use crate::Brambler;

const INK: u32 = 0xc9d1d9;
const PAPER: u32 = 0x161b22;

#[derive(Default)]
pub struct Knife {
    /// The one ask opened to read in full; the others are a single line.
    pub open_card: Option<u64>,
    /// The typed-code card whose field was last given the cursor.
    pub code_focus: Option<u64>,
    pub cards: Vec<AskCard>,
    /// Plan cards being edited: id -> (mark, text); mark is ' ' to do, 'x' done, '-' struck.
    pub plans: HashMap<u64, Vec<(char, String)>>,
    pub rails: HashMap<String, Vec<String>>,
    pub heard: HashMap<String, u64>,
    pub beam_dir: String,
    pub beam: Vec<BeamFile>,
    pub beam_seen: bool,
    pub beam_open: bool,
    pub scheds: Vec<Scheduled>,
    pub extras: HashMap<TaskId, TaskExtra>,
    /// The morning card: what happened since you last looked, from the server (v34).
    pub digest: Option<Digest>,
    pub digest_t: Option<std::time::Instant>,
}

pub use bramble_logic::plan::plan_answer;
pub use bramble_logic::schedule::next_at;

pub fn plan_items(items: &[PlanItem]) -> Vec<(char, String)> {
    items.iter().map(|i| (if i.state == "completed" { 'x' } else { ' ' }, i.text.clone())).collect()
}

fn ago(ts: u64) -> String {
    let d = crate::activity::now_s().saturating_sub(ts as i64);
    match d {
        0..=89 => "just now".into(),
        90..=5399 => format!("{} min ago", d / 60),
        5400..=129_599 => format!("{} h ago", d / 3600),
        _ => format!("{} days ago", d / 86400),
    }
}

pub fn size(b: u64) -> String {
    match b {
        b if b >= 1 << 20 => format!("{:.1} MB", b as f64 / (1u64 << 20) as f64),
        b if b >= 1 << 10 => format!("{} KB", b >> 10),
        b => format!("{b} B"),
    }
}

impl Brambler {
    pub(crate) fn on_knife(&mut self, m: ServerMsg) {
        let k = &mut self.kn;
        match m {
            ServerMsg::Card(c) => {
                if !k.cards.iter().any(|x| x.id == c.id) {
                    if let CardBody::Plan { items, .. } = &c.body {
                        k.plans.insert(c.id, plan_items(items));
                    }
                    if is_allow(&c) {
                        if let CardBody::Question { text, .. } = &c.body {
                            crate::tools::notify_mac(&format!("{} asks", c.from), text);
                        }
                    }
                    k.cards.push(c);
                }
            }
            ServerMsg::CardAnswered { id, .. } => {
                k.cards.retain(|c| c.id != id);
                if k.open_card == Some(id) {
                    k.open_card = None;
                }
            }
            ServerMsg::Schedules(v) => k.scheds = v,
            ServerMsg::Digest(d) => k.digest = Some(d),
            ServerMsg::ScheduleDone(_) => k.digest_t = None,
            ServerMsg::Rails(v) => k.rails = v.into_iter().map(|r| (r.tmux, r.rules)).collect(),
            ServerMsg::Heard { tmux, at, .. } => {
                if let Some(c) = self.chats.get_mut(&tmux) {
                    c.pending.clear();
                }
                k.heard.insert(tmux, at);
            }
            ServerMsg::Beam { dir, files } => {
                let fresh: Vec<String> = if k.beam_seen { files.iter().filter(|f| !k.beam.iter().any(|o| o.name == f.name)).map(|f| f.name.clone()).collect() } else { vec![] };
                k.beam_dir = dir;
                k.beam = files;
                k.beam_seen = true;
                if let Some(n) = fresh.first() {
                    crate::tools::notify_mac("New in your beam folder", n);
                    self.say(false, format!("{n} arrived in beam"));
                }
            }
            ServerMsg::TaskExtras(v) => k.extras = v.into_iter().map(|e| (e.id, e)).collect(),
            _ => {}
        }
    }

    /// Ask for what v33 keeps for us, once per connection.
    pub(crate) fn ask_knife(&mut self) {
        if self.conn == crate::Conn::Online && !self.kn.beam_seen && self.kn_asked.elapsed().as_secs() >= 5 {
            self.kn_asked = std::time::Instant::now();
            self.send(ClientMsg::BeamList);
            self.send(ClientMsg::ListSchedules);
        }
        if self.conn == crate::Conn::Online && self.kn.digest_t.map_or(true, |t| t.elapsed().as_secs() >= 60) {
            self.kn.digest_t = Some(std::time::Instant::now());
            self.send(ClientMsg::Digest { since: 0 });
        }
    }

    pub(crate) fn set_rail(&mut self, tmux: &str, rule: &str) {
        let mut rules = self.kn.rails.get(tmux).cloned().unwrap_or_default();
        match rules.iter().position(|r| r == rule) {
            Some(i) => {
                rules.remove(i);
            }
            None => rules.push(rule.to_string()),
        }
        self.kn.rails.insert(tmux.to_string(), rules.clone());
        self.send(ClientMsg::SetRails { tmux: tmux.to_string(), rules });
    }

    pub(crate) fn upload_to_beam(&mut self, paths: &[std::path::PathBuf]) {
        if self.kn.beam_dir.is_empty() {
            self.say(true, "The beam folder is not known yet.".into());
            return;
        }
        for p in paths {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
            let meta = std::fs::metadata(p);
            if !meta.as_ref().map_or(false, |m| m.is_file()) {
                self.say(true, format!("{name}: only single files can be beamed; zip a folder first"));
                continue;
            }
            match std::fs::File::open(p) {
                Err(e) => self.say(true, format!("{name}: {e}")),
                Ok(f) => self.queue_upload(crate::apps::Transfer::up(format!("{}/{name}", self.kn.beam_dir.trim_end_matches('/')), p.clone(), f, meta.map_or(0, |m| m.len()), None)),
            }
        }
    }

    fn paper_btn(id: String, text: String, hot: bool) -> Stateful<Div> {
        div()
            .id(ElementId::Name(id.into()))
            .h(px(34.))
            .px(px(14.))
            .flex()
            .items_center()
            .rounded(px(10.))
            .border_1()
            .border_color(rgb(if hot { INK } else { 0x2d333b }))
            .bg(alpha(INK, if hot { 1.0 } else { 0.0 }))
            .text_size(px(12.))
            .text_color(rgb(if hot { PAPER } else { INK }))
            .cursor_pointer()
            .hover(|d| d.opacity(0.82))
            .child(text)
    }

    /// An approval from a Claude app: what it wants to do, then allow / deny as two big buttons.
    fn allow_card(&self, c: &AskCard, cx: &mut Context<Self>) -> Div {
        let id = c.id;
        let (text, options, free) = match &c.body {
            CardBody::Question { text, options, free } => (text.clone(), options.clone(), *free),
            _ => (c.title.clone(), vec![], false),
        };
        // a card with a text field and only "deny" (the connector sign-in) is approved by typing the code
        let opts = if options.is_empty() && !free { vec!["allow".to_string(), "deny".to_string()] } else { options };
        let mut row = div().flex().gap(px(10.));
        for (k, o) in opts.into_iter().enumerate() {
            let yes = k == 0 && !o.eq_ignore_ascii_case("deny");
            let o2 = o.clone();
            row = row.child(
                div()
                    .id(ElementId::Name(format!("ka-{id}-{k}").into()))
                    .flex_1()
                    .h(px(44.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(rgb(if yes { GREEN } else { RED }))
                    .bg(alpha(if yes { GREEN } else { RED }, if yes { 1.0 } else { 0.0 }))
                    .text_size(px(13.))
                    .text_color(rgb(if yes { BG } else { RED }))
                    .cursor_pointer()
                    .hover(|d| d.opacity(0.85))
                    .child(o)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.send(ClientMsg::CardAnswer { id, answer: o2.clone() });
                        this.kn.cards.retain(|c| c.id != id);
                        cx.notify();
                    })),
            );
        }
        div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(8.))
            .border_1()
            .border_color(rgb(0xd29922))
            .bg(rgb(PANEL))
            .font_family(UI)
            .child(div().flex().justify_between().text_size(px(11.)).text_color(rgb(0xd29922)).child(format!("{} · needs your ok", c.from)).child(div().text_color(rgb(FAINT)).child(ago(c.at))))
            .child(div().text_size(px(13.)).line_height(px(19.)).text_color(rgb(FG)).child(text))
            .children(free.then(|| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().h(px(36.)).px(px(10.)).flex().items_center().rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(GREEN)).text_size(px(13.)).child(gpui_kit::component::input::Input::new(&self.act.reply).appearance(false)))
                    .child(
                        div()
                            .id(ElementId::Name(format!("ka-s{id}").into()))
                            .h(px(36.))
                            .px(px(18.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .bg(rgb(GREEN))
                            .text_size(px(13.))
                            .text_color(rgb(BG))
                            .cursor_pointer()
                            .hover(|d| d.opacity(0.85))
                            .child("send")
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let answer = this.act.reply.read(cx).value().trim().to_string();
                                if !answer.is_empty() {
                                    this.send(ClientMsg::CardAnswer { id, answer });
                                    this.act.reply.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.kn.cards.retain(|c| c.id != id);
                                }
                                cx.notify();
                            })),
                    )
            }))
            .child(row)
    }

    /// Cards agents posted, as paper, newest last. They go away when answered anywhere.
    pub(crate) fn cards_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.kn.cards.is_empty() {
            return None;
        }
        let mut col = div().flex().flex_col().gap(px(12.));
        // "allow: ..." cards from Claude apps come first, all of them; the rest after, up to four.
        let (allow, rest): (Vec<&AskCard>, Vec<&AskCard>) = self.kn.cards.iter().partition(|c| is_allow(c));
        for c in &allow {
            col = col.child(self.allow_card(c, cx));
        }
        for c in rest.into_iter().take(6) {
            let id = c.id;
            if self.kn.open_card != Some(id) {
                let text = match &c.body {
                    CardBody::Question { text, .. } | CardBody::Plan { text, .. } => text.clone(),
                    CardBody::Diff { note, files, .. } => if note.is_empty() { format!("{} files changed", files.len()) } else { note.clone() },
                };
                col = col.child(
                    div()
                        .id(ElementId::Name(format!("kc-o{id}").into()))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(28.))
                        .px(px(4.))
                        .rounded(px(4.))
                        .cursor_pointer()
                        .hover(|d| d.bg(rgb(PANEL)))
                        .text_size(px(12.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.kn.open_card = Some(id);
                            cx.notify();
                        }))
                        .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(RED)))
                        .child(div().flex_none().text_color(rgb(MUTED)).child(c.from.clone()))
                        .child(div().flex_1().min_w_0().truncate().text_color(rgb(FG)).child(text.replace('\n', " ")))
                        .child(div().flex_none().text_color(rgb(FAINT)).child(ago(c.at)))
                        .child(div().flex_none().text_color(rgb(ACCENT)).child("answer")),
                );
                continue;
            }
            let mut card = div().flex().flex_col().gap(px(10.)).p(px(14.)).rounded(px(8.)).bg(rgb(PAPER)).text_color(rgb(INK)).font_family(UI);
            card = card.child(div().flex().justify_between().text_size(px(11.)).text_color(rgb(0x8b949e)).child(format!("{} ASKS", c.from.to_uppercase())).child(ago(c.at)));
            let mut row = div().flex().flex_wrap().gap(px(8.));
            let dismiss = Self::paper_btn(format!("kc-x{id}"), "dismiss".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                this.send(ClientMsg::CardAnswer { id, answer: String::new() });
                this.kn.cards.retain(|c| c.id != id);
                cx.notify();
            }));
            match &c.body {
                CardBody::Question { text, options, free } => {
                    card = card.child(div().text_size(px(13.)).line_height(px(21.)).child(text.clone()));
                    for (k, o) in options.iter().enumerate() {
                        let o = o.clone();
                        row = row.child(Self::paper_btn(format!("kc-{id}-{k}"), o.clone(), k == 0).on_click(cx.listener(move |this, _, _, cx| {
                            this.send(ClientMsg::CardAnswer { id, answer: o.clone() });
                            this.kn.cards.retain(|c| c.id != id);
                            cx.notify();
                        })));
                    }
                    if *free {
                        card = card.child(div().h(px(38.)).px(px(12.)).flex().items_center().rounded(px(10.)).bg(rgb(0x0d1117)).text_size(px(12.5)).child(gpui_kit::component::input::Input::new(&self.act.reply).appearance(false)));
                        row = row.child(Self::paper_btn(format!("kc-s{id}"), "send".into(), true).on_click(cx.listener(move |this, _, window, cx| {
                            let answer = this.act.reply.read(cx).value().trim().to_string();
                            if !answer.is_empty() {
                                this.send(ClientMsg::CardAnswer { id, answer });
                                this.act.reply.update(cx, |s, cx| s.set_value("", window, cx));
                                this.kn.cards.retain(|c| c.id != id);
                            }
                            cx.notify();
                        })));
                    }
                }
                CardBody::Diff { note, files, options, .. } => {
                    card = card.child(div().text_size(px(13.)).line_height(px(21.)).child(if note.is_empty() { format!("{} file{} changed", files.len(), if files.len() == 1 { "" } else { "s" }) } else { note.clone() }));
                    let mut list = div().flex().flex_col().gap(px(4.)).p(px(12.)).rounded(px(10.)).bg(rgb(0x0d1117)).font_family(crate::view::MONO).text_size(px(11.5));
                    for f in files.iter().take(8) {
                        list = list.child(div().flex().justify_between().child(div().truncate().child(f.path.clone())).child(div().flex_none().child(format!("+{} -{}", f.added, f.removed))));
                    }
                    card = card.child(list);
                    let opts: Vec<String> = if options.is_empty() { vec!["approve".into(), "reject".into()] } else { options.clone() };
                    for (k, o) in opts.into_iter().enumerate() {
                        row = row.child(Self::paper_btn(format!("kc-{id}-{k}"), o.clone(), k == 0).on_click(cx.listener(move |this, _, _, cx| {
                            this.send(ClientMsg::CardAnswer { id, answer: o.clone() });
                            this.kn.cards.retain(|c| c.id != id);
                            cx.notify();
                        })));
                    }
                }
                CardBody::Plan { text, .. } => {
                    card = card.child(div().text_size(px(13.)).line_height(px(21.)).child(text.clone()));
                    let items = self.kn.plans.get(&id).cloned().unwrap_or_default();
                    let n = items.len();
                    let mut list = div().flex().flex_col().gap(px(6.));
                    for (i, (mark, t)) in items.iter().enumerate() {
                        let struck = *mark == '-';
                        list = list.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .child(
                                    div()
                                        .id(ElementId::Name(format!("kp-m{id}-{i}").into()))
                                        .size(px(22.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded(px(6.))
                                        .border_1()
                                        .border_color(rgb(if *mark == 'x' { INK } else { 0x2d333b }))
                                        .bg(alpha(INK, if *mark == 'x' { 1.0 } else { 0.0 }))
                                        .text_color(rgb(PAPER))
                                        .text_size(px(12.))
                                        .cursor_pointer()
                                        .child(match mark {
                                            'x' => "✓",
                                            '-' => "–",
                                            _ => "",
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if let Some(it) = this.kn.plans.get_mut(&id).and_then(|v| v.get_mut(i)) {
                                                it.0 = match it.0 {
                                                    ' ' => 'x',
                                                    'x' => '-',
                                                    _ => ' ',
                                                };
                                            }
                                            cx.notify();
                                        })),
                                )
                                .child(div().flex_1().min_w_0().text_size(px(13.)).line_height(px(21.)).opacity(if struck { 0.45 } else { 1.0 }).child(t.clone()))
                                .children((i > 0).then(|| {
                                    div().id(ElementId::Name(format!("kp-u{id}-{i}").into())).px(px(6.)).cursor_pointer().text_size(px(13.)).child("↑").on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(v) = this.kn.plans.get_mut(&id) {
                                            v.swap(i, i - 1);
                                        }
                                        cx.notify();
                                    }))
                                }))
                                .children((i + 1 < n).then(|| {
                                    div().id(ElementId::Name(format!("kp-d{id}-{i}").into())).px(px(6.)).cursor_pointer().text_size(px(13.)).child("↓").on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(v) = this.kn.plans.get_mut(&id) {
                                            v.swap(i, i + 1);
                                        }
                                        cx.notify();
                                    }))
                                })),
                        );
                    }
                    card = card.child(list).child(div().text_size(px(11.)).text_color(rgb(0x8b949e)).child("tap a box: done, struck, to do. Arrows reorder. The agent gets your version."));
                    row = row.child(Self::paper_btn(format!("kc-s{id}"), "send my version".into(), true).on_click(cx.listener(move |this, _, _, cx| {
                        let answer = plan_answer(&this.kn.plans.get(&id).cloned().unwrap_or_default());
                        this.send(ClientMsg::CardAnswer { id, answer });
                        this.kn.cards.retain(|c| c.id != id);
                        cx.notify();
                    })));
                }
            }
            let hide = Self::paper_btn(format!("kc-h{id}"), "hide".into(), false).on_click(cx.listener(|this, _, _, cx| {
                this.kn.open_card = None;
                cx.notify();
            }));
            col = col.child(card.child(row.child(hide).child(dismiss)));
        }
        Some(col.into_any_element())
    }

    /// Jobs waiting for their time (they run on the VM even with the Mac asleep).
    pub(crate) fn scheduled_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.kn.scheds.is_empty() {
            return None;
        }
        let mut col = div().flex().flex_col().gap(px(6.)).child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("SCHEDULED"));
        for s in &self.kn.scheds {
            let id = s.id;
            let what = match &s.job {
                Job::Task { title, .. } => format!("start: {title}"),
                Job::Tell { tmux, text } => format!("tell {tmux}: {text}"),
                Job::Run { cmd, .. } => format!("run: {cmd}"),
            };
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().flex_none().font_family(crate::view::MONO).text_size(px(12.)).text_color(rgb(MUTED)).child(crate::den::clock(s.at as i64)))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(rgb(FG)).child(what))
                    .child(div().id(ElementId::Name(format!("sc-x{id}").into())).cursor_pointer().text_size(px(11.)).text_color(rgb(FAINT)).hover(|d| d.text_color(rgb(FG))).child("cancel").on_click(cx.listener(move |this, _, _, cx| {
                        this.send(ClientMsg::Unschedule { id });
                        this.kn.scheds.retain(|s| s.id != id);
                        cx.notify();
                    }))),
            );
        }
        Some(col.into_any_element())
    }

    /// Files moving between your devices: ~/beam on the VM. Drop here to send; click to bring one down.
    pub(crate) fn beam_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.kn.beam_open {
            return None;
        }
        let mut list = div().flex().flex_col().gap(px(2.));
        for (k, f) in self.kn.beam.iter().take(40).enumerate() {
            let remote = format!("{}/{}", self.kn.beam_dir.trim_end_matches('/'), f.name);
            list = list.child(
                div()
                    .id(ElementId::Name(format!("bm{k}").into()))
                    .h(px(44.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .child(icon("file", 16., MUTED))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(13.)).text_color(rgb(FG)).child(f.name.clone()))
                    .child(div().flex_none().text_size(px(11.)).text_color(rgb(FAINT)).child(format!("{}  ·  {}", size(f.size), ago(f.mtime))))
                    .child(div().flex_none().text_size(px(11.)).text_color(rgb(ACCENT)).child("bring to Downloads"))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.download(remote.clone());
                        this.say(false, "bringing it down...".into());
                        cx.notify();
                    })),
            );
        }
        if self.kn.beam.is_empty() {
            list = list.child(div().p(px(14.)).text_size(px(13.)).text_color(rgb(FAINT)).child("Nothing in the beam folder yet."));
        }
        Some(
            div()
                .id("beam")
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.86))
                .font_family(UI)
                .occlude()
                .child(
                    div()
                        .id("beam-card")
                        .w(px((self.win_w - 60.0).clamp(300.0, 720.0)))
                        .max_h(px(self.win_h - 80.0))
                        .p(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .rounded(px(20.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .drag_over::<ExternalPaths>(|d, _, _, _| d.border_color(rgb(ACCENT)).bg(alpha(ACCENT, 0.08)))
                        .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                            this.upload_to_beam(paths.paths());
                            cx.notify();
                        }))
                        .child(div().text_size(px(30.)).text_color(rgb(FG)).child("Beam"))
                        .child(div().text_size(px(12.5)).line_height(px(20.)).text_color(rgb(MUTED)).child("Drop files here to send them to the VM. Your phone and the agents use the same folder (~/beam). Anything new that lands there shows up on every screen."))
                        .child(div().id("beam-list").flex_1().min_h_0().overflow_y_scroll().child(list))
                        .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("esc closes")),
                )
                .into_any_element(),
        )
    }

}

/// Approval cards from the Claude apps (bramble-drive) are titled or worded "allow: ...".
pub(crate) fn is_allow(c: &AskCard) -> bool {
    let t = |s: &str| s.trim_start().to_lowercase().starts_with("allow:");
    t(&c.title) || matches!(&c.body, CardBody::Question { text, .. } if t(text))
}

#[cfg(test)]
mod allow_tests {
    use super::is_allow;
    use bramble_proto::{AskCard, CardBody};
    #[test]
    fn allow_titles() {
        let mk = |title: &str, text: &str| AskCard { id: 1, from: "Claude app (drive)".into(), title: title.into(), at: 0, body: CardBody::Question { text: text.into(), options: vec![], free: false } };
        assert!(is_allow(&mk("allow: run `ls`?", "")));
        assert!(is_allow(&mk("x", "Allow: connect")));
        assert!(!is_allow(&mk("ship?", "allow me")));
    }
}
