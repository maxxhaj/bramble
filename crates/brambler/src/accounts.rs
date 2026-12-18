//! Accounts (v26): several Claude logins on the VM, each its own CLAUDE_CONFIG_DIR.
//! Start a session as one, move a running session to another (resume or handoff),
//! add one with the OAuth link, rename, remove. Secrets never leave the VM.

use bramble_proto::{AccountInfo, ClientMsg};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;

use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::Brambler;

pub struct Accounts {
    pub open: bool,
    pub list: Vec<AccountInfo>,
    /// OAuth link shown by the server while a login waits: (slot id, url, tmux session to paste the code into)
    pub login: Option<(String, String, String)>,
    pub note: Option<(bool, String)>,
    pub new_id: Entity<InputState>,
    pub new_label: Entity<InputState>,
    armed: Option<String>,
    watching: bool,
}

impl Accounts {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            open: false,
            list: vec![],
            login: None,
            note: None,
            new_id: cx.new(|cx| InputState::new(window, cx).placeholder("id, e.g. work")),
            new_label: cx.new(|cx| InputState::new(window, cx).placeholder("label, e.g. Work Max")),
            armed: None,
            watching: false,
        }
    }
}

/// "[a-z0-9-]{1,24}", what the server accepts for a slot id.
pub fn valid_id(s: &str) -> bool {
    (1..=24).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Brambler {
    pub(crate) fn open_accounts(&mut self) {
        self.accts.open = true;
        self.accts.watching = true;
        self.send(ClientMsg::WatchAccounts(true)); // subscriptions end with each connection, so ask every time
    }

    pub(crate) fn on_accounts(&mut self, list: Vec<AccountInfo>) {
        self.accts.list = list;
    }

    pub(crate) fn on_account_login_url(&mut self, id: String, url: String, tmux: String) {
        self.accts.login = Some((id, url, tmux));
    }

    pub(crate) fn on_account_done(&mut self, ok: bool, msg: String) {
        self.accts.note = Some((!ok, msg.clone()));
        if !ok {
            self.say(true, msg);
        }
    }

    fn armed_once(&mut self, what: String) -> bool {
        if self.accts.armed.as_deref() == Some(&what) {
            self.accts.armed = None;
            true
        } else {
            self.accts.armed = Some(what);
            false
        }
    }

    pub(crate) fn accounts_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.accts.open {
            return None;
        }
        let a = &self.accts;
        let btn = |id: String, text: &str, hot: bool| {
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
                .child(text.to_string())
        };
        let mut rows = div().flex().flex_col().gap(px(8.));
        for acc in &a.list {
            let id = acc.id.clone();
            let (dot, state) = match (acc.logged_in, acc.limited) {
                (_, true) => (AMBER, "limit reached"),
                (true, _) => (GREEN, "signed in"),
                _ => (RED, "not signed in"),
            };
            let who = [acc.email.clone(), acc.plan.clone()].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let mut card = div().p(px(10.)).flex().flex_col().gap(px(6.)).rounded(px(8.)).bg(rgb(PANEL_HI)).border_1().border_color(rgb(LINE)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().size(px(7.)).bg(rgb(dot)))
                    .child(div().text_size(px(12.)).text_color(rgb(FG)).child(if acc.label.is_empty() { acc.id.clone() } else { acc.label.clone() }))
                    .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{} · {state}", acc.id)))
                    .child(div().flex_1())
                    .child(div().text_size(px(10.5)).text_color(rgb(MUTED)).child(who)),
            );
            let mut actions = div().flex().flex_wrap().gap(px(6.));
            {
                let id = id.clone();
                actions = actions.child(btn(format!("acc-login-{id}"), if acc.logged_in { "re-login" } else { "log in" }, !acc.logged_in).on_click(cx.listener(move |this, _, _, cx| {
                    this.send(ClientMsg::AccountLogin { id: id.clone() });
                    this.accts.note = Some((false, "asking the VM for a login link...".into()));
                    cx.notify();
                })));
            }
            if acc.logged_in {
                let id = id.clone();
                actions = actions.child(btn(format!("acc-new-{id}"), "new session here", false).on_click(cx.listener(move |this, _, _, cx| {
                    this.new_session_as(&id);
                    this.accts.open = false;
                    cx.notify();
                })));
            }
            if acc.id != "default" {
                let id = id.clone();
                let hot = self.accts.armed.as_deref() == Some(&format!("rm:{id}"));
                actions = actions.child(btn(format!("acc-rm-{id}"), if hot { "really remove?" } else { "remove" }, hot).on_click(cx.listener(move |this, _, _, cx| {
                    if this.armed_once(format!("rm:{id}")) {
                        this.send(ClientMsg::AccountRemove { id: id.clone() });
                    }
                    cx.notify();
                })));
            }
            card = card.child(actions);
            // running sessions: move each to another signed-in account (transcript is carried over)
            for s in &acc.sessions {
                let mut line = div().flex().flex_wrap().items_center().gap(px(6.)).child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(format!("{s}  →")));
                for to in a.list.iter().filter(|t| t.id != acc.id && t.logged_in) {
                    let (s, to_id) = (s.clone(), to.id.clone());
                    let hot = acc.limited;
                    line = line.child(btn(format!("acc-mv-{s}-{to_id}"), &if to.label.is_empty() { to.id.clone() } else { to.label.clone() }, hot).on_click(cx.listener(move |this, _, _, cx| {
                        this.send(ClientMsg::AccountSwitch { tmux: s.clone(), to: to_id.clone() });
                        this.accts.note = Some((false, format!("moving {s} to {to_id}...")));
                        cx.notify();
                    })));
                }
                card = card.child(line);
            }
            rows = rows.child(card);
        }
        if a.list.is_empty() {
            rows = rows.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("asking the VM..."));
        }
        // the OAuth link of a login in progress
        let login = a.login.as_ref().map(|(id, url, tmux)| {
            let (u1, u2, t) = (url.clone(), url.clone(), tmux.clone());
            div()
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(8.))
                .border_1()
                .border_color(rgb(ACCENT))
                .child(div().text_size(px(11.)).text_color(rgb(FG)).child(format!("Sign in `{id}`: open the link, approve, then paste the code in the session")))
                .child(div().text_size(px(10.)).text_color(rgb(FAINT)).child(url.clone()))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(btn("acc-open".into(), "open link", true).on_click(cx.listener(move |_, _, _, cx| cx.open_url(&u1))))
                        .child(btn("acc-copy".into(), "copy link", false).on_click(cx.listener(move |this, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(u2.clone()));
                            this.say(false, "login link copied".into());
                            cx.notify();
                        })))
                        .child(btn("acc-paste".into(), "paste the code", false).on_click(cx.listener(move |this, _, _, cx| {
                            this.accts.open = false;
                            this.open_tmux(&t);
                            cx.notify();
                        }))),
                )
        });
        let add = {
            let ok = valid_id(&a.new_id.read(cx).value()) ;
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().w(px(170.)).h(px(26.)).px(px(6.)).flex().items_center().rounded(px(5.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.)).child(Input::new(&a.new_id).appearance(false)))
                .child(div().flex_1().h(px(26.)).px(px(6.)).flex().items_center().rounded(px(5.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.)).child(Input::new(&a.new_label).appearance(false)))
                .child(btn("acc-add".into(), "add + log in", ok).on_click(cx.listener(|this, _, window, cx| {
                    let id = this.accts.new_id.read(cx).value().to_string();
                    if !valid_id(&id) {
                        this.say(true, "id: 1-24 of a-z 0-9 -".into());
                        return;
                    }
                    let label = this.accts.new_label.read(cx).value().to_string();
                    this.send(ClientMsg::AccountAdd { id, label });
                    this.accts.new_id.update(cx, |s, cx| s.set_value("", window, cx));
                    this.accts.new_label.update(cx, |s, cx| s.set_value("", window, cx));
                    cx.notify();
                })))
        };
        Some(
            div()
                .id("accounts")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.82))
                .font_family(UI)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.accts.open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("accounts-card")
                        .w(px(560.))
                        .max_h(px(640.))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(12.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(13.)).text_color(rgb(FG)).child("Accounts"))
                        .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("Each account is its own login on the VM. Start a session as one, or move a running one when a limit hits."))
                        .child(div().id("accounts-list").overflow_y_scroll().flex_1().child(rows))
                        .children(login)
                        .children(a.note.as_ref().map(|(err, t)| div().text_size(px(11.)).text_color(rgb(if *err { RED } else { MUTED })).child(t.clone())))
                        .child(add)
                        .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("esc to close")),
                ),
        )
    }

    /// `claude` as account `id`, in the folder the workspace list points at.
    pub(crate) fn new_session_as(&mut self, id: &str) {
        let repo = self.repos.get(self.repo_pick);
        let cwd = repo.map(|r| r.path.clone()).unwrap_or_else(|| "~".into());
        let base = repo.map(|r| r.name.clone()).unwrap_or_else(|| "home".into());
        let name = format!("{base}-{id}-claude");
        self.attach_q.push_back(name.clone());
        self.send(ClientMsg::NewTmuxAs { name: name.clone(), cwd, cmd: vec!["claude".into()], account: id.to_string() });
        self.set_mode(crate::sys::Mode::Work);
        self.say(false, format!("starting {name}..."));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn slot_ids() {
        assert!(super::valid_id("work-2"));
        assert!(!super::valid_id("Work"));
        assert!(!super::valid_id(""));
        assert!(!super::valid_id(&"a".repeat(25)));
    }
}
