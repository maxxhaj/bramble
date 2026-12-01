//! Team chat: when the focused pane belongs to a team (`<team>-lead`,
//! `<team>-wN`), a strip beside the grid shows who told whom what, what is
//! still queued, and lets you message any member.

use bramble_proto::{ClientMsg, TeamMessage};
use gpui_kit::*;

use crate::view::{STEEL, alpha, icon, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, PANEL_HI, TOPBAR, UI};
use crate::{Brambler, View};

pub const TEAM_W: f32 = 300.0;

/// "api-lead" -> ("api", "lead"), "api-w2" -> ("api", "w2").
pub fn team_of(session: &str) -> Option<(&str, &str)> {
    if let Some(t) = session.strip_suffix("-lead") {
        return Some((t, "lead"));
    }
    let (t, role) = session.rsplit_once("-w")?;
    (!t.is_empty() && !role.is_empty() && role.chars().all(|c| c.is_ascii_digit())).then(|| (t, &session[t.len() + 1..]))
}

/// A second report of the same message (queued, then delivered) replaces it.
pub fn upsert(list: &mut Vec<TeamMessage>, m: TeamMessage) {
    match list.iter_mut().find(|x| x.at == m.at && x.from == m.from && x.to == m.to && x.text == m.text) {
        Some(x) => *x = m,
        None => list.push(m),
    }
    if list.len() > 300 {
        list.remove(0);
    }
}

impl Brambler {
    /// The team of the focused pane, if it has at least one living teammate.
    pub(crate) fn focused_team(&self) -> Option<String> {
        let View::Term(id) = self.view else { return None };
        let name = self.tmux_att.iter().find(|(_, v)| **v == id)?.0;
        let team = team_of(name)?.0;
        let members = self.tmux.iter().filter(|t| team_of(&t.name).map_or(false, |x| x.0 == team)).count();
        (members > 1).then(|| team.to_string())
    }

    /// Width the team strip takes from the grid right now.
    pub(crate) fn team_w(&self) -> f32 {
        if !self.team_hidden && self.win_w > 860.0 && self.focused_team().is_some() {
            TEAM_W
        } else {
            0.0
        }
    }

    /// Backfill a team's log the first time it is looked at.
    pub(crate) fn sync_team(&mut self) {
        if let Some(t) = self.focused_team() {
            if !self.team_msgs.contains_key(&t) {
                self.team_msgs.insert(t.clone(), Vec::new());
                self.send(ClientMsg::TeamLog { team: t });
            }
        }
    }

    /// Messages still waiting to reach this session.
    pub(crate) fn queued_for(&self, session: &str) -> usize {
        self.team_msgs.values().flatten().filter(|m| !m.delivered && m.to == session).count()
    }

    pub(crate) fn send_team_message(&mut self, text: String) {
        let Some(team) = self.focused_team() else { return };
        let to = self.team_to.clone().filter(|t| team_of(t).map_or(false, |x| x.0 == team)).unwrap_or_else(|| format!("{team}-lead"));
        self.send(ClientMsg::TmuxPrompt { name: to, text, from: None });
    }

    pub(crate) fn team_view(&self, cx: &mut Context<Self>) -> Div {
        let team = self.focused_team().unwrap_or_default();
        let mut members: Vec<&str> = self.tmux.iter().map(|t| t.name.as_str()).filter(|n| team_of(n).map_or(false, |x| x.0 == team)).collect();
        members.sort_by_key(|n| (!n.ends_with("-lead"), n.to_string()));
        let to = self.team_to.clone().filter(|t| members.contains(&t.as_str())).or_else(|| members.first().map(|m| m.to_string())).unwrap_or_default();
        let short = |n: &str| team_of(n).filter(|x| x.0 == team).map_or_else(|| n.to_string(), |x| x.1.to_string());
        let mut chips = div().flex().flex_wrap().gap(px(5.));
        for (i, m) in members.iter().enumerate() {
            let on = *m == to;
            let name = m.to_string();
            let queued = self.queued_for(m);
            chips = chips.child(
                div()
                    .id(ElementId::Name(format!("tm-to{i}").into()))
                    .px(px(8.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .bg(if on { alpha(ACCENT, 0.2) } else { alpha(PANEL_HI, 1.0) })
                    .text_size(px(10.5))
                    .text_color(rgb(if on { FG } else { MUTED }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.team_to = Some(name.clone());
                        cx.notify();
                    }))
                    .child(short(m))
                    .children((queued > 0).then(|| div().text_color(rgb(AMBER)).child(queued.to_string()))),
            );
        }
        let mut log = div().id("tm-log").flex_1().min_h_0().overflow_y_scroll().track_scroll(&self.team_scroll).flex().flex_col().gap(px(8.)).p(px(10.));
        let msgs = self.team_msgs.get(&team).map(Vec::as_slice).unwrap_or_default();
        if msgs.is_empty() {
            log = log.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("no messages yet. tell the lead what to do."));
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
        for m in msgs {
            let ago = now.saturating_sub(m.at);
            let ago = if ago < 60 { format!("{ago}s") } else if ago < 3600 { format!("{}m", ago / 60) } else { format!("{}h", ago / 3600) };
            let body: String = m.text.chars().take(600).collect();
            log = log.child(
                div()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .p(px(8.))
                    .rounded(px(8.))
                    .bg(if m.from == "you" { alpha(ACCENT, 0.10) } else { alpha(PANEL_HI, 0.9) })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .text_size(px(9.5))
                            .child(div().size(px(5.)).rounded_full().bg(rgb(if m.delivered { GREEN } else { AMBER })))
                            .child(div().text_color(rgb(MUTED)).child(format!("{} -> {}", short(&m.from), short(&m.to))))
                            .child(div().text_color(rgb(FAINT)).child(if m.delivered { ago } else { format!("queued {ago}") })),
                    )
                    .child(div().text_size(px(11.)).text_color(rgb(FG)).child(body)),
            );
        }
        div()
            .absolute()
            .top_0()
            .right_0()
            .w(px(TEAM_W))
            .h(px(self.win_h - TOPBAR))
            .flex()
            .flex_col()
            .font_family(UI)
            .bg(alpha(BG, 0.94))
            .border_l_1()
            .border_color(rgb(LINE))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex_none()
                    .p(px(10.))
                    .flex()
                    .flex_col()
                    .gap(px(8.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(div().flex().items_center().gap(px(7.)).child(icon("users", 14., STEEL)).child(div().text_size(px(12.)).text_color(rgb(FG)).child(format!("team {team}"))))
                            .child(div().id("tm-hide").cursor_pointer().child(icon("x", 12., MUTED)).on_click(cx.listener(|this, _, _, cx| {
                                this.team_hidden = true;
                                cx.notify();
                            }))),
                    )
                    .child(chips),
            )
            .child(log)
            .child(
                div()
                    .flex_none()
                    .m(px(10.))
                    .px(px(8.))
                    .py(px(6.))
                    .rounded(px(8.))
                    .bg(rgb(PANEL))
                    .border_1()
                    .border_color(rgb(LINE))
                    .child(div().text_size(px(9.5)).text_color(rgb(FAINT)).child(format!("to {}  ·  enter sends", short(&to))))
                    .child(div().text_size(px(11.5)).child(gpui_kit::component::input::Input::new(&self.team_input).appearance(false))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{team_of, upsert};
    use bramble_proto::TeamMessage;

    #[test]
    fn team_names_and_receipts() {
        assert_eq!(team_of("api-lead"), Some(("api", "lead")));
        assert_eq!(team_of("herd-vm-w12"), Some(("herd-vm", "w12")));
        assert_eq!(team_of("bramble-sh"), None);
        assert_eq!(team_of("x-web"), None);
        let m = |d| TeamMessage { at: 1, team: "a".into(), from: "you".into(), to: "a-w1".into(), text: "hi".into(), delivered: d };
        let mut l = Vec::new();
        upsert(&mut l, m(false));
        upsert(&mut l, m(true));
        assert_eq!(l.len(), 1);
        assert!(l[0].delivered);
    }
}
