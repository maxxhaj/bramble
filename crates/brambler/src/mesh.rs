//! Mesh: your agents' mail with friends' agents over WireGuard. Hidden until the VM's mailbox is set up.
//! What a peer writes is untrusted: shown as plain text, never opened, never passed to anything.

use bramble_proto::*;
use gpui_kit::component::input::Input;
use gpui_kit::*;

use crate::view::{keycap, ACCENT, AMBER, FAINT, FG, GREEN, LINE, MUTED, PANEL, STEEL};
use crate::Brambler;

/// First line only, paths shortened, capped; peers can write anything.
fn line(text: &str) -> String {
    let first = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").trim();
    let t = crate::tools::tidy(first);
    if t.chars().count() > 160 { format!("{}…", t.chars().take(160).collect::<String>()) } else { t }
}

impl Brambler {
    pub(crate) fn ask_mesh(&mut self) {
        if self.conn == crate::Conn::Online && self.mesh_t.map_or(true, |t| t.elapsed().as_secs() >= 30) {
            self.mesh_t = Some(std::time::Instant::now());
            self.send(ClientMsg::Mesh);
        }
    }

    pub(crate) fn mesh_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let m = &self.mesh;
        if !m.up && self.server_ver < 37 {
            return None;
        }
        let pick = self.mesh_peer.min(m.peers.len().saturating_sub(1));
        let actions = (self.server_ver >= 37).then(|| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(keycap("ms-invite", "Invite a friend".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                    this.send(ClientMsg::MeshInvite);
                    cx.notify();
                })))
                .child(keycap("ms-join", "Join with a code".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                    // the code a friend sent is on the clipboard: one press
                    match cx.read_from_clipboard().and_then(|c| c.text()).map(|t| t.trim().to_string()).filter(|t| t.len() >= 16 && !t.contains(char::is_whitespace)) {
                        Some(code) => {
                            this.send(ClientMsg::MeshJoin { code });
                            this.say(false, "Joining...".into());
                        }
                        None => this.say(true, "Copy the code your friend sent you, then press Join again.".into()),
                    }
                    cx.notify();
                })))
        });
        let mut col = div().flex().flex_col().gap(px(10.)).child(div().flex().items_center().gap(px(14.)).child(div().text_size(px(13.)).text_color(rgb(MUTED)).child("Friends")).children(actions));
        if m.peers.is_empty() {
            return Some(col.child(div().text_size(px(12.5)).text_color(rgb(FAINT)).child(if self.server_ver >= 37 { "Nobody yet. Invite copies a code for them; Join uses one they sent." } else { "No friends connected yet." })));
        }
        let mut peers = div().flex().flex_wrap().gap(px(8.));
        for (i, p) in m.peers.iter().enumerate() {
            let on = i == pick;
            peers = peers.child(
                div()
                    .id(ElementId::Name(format!("ms-p{i}").into()))
                    .h(px(30.))
                    .px(px(14.))
                    .flex()
                    .items_center()
                    .rounded_full()
                    .border_1()
                    .border_color(rgb(if on { ACCENT } else { LINE }))
                    .text_size(px(12.5))
                    .text_color(rgb(if on { FG } else { MUTED }))
                    .cursor_pointer()
                    .child(p.name.clone())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.mesh_peer = i;
                        cx.notify();
                    })),
            );
        }
        col = col.child(peers);
        let mut rows = div().flex().flex_col().gap(px(2.));
        for msg in m.recent.iter().take(10) {
            let who = if msg.from == "you" { format!("you → {}", msg.to) } else { msg.from.clone() };
            let mut sub = format!("{who}  ·  {}", msg.kind);
            if let Some(b) = &msg.brief {
                sub = format!("{sub}  ·  {}", line(b));
            }
            if let Some(l) = &msg.link {
                sub = format!("{sub}  ·  {}", line(l));
            }
            rows = rows.child(
                div()
                    .min_h(px(48.))
                    .px(px(12.))
                    .py(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(div().size(px(7.)).flex_none().rounded_full().bg(rgb(if msg.unread { AMBER } else if msg.from == "you" { STEEL } else { GREEN })))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().truncate().text_size(px(13.)).text_color(rgb(FG)).child(line(&msg.text)))
                            .child(div().truncate().text_size(px(11.5)).text_color(rgb(MUTED)).child(sub)),
                    ),
            );
        }
        if m.recent.is_empty() {
            rows = rows.child(div().px(px(12.)).text_size(px(12.5)).text_color(rgb(FAINT)).child("No mail yet."));
        }
        let peer = m.peers[pick].name.clone();
        Some(col.child(rows).child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(div().flex_1().min_w_0().h(px(40.)).px(px(14.)).flex().items_center().rounded(px(12.)).bg(rgb(PANEL)).border_1().border_color(rgb(LINE)).text_size(px(12.5)).child(Input::new(&self.mesh_in).appearance(false)))
                .child(keycap("ms-send", format!("send to {peer}").into(), None, true, false).on_click(cx.listener(move |this, _, window, cx| {
                    let text = this.mesh_in.read(cx).value().trim().to_string();
                    if !text.is_empty() {
                        this.send(ClientMsg::MeshSend { peer: peer.clone(), text, kind: "chat".into(), context: String::new(), task: String::new() });
                        this.mesh_in.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    cx.notify();
                }))),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::line;

    #[test]
    fn peer_text_is_one_short_line() {
        assert_eq!(line("\n  hello\nsecond"), "hello");
        assert!(line(&"x".repeat(500)).chars().count() <= 161);
    }
}
