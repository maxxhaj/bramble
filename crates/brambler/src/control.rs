//! Control (v29): auto-approve rules per project, paired devices (role, revoke) and the audit log.
//! Rules are Claude Code's own permission rules; the VM writes them into the project's settings.

use bramble_proto::{AuditEntry, ClientMsg, Device, DeviceRole, PermRule, Policy, RuleAction};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::*;

use crate::activity::{age, now_s};
use crate::view::{alpha, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::Brambler;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Rules,
    Devices,
    Audit,
}

pub struct Control {
    pub open: bool,
    pub tab: Tab,
    /// "" = global, else a project dir.
    pub scope: String,
    pub policy: Option<Policy>,
    pub sugg: Vec<(PermRule, u32)>,
    pub devices: Vec<Device>,
    pub audit: Vec<AuditEntry>,
    pub new_rule: Entity<InputState>,
    pub new_action: RuleAction,
    pub note: Option<(bool, String)>,
    armed: Option<String>,
}

impl Control {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            open: false,
            tab: Tab::Rules,
            scope: String::new(),
            policy: None,
            sugg: vec![],
            devices: vec![],
            audit: vec![],
            new_rule: cx.new(|cx| InputState::new(window, cx).placeholder("Bash(cargo test:*)   Edit(src/**)   WebFetch(domain:docs.rs)")),
            new_action: RuleAction::Allow,
            note: None,
            armed: None,
        }
    }
}

pub fn action_name(a: RuleAction) -> &'static str {
    match a {
        RuleAction::Allow => "allow",
        RuleAction::Deny => "deny",
        RuleAction::Ask => "ask",
    }
}

/// allow → deny → ask → allow
pub fn next_action(a: RuleAction) -> RuleAction {
    match a {
        RuleAction::Allow => RuleAction::Deny,
        RuleAction::Deny => RuleAction::Ask,
        RuleAction::Ask => RuleAction::Allow,
    }
}

/// A rule must look like `Tool` or `Tool(pattern)`; the server checks it too.
pub fn rule_ok(r: &str) -> bool {
    let r = r.trim();
    let name = r.split('(').next().unwrap_or("");
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && (!r.contains('(') || r.ends_with(')'))
}

impl Brambler {
    pub(crate) fn open_control(&mut self, tab: Tab) {
        self.ctl.open = true;
        self.ctl.tab = tab;
        if self.ctl.scope.is_empty() && tab == Tab::Rules {
            if let Some(r) = self.repos.get(self.repo_pick) {
                self.ctl.scope = r.path.clone();
            }
        }
        self.control_fetch();
    }

    fn control_fetch(&mut self) {
        match self.ctl.tab {
            Tab::Rules => {
                let scope = self.ctl.scope.clone();
                self.send(ClientMsg::GetPolicy { scope: scope.clone() });
                self.send(ClientMsg::SuggestRules { scope });
            }
            Tab::Devices => self.send(ClientMsg::ListDevices),
            Tab::Audit => self.send(ClientMsg::GetAudit { before: 0, limit: 80 }),
        }
    }

    pub(crate) fn on_policy(&mut self, p: Policy) {
        if p.scope == self.ctl.scope {
            self.ctl.policy = Some(p);
        }
    }

    fn set_policy(&mut self, f: impl FnOnce(&mut Policy)) {
        let Some(mut p) = self.ctl.policy.clone() else { return };
        f(&mut p);
        self.send(ClientMsg::SetPolicy(p.clone()));
        self.ctl.policy = Some(p);
        let scope = self.ctl.scope.clone();
        self.send(ClientMsg::SuggestRules { scope });
    }

    pub(crate) fn control_subscribe(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.ctl.new_rule.clone();
        cx.subscribe_in(&input, window, |this: &mut Self, st, ev: &InputEvent, window, cx| {
            if matches!(ev, InputEvent::PressEnter { .. }) {
                let rule = st.read(cx).value().trim().to_string();
                if !rule_ok(&rule) {
                    this.say(true, "a rule looks like Bash(cargo test:*) or Edit".into());
                    return;
                }
                let action = this.ctl.new_action;
                this.set_policy(|p| p.rules.push(PermRule { rule, action }));
                st.update(cx, |s, cx| s.set_value("", window, cx));
                cx.notify();
            }
        })
        .detach();
    }

    fn armed_ctl(&mut self, what: String) -> bool {
        if self.ctl.armed.as_deref() == Some(&what) {
            self.ctl.armed = None;
            true
        } else {
            self.ctl.armed = Some(what);
            false
        }
    }

    pub(crate) fn control_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.ctl.open {
            return None;
        }
        let c = &self.ctl;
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
        for (tab, name) in [(Tab::Rules, "auto-approve"), (Tab::Devices, "devices"), (Tab::Audit, "audit log")] {
            tabs = tabs.child(btn(format!("ctl-tab-{name}"), name.into(), c.tab == tab).on_click(cx.listener(move |this, _, _, cx| {
                this.ctl.tab = tab;
                this.control_fetch();
                cx.notify();
            })));
        }
        let body = match c.tab {
            Tab::Rules => self.rules_tab(&btn, cx),
            Tab::Devices => self.devices_tab(&btn, t_now, cx),
            Tab::Audit => self.audit_tab(t_now),
        };
        Some(
            div()
                .id("control")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.82))
                .font_family(UI)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ctl.open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("control-card")
                        .w(px(680.))
                        .max_h(px(700.))
                        .p(px(20.))
                        .flex()
                        .flex_col()
                        .gap(px(12.))
                        .rounded(px(12.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().flex().items_center().gap(px(12.)).child(div().text_size(px(13.)).text_color(rgb(FG)).child("Control")).child(tabs))
                        .child(div().id("control-body").overflow_y_scroll().flex_1().child(body))
                        .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("esc to close")),
                ),
        )
    }

    fn rules_tab(&self, btn: &dyn Fn(String, String, bool) -> Stateful<Div>, cx: &mut Context<Self>) -> Div {
        let c = &self.ctl;
        let mut col = div().flex().flex_col().gap(px(10.));
        // scope: global or one of the projects
        let mut chips = div().flex().flex_wrap().gap(px(5.));
        let mut scopes: Vec<(String, String)> = vec![(String::new(), "global".into())];
        scopes.extend(self.repos.iter().take(12).map(|r| (r.path.clone(), r.name.clone())));
        for (path, name) in scopes {
            let on = c.scope == path;
            chips = chips.child(btn(format!("ctl-sc-{name}"), name, on).on_click(cx.listener(move |this, _, _, cx| {
                this.ctl.scope = path.clone();
                this.ctl.policy = None;
                this.ctl.sugg.clear();
                this.control_fetch();
                cx.notify();
            })));
        }
        col = col.child(chips);
        let Some(p) = &c.policy else {
            return col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("asking the VM..."));
        };
        col = col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(if p.scope.is_empty() {
            "Global rules (~/.claude/settings.json). Claude Code applies them itself: allowed things stop asking, denied things are refused.".to_string()
        } else {
            format!("Rules for {} (.claude/settings.local.json). Click an action to cycle allow, deny, ask.", p.scope.replace("/home/herd", "~"))
        }));
        // the server also answers prompts that slip through
        let auto = p.auto_answer;
        col = col.child(div().flex().child(btn("ctl-auto".into(), if auto { "server answers matching prompts: on".into() } else { "server answers matching prompts: off".into() }, auto).on_click(cx.listener(move |this, _, _, cx| {
            this.set_policy(|p| p.auto_answer = !auto);
            cx.notify();
        }))));
        for (i, r) in p.rules.iter().enumerate() {
            let col_c = match r.action {
                RuleAction::Allow => GREEN,
                RuleAction::Deny => RED,
                RuleAction::Ask => AMBER,
            };
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(10.))
                    .py(px(5.))
                    .rounded(px(6.))
                    .bg(rgb(PANEL_HI))
                    .child(
                        div()
                            .id(ElementId::Name(format!("ctl-act-{i}").into()))
                            .w(px(46.))
                            .text_size(px(11.))
                            .text_color(rgb(col_c))
                            .cursor_pointer()
                            .child(action_name(r.action))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_policy(|p| {
                                    if let Some(r) = p.rules.get_mut(i) {
                                        r.action = next_action(r.action);
                                    }
                                });
                                cx.notify();
                            })),
                    )
                    .child(div().flex_1().min_w_0().truncate().font_family(MONO).text_size(px(11.5)).text_color(rgb(FG)).child(r.rule.clone()))
                    .child(
                        div()
                            .id(ElementId::Name(format!("ctl-rm-{i}").into()))
                            .text_size(px(11.))
                            .text_color(rgb(FAINT))
                            .cursor_pointer()
                            .hover(|d| d.text_color(rgb(RED)))
                            .child("remove")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.set_policy(|p| {
                                    if i < p.rules.len() {
                                        p.rules.remove(i);
                                    }
                                });
                                cx.notify();
                            })),
                    ),
            );
        }
        if p.rules.is_empty() {
            col = col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("no rules yet: every permission prompt reaches you"));
        }
        let na = c.new_action;
        col = col.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(btn("ctl-newact".into(), action_name(na).into(), true).on_click(cx.listener(move |this, _, _, cx| {
                    this.ctl.new_action = next_action(na);
                    cx.notify();
                })))
                .child(div().flex_1().h(px(28.)).px(px(8.)).flex().items_center().rounded(px(5.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.)).font_family(MONO).child(Input::new(&c.new_rule).appearance(false))),
        );
        if !c.sugg.is_empty() {
            col = col.child(div().text_size(px(10.)).text_color(rgb(FAINT)).pt(px(6.)).child("SUGGESTED: you approved these by hand"));
            for (j, (r, n)) in c.sugg.iter().take(8).enumerate() {
                let have = p.rules.iter().any(|x| x.rule == r.rule);
                if have {
                    continue;
                }
                let rule = r.clone();
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().truncate().font_family(MONO).text_size(px(11.5)).text_color(rgb(MUTED)).child(r.rule.clone()))
                        .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(format!("{n}x")))
                        .child(btn(format!("ctl-sg-{j}"), "allow".into(), false).on_click(cx.listener(move |this, _, _, cx| {
                            let r = rule.clone();
                            this.set_policy(|p| p.rules.push(PermRule { rule: r.rule, action: RuleAction::Allow }));
                            cx.notify();
                        }))),
                );
            }
        }
        col
    }

    fn devices_tab(&self, btn: &dyn Fn(String, String, bool) -> Stateful<Div>, t_now: i64, cx: &mut Context<Self>) -> Div {
        let c = &self.ctl;
        let mut col = div().flex().flex_col().gap(px(8.));
        if c.devices.is_empty() {
            return col.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("asking the VM... (needs server v29 device support)"));
        }
        for d in &c.devices {
            let id = d.id.clone();
            let view_only = d.role == DeviceRole::ViewOnly;
            let seen = if d.online { format!("online{}", if d.path.is_empty() { String::new() } else { format!(" · {}", d.path) }) } else { format!("seen {} ago", age(d.last_seen, t_now)) };
            let mut row = div().flex().flex_wrap().gap(px(6.));
            if !d.me {
                let (id1, id2) = (id.clone(), id.clone());
                row = row.child(btn(format!("dv-role-{id}"), if view_only { "make full".into() } else { "make view-only".into() }, false).on_click(cx.listener(move |this, _, _, cx| {
                    this.send(ClientMsg::SetRole { id: id1.clone(), role: if view_only { DeviceRole::Full } else { DeviceRole::ViewOnly } });
                    cx.notify();
                })));
                let hot = c.armed.as_deref() == Some(&format!("rv:{id}"));
                row = row.child(btn(format!("dv-rv-{id}"), if hot { "really revoke?".into() } else { "revoke".into() }, hot).on_click(cx.listener(move |this, _, _, cx| {
                    if this.armed_ctl(format!("rv:{id2}")) {
                        this.send(ClientMsg::RevokeDevice { id: id2.clone() });
                    }
                    cx.notify();
                })));
            }
            col = col.child(
                div()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .rounded(px(8.))
                    .bg(rgb(PANEL_HI))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().size(px(7.)).bg(rgb(if d.online { GREEN } else { FAINT })))
                            .child(div().text_size(px(11.5)).text_color(rgb(FG)).child(if d.name.is_empty() { d.id.chars().take(8).collect::<String>() } else { d.name.clone() }))
                            .children(d.me.then(|| div().text_size(px(10.5)).text_color(rgb(ACCENT)).child("this device")))
                            .child(div().flex_1())
                            .child(div().text_size(px(10.5)).text_color(rgb(if view_only { AMBER } else { MUTED })).child(if view_only { "view-only" } else { "full access" }))
                            .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child(seen)),
                    )
                    .child(row),
            );
        }
        col
    }

    fn audit_tab(&self, t_now: i64) -> Div {
        let mut col = div().flex().flex_col().gap(px(2.)).font_family(MONO).text_size(px(11.));
        if self.ctl.audit.is_empty() {
            return col.child(div().text_color(rgb(FAINT)).child("nothing logged yet (or the server does not log this yet)"));
        }
        for e in &self.ctl.audit {
            col = col.child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(div().w(px(34.)).text_color(rgb(FAINT)).child(age(e.ts, t_now)))
                    .child(div().w(px(90.)).truncate().text_color(rgb(MUTED)).child(e.device.clone()))
                    .child(div().w(px(70.)).text_color(rgb(FG)).child(e.action.clone()))
                    .child(div().flex_1().min_w_0().truncate().text_color(rgb(MUTED)).child(e.detail.clone())),
            );
        }
        col
    }
}

#[cfg(test)]
mod tests {
    use super::{next_action, rule_ok};
    use bramble_proto::RuleAction;

    #[test]
    fn rules() {
        assert!(rule_ok("Bash(cargo test:*)"));
        assert!(rule_ok("Edit"));
        assert!(!rule_ok("Bash(cargo"));
        assert!(!rule_ok(""));
        assert!(!rule_ok("rm -rf"));
        assert_eq!(next_action(RuleAction::Ask), RuleAction::Allow);
    }
}
