//! Pull requests: the open ones for the chosen project, and one read like
//! GitHub's "files changed": description, checks, conversation and the diff,
//! with comment / approve / request changes / check out / merge / close.
//! `gh` runs on the VM with your GitHub login, so the Mac holds no token.

use std::rc::Rc;

use bramble_proto::{ClientMsg, Pr, PrAction, PrCheck, PrComment};
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::*;

use crate::view::{alpha, keycap, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, STEEL, UI};
use crate::Brambler;

/// One pull request in full, as the server sent it.
pub struct PrDetail {
    pub repo: String,
    pub pr: Pr,
    pub body: String,
    pub diff: String,
    pub diff_truncated: bool,
    pub checks: Vec<PrCheck>,
    pub comments: Vec<PrComment>,
}

pub struct Prs {
    pub repo: String,
    pub list: Option<Vec<Pr>>,
    pub sel: Option<u32>,
    pub detail: Option<(PrDetail, Rc<Vec<(u32, SharedString)>>)>,
    pub loading: bool,
    pub body: Entity<TextareaState>,
    pub merge: usize,
    armed: Option<String>,
    scroll: UniformListScrollHandle,
}

const METHODS: [&str; 3] = ["squash", "merge", "rebase"];

impl Prs {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            repo: String::new(),
            list: None,
            sel: None,
            detail: None,
            loading: false,
            body: cx.new(|cx| TextareaState::new(window, cx).placeholder("comment, or the reason when requesting changes")),
            merge: 0,
            armed: None,
            scroll: UniformListScrollHandle::new(),
        }
    }
}

/// The colour a unified-diff line earns.
pub fn diff_color(line: &str) -> u32 {
    if line.starts_with("+++") || line.starts_with("---") || line.starts_with("diff ") || line.starts_with("index ") {
        FG
    } else if line.starts_with('+') {
        GREEN
    } else if line.starts_with('-') {
        RED
    } else if line.starts_with("@@") {
        AMBER
    } else {
        MUTED
    }
}

/// Everything below the header as coloured lines.
pub fn rows(d: &PrDetail) -> Vec<(u32, SharedString)> {
    let mut out: Vec<(u32, SharedString)> = Vec::new();
    let mut push = |c: u32, t: &str| out.push((c, SharedString::from(t.replace('\t', "    "))));
    for l in d.body.lines().take(60) {
        push(FG, l);
    }
    if d.body.trim().is_empty() {
        push(FAINT, "(no description)");
    }
    if !d.checks.is_empty() {
        push(FAINT, "");
        push(STEEL, "CHECKS");
        for c in &d.checks {
            let col = match c.state.as_str() {
                "pass" => GREEN,
                "fail" => RED,
                "pending" => AMBER,
                _ => MUTED,
            };
            push(col, &format!("  {:<8} {}", c.state, c.name));
        }
    }
    if !d.comments.is_empty() {
        push(FAINT, "");
        push(STEEL, "CONVERSATION");
        for c in &d.comments {
            let at = match (&c.path, c.line) {
                (Some(p), Some(l)) => format!(" on {p}:{l}"),
                (Some(p), None) => format!(" on {p}"),
                _ => String::new(),
            };
            let state = if c.state.is_empty() { String::new() } else { format!(" [{}]", c.state.to_lowercase().replace('_', " ")) };
            push(MUTED, &format!("{}{state}{at}", c.author));
            for l in c.body.lines().take(12) {
                push(FG, &format!("  {l}"));
            }
        }
    }
    push(FAINT, "");
    push(STEEL, if d.diff_truncated { "DIFF (cut at 4 MB)" } else { "DIFF" });
    for l in d.diff.lines() {
        push(diff_color(l), l);
    }
    out
}

impl Brambler {
    pub(crate) fn open_prs(&mut self) {
        self.set_mode(crate::sys::Mode::Prs);
        let repo = self.repos.get(self.repo_pick).map(|r| r.path.clone()).unwrap_or_default();
        if repo != self.prs.repo || self.prs.list.is_none() {
            self.prs.repo = repo;
            self.prs.list = None;
            self.prs.detail = None;
            self.prs.sel = None;
            self.refresh_prs();
        }
    }

    pub(crate) fn refresh_prs(&mut self) {
        if self.prs.repo.is_empty() {
            return;
        }
        self.prs.loading = true;
        self.send(ClientMsg::Prs { repo: self.prs.repo.clone() });
    }

    fn pick_pr(&mut self, number: u32) {
        self.prs.sel = Some(number);
        self.prs.detail = None;
        self.send(ClientMsg::PrGet { repo: self.prs.repo.clone(), number });
    }

    pub(crate) fn on_prs(&mut self, repo: String, items: Vec<Pr>) {
        if repo == self.prs.repo {
            self.prs.loading = false;
            self.prs.list = Some(items);
        }
    }

    pub(crate) fn on_pr_detail(&mut self, d: PrDetail) {
        if d.repo == self.prs.repo && self.prs.sel == Some(d.pr.number) {
            let r = Rc::new(rows(&d));
            self.prs.detail = Some((d, r));
        }
    }

    pub(crate) fn on_pr_done(&mut self, repo: String, number: u32, ok: bool, msg: String) {
        self.say(!ok, msg);
        if ok && repo == self.prs.repo {
            self.refresh_prs();
            if self.prs.sel == Some(number) {
                self.send(ClientMsg::PrGet { repo, number });
            }
        }
    }

    fn pr_act(&mut self, number: u32, action: PrAction, cx: &mut Context<Self>) {
        self.prs.armed = None;
        self.send(ClientMsg::PrAct { repo: self.prs.repo.clone(), number, action });
        self.say(false, "asking GitHub...".into());
        let _ = cx;
    }

    fn pr_armed(&mut self, what: &str) -> bool {
        if self.prs.armed.as_deref() == Some(what) {
            self.prs.armed = None;
            true
        } else {
            self.prs.armed = Some(what.to_string());
            false
        }
    }

    pub(crate) fn prs_view(&self, cx: &mut Context<Self>) -> Div {
        let p = &self.prs;
        let badge = |text: String, c: u32| div().flex_none().px(px(5.)).rounded(px(4.)).bg(alpha(c, 0.16)).text_size(px(9.5)).text_color(rgb(c)).child(text);

        let mut list = div().id("pr-list").flex_none().w(px(330.)).h_full().overflow_y_scroll().p(px(6.)).border_r_1().border_color(rgb(LINE)).bg(alpha(PANEL, 0.6));
        let repo_name = p.repo.rsplit('/').next().unwrap_or("").to_string();
        list = list.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .px(px(6.))
                .py(px(6.))
                .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(format!("pull requests · {repo_name}")))
                .child(keycap("pr-refresh", "refresh".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                    this.refresh_prs();
                    cx.notify();
                }))),
        );
        match &p.list {
            None => list = list.child(div().px(px(8.)).text_size(px(11.)).text_color(rgb(FAINT)).child(if p.repo.is_empty() { "no project chosen" } else { "asking GitHub (about 5 seconds)..." })),
            Some(items) if items.is_empty() => list = list.child(div().px(px(8.)).text_size(px(11.)).text_color(rgb(FAINT)).child("no open pull requests")),
            Some(items) => {
                for pr in items {
                    let n = pr.number;
                    let on = p.sel == Some(n);
                    let mut badges = div().flex().flex_wrap().gap(px(4.));
                    if pr.draft {
                        badges = badges.child(badge("draft".into(), FAINT));
                    }
                    badges = match pr.checks.as_str() {
                        "pass" => badges.child(badge("checks pass".into(), GREEN)),
                        "fail" => badges.child(badge("checks fail".into(), RED)),
                        "pending" => badges.child(badge("checks running".into(), AMBER)),
                        _ => badges,
                    };
                    badges = match pr.review.as_str() {
                        "APPROVED" => badges.child(badge("approved".into(), GREEN)),
                        "CHANGES_REQUESTED" => badges.child(badge("changes requested".into(), RED)),
                        "REVIEW_REQUIRED" => badges.child(badge("needs review".into(), AMBER)),
                        _ => badges,
                    };
                    if pr.mergeable == "CONFLICTING" {
                        badges = badges.child(badge("conflicts".into(), RED));
                    }
                    list = list.child(
                        div()
                            .id(ElementId::Name(format!("pr-{n}").into()))
                            .flex_none()
                            .px(px(8.))
                            .py(px(7.))
                            .flex()
                            .flex_col()
                            .gap(px(4.))
                            .rounded(px(6.))
                            .cursor_pointer()
                            .bg(if on { alpha(crate::view::ACCENT, 0.14) } else { alpha(BG, 0.0) })
                            .hover(|d| d.bg(rgb(PANEL_HI)))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.pick_pr(n);
                                cx.notify();
                            }))
                            .child(div().flex().gap(px(6.)).child(div().flex_none().text_size(px(11.)).text_color(rgb(FAINT)).child(format!("#{n}"))).child(div().min_w_0().truncate().text_size(px(11.5)).text_color(rgb(if on { FG } else { MUTED })).child(pr.title.clone())))
                            .child(div().truncate().text_size(px(9.5)).text_color(rgb(FAINT)).child(format!("{} · {} → {} · +{} -{}", pr.author, pr.head, pr.base, pr.additions, pr.deletions)))
                            .child(badges),
                    );
                }
            }
        }

        let mut right = div().flex_1().min_w_0().h_full().flex().flex_col();
        match (&p.detail, p.sel) {
            (_, None) => right = right.child(div().p(px(16.)).text_size(px(11.5)).text_color(rgb(FAINT)).child("pick a pull request")),
            (None, Some(_)) => right = right.child(div().p(px(16.)).text_size(px(11.5)).text_color(rgb(FAINT)).child("loading the diff...")),
            (Some((d, lines)), Some(n)) => {
                let pr = &d.pr;
                let conflicts = pr.mergeable == "CONFLICTING";
                let own = |id: &'static str, text: &'static str, primary: bool| keycap(id, text.into(), None, primary, false);
                let merge_key = format!("merge{n}");
                let close_key = format!("close{n}");
                let merge_hot = p.armed.as_deref() == Some(merge_key.as_str());
                let close_hot = p.armed.as_deref() == Some(close_key.as_str());
                let (mk, ck) = (merge_key.clone(), close_key.clone());
                let method = METHODS[p.merge];
                let actions = div()
                    .flex_none()
                    .flex()
                    .flex_wrap()
                    .gap(px(6.))
                    .items_center()
                    .child(own("pra-comment", "comment", false).on_click(cx.listener(move |this, _, window, cx| {
                        let body = this.prs.body.read(cx).value().trim().to_string();
                        if body.is_empty() {
                            this.say(true, "write a comment first".into());
                        } else {
                            this.pr_act(n, PrAction::Comment { body }, cx);
                            this.prs.body.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        cx.notify();
                    })))
                    .child(own("pra-approve", "approve", true).on_click(cx.listener(move |this, _, window, cx| {
                        let body = this.prs.body.read(cx).value().trim().to_string();
                        this.pr_act(n, PrAction::Approve { body }, cx);
                        this.prs.body.update(cx, |s, cx| s.set_value("", window, cx));
                        cx.notify();
                    })))
                    .child(own("pra-changes", "request changes", false).on_click(cx.listener(move |this, _, window, cx| {
                        let body = this.prs.body.read(cx).value().trim().to_string();
                        if body.is_empty() {
                            this.say(true, "say what to change first".into());
                        } else {
                            this.pr_act(n, PrAction::RequestChanges { body }, cx);
                            this.prs.body.update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        cx.notify();
                    })))
                    .child(own("pra-checkout", "check out", false).on_click(cx.listener(move |this, _, _, cx| {
                        this.pr_act(n, PrAction::Checkout, cx);
                        cx.notify();
                    })))
                    .child(div().w(px(1.)).h(px(18.)).bg(rgb(LINE)))
                    .child(keycap("pra-method", method.into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                        this.prs.merge = (this.prs.merge + 1) % METHODS.len();
                        cx.notify();
                    })))
                    .child(keycap("pra-merge", if merge_hot { format!("click again to {method}") } else { "merge".into() }, None, merge_hot, true).on_click(cx.listener(move |this, _, _, cx| {
                        if conflicts {
                            this.say(true, "this pull request has conflicts; resolve them first".into());
                        } else if this.pr_armed(&mk) {
                            let m = METHODS[this.prs.merge].to_string();
                            this.pr_act(n, PrAction::Merge { method: m }, cx);
                        }
                        cx.notify();
                    })))
                    .child(keycap("pra-close", if close_hot { "click again to close".into() } else { "close".into() }, None, close_hot, true).on_click(cx.listener(move |this, _, _, cx| {
                        if this.pr_armed(&ck) {
                            this.pr_act(n, PrAction::Close, cx);
                        }
                        cx.notify();
                    })))
                    .child(keycap("pra-open", "open on GitHub".into(), None, false, false).on_click({
                        let url = pr.url.clone();
                        cx.listener(move |_, _, _, cx| cx.open_url(&url))
                    }));
                let head = div()
                    .flex_none()
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(div().text_size(px(13.)).text_color(rgb(FG)).child(format!("#{} {}", pr.number, pr.title)))
                    .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{} wants to merge {} into {} · +{} -{}{}", pr.author, pr.head, pr.base, pr.additions, pr.deletions, if conflicts { " · has conflicts" } else { "" })))
                    .child(div().h(px(64.)).px(px(8.)).py(px(5.)).rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.)).child(Textarea::new(&p.body).appearance(false).h_full()))
                    .child(actions);
                let n_rows = lines.len();
                let rows = lines.clone();
                let body = uniform_list("pr-rows", n_rows, move |range, _, _| range.map(|i| div().h(px(17.)).px(px(12.)).whitespace_nowrap().overflow_hidden().text_color(rgb(rows[i].0)).child(rows[i].1.clone())).collect())
                    .track_scroll(&p.scroll)
                    .size_full();
                right = right.child(head).child(div().flex_1().min_h_0().font_family(MONO).text_size(px(11.)).child(body));
            }
        }
        div().size_full().flex().pb(px(8.)).font_family(UI).child(list).child(right)
    }
}

#[cfg(test)]
mod tests {
    use super::diff_color;
    use crate::view::{AMBER, FG, GREEN, MUTED, RED};

    #[test]
    fn diff_lines() {
        assert_eq!(diff_color("+added"), GREEN);
        assert_eq!(diff_color("-gone"), RED);
        assert_eq!(diff_color("@@ -1 +1 @@"), AMBER);
        assert_eq!(diff_color("+++ b/x"), FG);
        assert_eq!(diff_color(" context"), MUTED);
    }
}
