//! Activity (v28): the attention inbox with quick replies, usage and cost per account and session,
//! and checkpoints to rewind an agent to before one of its turns.

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use bramble_proto::{Checkpoint, ClientMsg, InboxItem, InboxKind, Tokens, UsageReport};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;

use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::Brambler;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Since,
    Mission,
    Inbox,
    Usage,
    Rewind,
}

pub struct Activity {
    pub open: bool,
    pub tab: Tab,
    pub inbox: Vec<InboxItem>,
    pub usage: Option<UsageReport>,
    /// What happened while the app was closed: (since ts, items).
    pub since: Option<(i64, Vec<bramble_proto::SinceItem>)>,
    pub cps: HashMap<String, Vec<Checkpoint>>,
    /// Session whose checkpoints are shown.
    pub pick: Option<String>,
    pub reply: Entity<InputState>,
    pub reply_to: Option<u64>,
    /// inbox items whose banner was dismissed here
    pub hidden: Vec<u64>,
    pub note: Option<(bool, String)>,
    pub(crate) armed: Option<String>,
}

impl Activity {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            open: false,
            tab: Tab::Inbox,
            inbox: vec![],
            usage: None,
            since: None,
            cps: HashMap::new(),
            pick: None,
            reply: cx.new(|cx| InputState::new(window, cx).placeholder("reply to the agent, enter sends")),
            reply_to: None,
            hidden: vec![],
            note: None,
            armed: None,
        }
    }
}

pub fn now_s() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// "5m", "2h", "3d".
pub fn age(ts: i64, now: i64) -> String {
    let s = (now - ts).max(0);
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86400),
    }
}

/// "1h 20m", "45m", "30s": a duration in seconds.
pub fn dur(s: i64) -> String {
    let s = s.max(0);
    match s {
        0..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        _ => format!("{}h {}m", s / 3600, (s % 3600) / 60),
    }
}

/// "12.3k", "1.4M".
pub fn short(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}k", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

fn tok(t: &Tokens) -> u64 {
    t.input + t.output + t.cache_write
}

/// The digit a menu option starts with ("2. Yes, and don't ask again" → "2").
pub fn option_key(o: &str) -> String {
    o.trim().chars().take_while(|c| c.is_ascii_digit()).collect()
}

impl Brambler {
    pub(crate) fn open_activity(&mut self, tab: Tab) {
        self.act.open = true;
        self.act.tab = tab;
        self.activity_watch();
    }

    /// (Re)subscribe to what the open tab needs. Subscriptions die with the connection.
    pub(crate) fn activity_watch(&mut self) {
        self.send(ClientMsg::WatchInbox(true));
        self.send(ClientMsg::WatchUsage(self.act.open && matches!(self.act.tab, Tab::Usage | Tab::Mission)));
        if self.act.open && self.act.tab == Tab::Rewind {
            if let Some(t) = self.act.pick.clone() {
                self.send(ClientMsg::ListCheckpoints { tmux: t });
            }
        }
    }

    fn seen_path() -> std::path::PathBuf {
        if let Ok(p) = std::env::var("BRAMBLER_SEEN") {
            return p.into(); // tests
        }
        std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/bramble/last-seen")
    }

    /// Stamp "the app was alive now"; called about every 2 s from the ticker.
    pub(crate) fn stamp_seen(&self) {
        let _ = std::fs::write(Self::seen_path(), now_s().to_string());
    }

    /// Called on every (re)connect.
    pub(crate) fn activity_online(&mut self) {
        // after a long absence ask what happened meanwhile (once per launch)
        if !self.since_asked {
            self.since_asked = true;
            let prev = std::fs::read_to_string(Self::seen_path()).ok().and_then(|s| s.trim().parse::<i64>().ok());
            if let Some(prev) = prev.filter(|p| now_s() - p > 600) {
                self.send(ClientMsg::Since { ts: prev });
            }
        }
        // the inbox is always on: needs-you banners and the Mission board depend on it
        self.send(ClientMsg::WatchInbox(true));
        if self.act.open {
            self.activity_watch();
        }
        if self.accts.open {
            self.send(ClientMsg::WatchAccounts(true));
        }
    }

    pub(crate) fn on_since(&mut self, ts: i64, items: Vec<bramble_proto::SinceItem>) {
        // Home's own refresh (a rolling 8 hours) feeds the agent cards and never opens the overlay
        if ts == self.den_since_ts {
            self.den_since = items;
            return;
        }
        if items.is_empty() {
            return;
        }
        self.act.since = Some((ts, items));
        self.act.open = true;
        self.act.tab = Tab::Since;
    }

    pub(crate) fn on_inbox(&mut self, v: Vec<InboxItem>) {
        self.act.inbox = v;
    }

    pub(crate) fn on_checkpoints(&mut self, tmux: String, list: Vec<Checkpoint>) {
        self.act.cps.insert(tmux, list);
    }

    pub(crate) fn on_checkpoint_done(&mut self, ok: bool, msg: String) {
        self.act.note = Some((!ok, msg.clone()));
        self.say(!ok, msg);
        if let Some(t) = self.act.pick.clone() {
            self.send(ClientMsg::ListCheckpoints { tmux: t });
        }
    }

    pub(crate) fn activity_subscribe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.act.reply.clone();
        cx.subscribe_in(&input, window, |this: &mut Self, st, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let text = st.read(cx).value().to_string();
                if let (Some(id), false) = (this.act.reply_to, text.trim().is_empty()) {
                    this.send(ClientMsg::InboxReply { id, text });
                    this.act.reply_to = None;
                    st.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.notify();
                } else if this.act.reply_to.is_none() && !text.trim().is_empty() {
                    // Enter in a pinned "allow:" card that takes typed text (the connector sign-in code)
                    if let Some(id) = this.kn.cards.iter().find(|c| crate::knife::is_allow(c) && matches!(c.body, bramble_proto::CardBody::Question { free: true, .. })).map(|c| c.id) {
                        this.send(ClientMsg::CardAnswer { id, answer: text.trim().to_string() });
                        this.kn.cards.retain(|c| c.id != id);
                        st.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    }
                }
            }
        })
        .detach();
    }

    /// A banner for the newest agent that needs you, with its menu options as buttons.
    /// The floating card, on every screen but the Den home (which shows it inline).
    pub(crate) fn ask_banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        // Home shows the card itself
        if self.mode == crate::sys::Mode::Work && self.view == crate::View::Board {
            return None;
        }
        self.ask_card(cx, false)
    }

    pub(crate) fn ask_card(&self, cx: &mut Context<Self>, inline: bool) -> Option<AnyElement> {
        if !inline && (self.act.open || self.palette.is_some() || self.new_menu) {
            return None;
        }
        let it = self.act.inbox.iter().find(|i| i.kind == InboxKind::NeedsYou && !self.act.hidden.contains(&i.id))?;
        let id = it.id;
        // a paper card: ivory with ink text, so the one thing that needs you cannot be missed
        const INK: u32 = 0xc9d1d9;
        const PAPER: u32 = 0x161b22;
        let btn = |key: String, text: String, hot: bool| {
            div()
                .id(ElementId::Name(key.into()))
                .h(px(34.))
                .px(px(14.))
                .flex()
                .items_center()
                .rounded(px(10.))
                .border_1()
                .border_color(rgb(if hot { INK } else { 0x2d333b }))
                .bg(if hot { alpha(INK, 1.0) } else { alpha(PAPER, 0.0) })
                .text_size(px(12.))
                .text_color(rgb(if hot { PAPER } else { INK }))
                .cursor_pointer()
                .hover(|d| d.opacity(0.82))
                .child(text)
        };
        let mut row = div().flex().flex_wrap().gap(px(6.));
        for o in &it.options {
            let key = option_key(o);
            if key.is_empty() {
                continue;
            }
            row = row.child(btn(format!("ask-o-{id}-{key}"), o.chars().take(40).collect(), key == "1").on_click(cx.listener(move |this, _, _, cx| {
                this.send(ClientMsg::InboxReply { id, text: key.clone() });
                this.act.hidden.push(id);
                cx.notify();
            })));
        }
        let t = it.tmux.clone();
        if t.is_some() {
            row = row.child(btn(format!("ask-open-{id}"), "open".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(t) = &t {
                    this.open_tmux(t);
                }
                this.act.hidden.push(id);
                cx.notify();
            })));
        }
        row = row.child(btn(format!("ask-later-{id}"), "later".into(), false).on_click(cx.listener(move |this, _, _, cx| {
            this.act.hidden.push(id);
            cx.notify();
        })));
        Some(
            (if inline { div() } else { div().absolute().top(px(crate::view::TOPBAR + 10.)).right(px(16.)).w(px(420.)) })
                .id(ElementId::Name(format!("ask-card-{id}").into()))
                .p(px(16.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .rounded(px(8.))
                .bg(rgb(PAPER))
                .shadow(vec![BoxShadow { color: alpha(0x000000, 0.55), offset: point(px(0.), px(22.)), blur_radius: px(50.), spread_radius: px(0.), inset: false }])
                .font_family(UI)
                .child(div().flex().items_center().gap(px(8.)).text_size(px(11.)).text_color(rgb(0x8b949e)).child(div().size(px(8.)).rounded_full().bg(rgb(RED))).child("waiting on you"))
                .child(div().max_h(px(88.)).overflow_hidden().text_size(px(14.)).line_height(px(22.)).text_color(rgb(INK)).child(crate::tools::tidy(&it.title)))
                .child(div().font_family(MONO).text_size(px(10.5)).line_height(px(15.)).p(px(10.)).rounded(px(8.)).bg(rgb(0x0d1117)).text_color(rgb(0x8b949e)).child(crate::tools::tidy(&it.body.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n"))))
                .child(row)
                .with_animation(crate::fx::id("ask", id as u32), crate::fx::ms(420, crate::fx::out_back), |el, e| el.opacity(e.clamp(0.0, 1.0)).mt(px((1.0 - e) * -24.0)))
                .into_any_element(),
        )
    }

    pub(crate) fn armed_act(&mut self, what: String) -> bool {
        if self.act.armed.as_deref() == Some(&what) {
            self.act.armed = None;
            true
        } else {
            self.act.armed = Some(what);
            false
        }
    }

    pub(crate) fn activity_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.act.open {
            return None;
        }
        let a = &self.act;
        let t_now = now_s();
        let btn = |id: String, text: String, hot: bool| {
            div()
                .id(ElementId::Name(id.into()))
                .h(px(24.))
                .px(px(9.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .border_1()
                .border_color(rgb(if hot { ACCENT } else { LINE }))
                .text_size(px(11.))
                .text_color(rgb(if hot { FG } else { MUTED }))
                .cursor_pointer()
                .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                .child(text)
        };
        let mut tabs = div().flex().gap(px(6.));
        for (tab, name) in [(Tab::Since, if a.since.is_some() { "since you left".to_string() } else { String::new() }), (Tab::Mission, "mission".to_string()), (Tab::Inbox, format!("inbox {}", if a.inbox.is_empty() { String::new() } else { a.inbox.len().to_string() })), (Tab::Usage, "usage".into()), (Tab::Rewind, "rewind".into())] {
            if name.is_empty() {
                continue;
            }
            tabs = tabs.child(btn(format!("act-tab-{name}"), name.trim().to_string(), a.tab == tab).on_click(cx.listener(move |this, _, _, cx| {
                this.act.tab = tab;
                this.activity_watch();
                cx.notify();
            })));
        }
        let body = match a.tab {
            Tab::Since => self.since_tab(&btn, t_now, cx),
            Tab::Mission => self.mission_tab(&btn, t_now, cx),
            Tab::Inbox => self.inbox_tab(&btn, t_now, cx),
            Tab::Usage => self.usage_tab(t_now),
            Tab::Rewind => self.rewind_tab(&btn, t_now, cx),
        };
        Some(
            div()
                .id("activity")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.82))
                .font_family(UI)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act.open = false;
                    this.send(ClientMsg::WatchUsage(false));
                    cx.notify();
                }))
                .child(
                    div()
                        .id("activity-card")
                        .w(px(if a.tab == Tab::Mission { 1040. } else { 640. }))
                        .max_h(px(720.))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(12.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().flex().items_center().gap(px(12.)).child(div().text_size(px(13.)).text_color(rgb(FG)).child("Activity")).child(tabs))
                        .child(div().id("activity-body").overflow_y_scroll().flex_1().child(body))
                        .children(a.note.as_ref().map(|(err, t)| div().text_size(px(11.)).text_color(rgb(if *err { RED } else { MUTED })).child(t.clone())))
                        .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("esc to close")),
                ),
        )
    }

    /// The digest: what each agent did while the app was closed.
    fn since_tab(&self, btn: &dyn Fn(String, String, bool) -> Stateful<Div>, t_now: i64, cx: &mut Context<Self>) -> Div {
        use bramble_proto::AgentStatus;
        let mut col = div().flex().flex_col().gap(px(8.));
        let Some((ts, items)) = &self.act.since else {
            return col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("nothing to report"));
        };
        col = col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(format!("while you were away ({})", dur(t_now - ts))));
        for it in items {
            let (c, word) = match it.state {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "working"),
                _ => (GREEN, "idle"),
            };
            let name = it.tmux.clone();
            col = col.child(
                div()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .rounded(px(8.))
                    .bg(rgb(PANEL_HI))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().size(px(7.)).bg(rgb(c)))
                            .child(div().text_size(px(11.5)).text_color(rgb(FG)).child(crate::side::pretty_name(&it.tmux)))
                            .child(div().text_size(px(10.5)).text_color(rgb(c)).child(word))
                            .child(div().flex_1())
                            .child(div().text_size(px(10.5)).text_color(rgb(MUTED)).child(format!("{} turns · {} files · ${:.2}", it.turns, it.files, it.usd))),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(format!("last prompt: {}", it.last_prompt.chars().take(140).collect::<String>().replace('\n', " "))))
                    .child(div().font_family(MONO).text_size(px(10.)).text_color(rgb(FAINT)).child(it.last_lines.lines().filter(|l| l.chars().any(|c| c.is_alphanumeric())).collect::<Vec<_>>().into_iter().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n")))
                    .child(div().flex().child(btn(format!("sn-open-{name}"), "open".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                        this.act.open = false;
                        this.open_tmux(&name);
                        cx.notify();
                    })))),
            );
        }
        col
    }

    /// Every agent at a glance, by what it needs from you.
    fn mission_tab(&self, btn: &dyn Fn(String, String, bool) -> Stateful<Div>, t_now: i64, cx: &mut Context<Self>) -> Div {
        use bramble_proto::AgentStatus;
        let a = &self.act;
        let usage = |name: &str| a.usage.as_ref().and_then(|u| u.sessions.iter().find(|s| s.name == name));
        let mut cols = div().flex().gap(px(12.)).items_start();
        for (title, c, want) in [("NEEDS YOU", RED, AgentStatus::NeedsYou), ("WORKING", AMBER, AgentStatus::Working), ("IDLE", GREEN, AgentStatus::Idle)] {
            let mine: Vec<&bramble_proto::TmuxSession> = self.tmux.iter().filter(|t| t.agent.is_some() && (t.status == want || (want == AgentStatus::Idle && t.status == AgentStatus::Unknown))).collect();
            let mut col = div().flex_1().min_w_0().flex().flex_col().gap(px(8.)).child(div().flex().gap(px(6.)).child(div().text_size(px(10.)).text_color(rgb(c)).child(title)).child(div().text_size(px(10.)).text_color(rgb(FAINT)).child(mine.len().to_string())));
            if mine.is_empty() {
                col = col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("none"));
            }
            for t in mine {
                let name = t.name.clone();
                let u = usage(&t.name);
                let item = a.inbox.iter().find(|i| i.tmux.as_deref() == Some(t.name.as_str()));
                let mut card = div()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(rgb(PANEL_HI))
                    .border_1()
                    .border_color(rgb(if want == AgentStatus::NeedsYou { RED } else { LINE }))
                    .child(div().text_size(px(11.5)).text_color(rgb(FG)).truncate().child(crate::side::pretty(t)))
                    .child(div().text_size(px(10.)).text_color(rgb(FAINT)).truncate().child(crate::tools::short_path(&t.cwd)));
                if let Some(u) = u {
                    let frac = u.context as f32 / 200_000.0;
                    card = card.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().flex_1().h(px(3.)).bg(rgb(LINE)).child(div().h_full().w(relative(frac.clamp(0.0, 1.0))).bg(rgb(if frac > 0.8 { RED } else if frac > 0.5 { AMBER } else { GREEN }))))
                            .child(div().text_size(px(10.)).text_color(rgb(MUTED)).child(format!("{} · ${:.2} · {}", short(u.context), u.usd, u.account))),
                    );
                }
                if let Some(i) = item {
                    let tail: Vec<&str> = i.body.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect();
                    card = card.child(div().font_family(MONO).text_size(px(10.)).text_color(rgb(MUTED)).child(tail.join("\n")));
                }
                let mut row = div().flex().flex_wrap().gap(px(5.));
                if let Some(i) = item {
                    for o in &i.options {
                        let key = option_key(o);
                        if key.is_empty() {
                            continue;
                        }
                        let id = i.id;
                        row = row.child(btn(format!("ms-o-{id}-{key}"), o.chars().take(18).collect(), key == "1").on_click(cx.listener(move |this, _, _, cx| {
                            this.send(ClientMsg::InboxReply { id, text: key.clone() });
                            cx.notify();
                        })));
                    }
                }
                row = row.child(btn(format!("ms-open-{name}"), "open".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                    this.act.open = false;
                    this.open_tmux(&name);
                    cx.notify();
                })));
                card = card.child(row);
                col = col.child(card);
            }
            cols = cols.child(col);
        }
        let _ = t_now;
        div().flex().flex_col().gap(px(10.)).child(cols)
    }

    fn inbox_tab(&self, btn: &dyn Fn(String, String, bool) -> Stateful<Div>, t_now: i64, cx: &mut Context<Self>) -> Div {
        let a = &self.act;
        let mut col = div().flex().flex_col().gap(px(8.));
        if a.inbox.is_empty() {
            return col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("Nothing needs you. Agents that ask, finish, fail or hit a limit show up here."));
        }
        for it in &a.inbox {
            let (c, word) = match it.kind {
                InboxKind::NeedsYou => (RED, "needs you"),
                InboxKind::Done => (GREEN, "done"),
                InboxKind::Limit => (AMBER, "limit"),
                InboxKind::Failed => (RED, "failed"),
                InboxKind::Info => (MUTED, "info"),
            };
            let id = it.id;
            let tail: Vec<&str> = it.body.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
            let mut card = div()
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(8.))
                .bg(rgb(PANEL_HI))
                .border_1()
                .border_color(rgb(if a.reply_to == Some(id) { ACCENT } else { LINE }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().size(px(7.)).bg(rgb(c)))
                        .child(div().text_size(px(11.5)).text_color(rgb(FG)).child(crate::tools::tidy(&it.title)))
                        .child(div().text_size(px(10.5)).text_color(rgb(c)).child(word))
                        .child(div().flex_1())
                        .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(age(it.ts, t_now))),
                )
                .child(div().font_family(MONO).text_size(px(10.5)).text_color(rgb(MUTED)).child(tail.join("\n")));
            let mut row = div().flex().flex_wrap().gap(px(6.));
            for o in &it.options {
                let key = option_key(o);
                if key.is_empty() {
                    continue;
                }
                row = row.child(btn(format!("ib-o-{id}-{key}"), o.clone(), key == "1").on_click(cx.listener(move |this, _, _, cx| {
                    this.send(ClientMsg::InboxReply { id, text: key.clone() });
                    cx.notify();
                })));
            }
            if it.tmux.is_some() {
                row = row.child(btn(format!("ib-r-{id}"), "reply".into(), false).on_click(cx.listener(move |this, _, window, cx| {
                    this.act.reply_to = Some(id);
                    window.focus(&this.act.reply.focus_handle(cx), cx);
                    cx.notify();
                })));
                let t = it.tmux.clone().unwrap_or_default();
                row = row.child(btn(format!("ib-open-{id}"), "open".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                    this.act.open = false;
                    this.open_tmux(&t);
                    cx.notify();
                })));
            }
            row = row.child(btn(format!("ib-x-{id}"), "dismiss".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                this.send(ClientMsg::InboxDismiss { id });
                cx.notify();
            })));
            card = card.child(row);
            if a.reply_to == Some(id) {
                card = card.child(div().h(px(28.)).px(px(8.)).flex().items_center().rounded(px(5.)).bg(rgb(BG)).border_1().border_color(rgb(ACCENT)).text_size(px(11.5)).child(Input::new(&a.reply).appearance(false)));
            }
            col = col.child(card);
        }
        col.child(div().flex().child(btn("ib-clear".into(), "clear all".into(), false).on_click(cx.listener(|this, _, _, cx| {
            this.send(ClientMsg::InboxDismiss { id: 0 });
            cx.notify();
        }))))
    }

    fn usage_tab(&self, t_now: i64) -> Div {
        let mut col = div().flex().flex_col().gap(px(10.));
        let Some(u) = &self.act.usage else {
            return col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("asking the VM..."));
        };
        let bar = |frac: f32, c: u32| div().h(px(4.)).w_full().bg(rgb(LINE)).child(div().h_full().w(relative(frac.clamp(0.0, 1.0))).bg(rgb(c)));
        col = col.child(div().text_size(px(10.)).text_color(rgb(FAINT)).child("ACCOUNTS (cost is API list price, not your subscription bill)"));
        for acc in &u.accounts {
            let reset = acc.window_ends.filter(|e| *e > t_now).map(|e| format!("window resets in {}", dur(e - t_now))).unwrap_or_default();
            let limited = acc.limited_until.map(|l| if l > t_now { format!("limited, back in {}", dur(l - t_now)) } else { "limited".into() });
            col = col.child(
                div()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .rounded(px(8.))
                    .bg(rgb(PANEL_HI))
                    .child(
                        div()
                            .flex()
                            .gap(px(10.))
                            .child(div().text_size(px(11.5)).text_color(rgb(FG)).child(acc.id.clone()))
                            .child(div().flex_1())
                            .children(limited.map(|l| div().text_size(px(11.)).text_color(rgb(AMBER)).child(l)))
                            .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(format!("5h ${:.2} · 7d ${:.2}", acc.usd_5h, acc.usd_7d))),
                    )
                    .child(bar((acc.usd_5h / (acc.usd_7d.max(0.01))) as f32, ACCENT))
                    .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("5h: {} tokens ({} out)   7d: {}   {reset}", short(tok(&acc.w5h)), short(acc.w5h.output), short(tok(&acc.d7))))),
            );
        }
        col = col.child(div().text_size(px(10.)).text_color(rgb(FAINT)).pt(px(6.)).child("SESSIONS, LAST 7 DAYS"));
        // transcripts with no tmux session and pennies of spend (sub-agents, one-offs) are noise
        let hexid = |n: &str| n.len() == 8 && n.bytes().all(|b| b.is_ascii_hexdigit());
        for s in u.sessions.iter().filter(|s| !(hexid(&s.name) && s.usd < 1.0)).take(14) {
            // bar against a 200k window: a guide for "context is filling up", not an exact limit
            let frac = s.context as f32 / 200_000.0;
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().w(px(190.)).truncate().text_size(px(11.5)).text_color(rgb(FG)).child(crate::side::pretty_name(&s.name)))
                    .child(div().w(px(70.)).truncate().text_size(px(10.5)).text_color(rgb(FAINT)).child(s.account.clone()))
                    .child(div().w(px(90.)).child(bar(frac, if frac > 0.8 { RED } else if frac > 0.5 { AMBER } else { GREEN })))
                    .child(div().w(px(84.)).whitespace_nowrap().text_size(px(10.5)).text_color(rgb(MUTED)).child(format!("ctx {}", short(s.context))))
                    .child(div().flex_1().flex().justify_end().text_size(px(11.)).text_color(rgb(MUTED)).child(format!("${:.2}", s.usd))),
            );
        }
        col
    }

    fn rewind_tab(&self, btn: &dyn Fn(String, String, bool) -> Stateful<Div>, t_now: i64, cx: &mut Context<Self>) -> Div {
        let a = &self.act;
        let mut col = div().flex().flex_col().gap(px(8.));
        let mut chips = div().flex().flex_wrap().gap(px(6.));
        for t in self.tmux.iter().filter(|t| t.agent.is_some()) {
            let name = t.name.clone();
            chips = chips.child(btn(format!("rw-s-{}", t.name), crate::side::pretty(t), a.pick.as_deref() == Some(t.name.as_str())).on_click(cx.listener(move |this, _, _, cx| {
                this.act.pick = Some(name.clone());
                this.send(ClientMsg::ListCheckpoints { tmux: name.clone() });
                cx.notify();
            })));
        }
        col = col.child(chips);
        let Some(pick) = &a.pick else {
            return col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("Pick an agent. A checkpoint is taken before each of its turns; go back to any of them."));
        };
        let list = a.cps.get(pick).cloned().unwrap_or_default();
        if list.is_empty() {
            return col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("no checkpoints yet for this session"));
        }
        for c in list.iter().take(30) {
            let id = c.id;
            let mut row = div().flex().flex_wrap().gap(px(6.));
            for (label, code, chat) in [("restore code", true, false), ("code + chat", true, true)] {
                if chat && !c.chat {
                    continue;
                }
                let key = format!("rw{id}{code}{chat}");
                let hot = a.armed.as_deref() == Some(key.as_str());
                row = row.child(btn(format!("rw-{key}"), if hot { format!("really {label}?") } else { label.to_string() }, hot).on_click(cx.listener(move |this, _, _, cx| {
                    if this.armed_act(key.clone()) {
                        this.send(ClientMsg::RestoreCheckpoint { id, code, chat });
                        this.act.note = Some((false, "restoring...".into()));
                    }
                    cx.notify();
                })));
            }
            col = col.child(
                div()
                    .p(px(9.))
                    .flex()
                    .flex_col()
                    .gap(px(5.))
                    .rounded(px(8.))
                    .bg(rgb(PANEL_HI))
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(div().text_size(px(11.5)).text_color(rgb(FG)).flex_1().truncate().child(if c.prompt.is_empty() { "(no prompt)".into() } else { c.prompt.replace('\n', " ") }))
                            .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{} files · {}", c.files, age(c.ts, t_now)))),
                    )
                    .child(row),
            );
        }
        col
    }

    pub(crate) fn usage_closed(&mut self) {
        self.act.open = false;
        self.send(ClientMsg::WatchUsage(false));
    }
}

#[cfg(test)]
mod tests {
    use super::{age, dur, option_key, short};

    #[test]
    fn small_helpers() {
        assert_eq!(age(100, 130), "now");
        assert_eq!(age(0, 7200), "2h");
        assert_eq!(short(12_340), "12.3k");
        assert_eq!(dur(4_800), "1h 20m");
        assert_eq!(option_key("2. Yes, and don't ask again"), "2");
        assert_eq!(option_key("Yes"), "");
    }
}
