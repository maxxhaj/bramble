//! "Pair phone": the server mints a one-use link (v24 PairLink); we show it
//! as a big QR with a countdown, plus the text for copying.

use std::time::{SystemTime, UNIX_EPOCH};

use bramble_proto::ClientMsg;
use gpui_kit::*;
use qrcode::{Color, QrCode};

use crate::view::{alpha, BG, FAINT, FG, LINE, MUTED, PANEL, RED, UI};
use crate::Brambler;

pub struct Pair {
    pub link: String,
    pub expires: u64, // unix seconds; 0 while waiting for the server
}

fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// "9:41" left, or None once expired.
pub fn left(expires: u64, now: u64) -> Option<String> {
    let s = expires.checked_sub(now).filter(|s| *s > 0)?;
    Some(format!("{}:{:02}", s / 60, s % 60))
}

impl Brambler {
    pub(crate) fn open_pair(&mut self) {
        self.pair = Some(Pair { link: String::new(), expires: 0 });
        self.send(ClientMsg::PairLink);
    }

    pub(crate) fn on_pair_link(&mut self, link: String, expires: u64) {
        if self.pair.is_some() {
            self.pair = Some(Pair { link, expires });
        }
    }

    pub(crate) fn pair_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let p = self.pair.as_ref()?;
        let code = (!p.link.is_empty()).then(|| QrCode::new(p.link.as_bytes()).ok()).flatten();
        let status = match (&code, left(p.expires, now())) {
            (None, _) if p.link.is_empty() => "asking the server...".to_string(),
            (None, _) => "link too long for a QR".to_string(),
            (_, Some(t)) => format!("valid for {t}, one use"),
            (_, None) => "expired. close and open again for a new one".to_string(),
        };
        let live = code.is_some() && left(p.expires, now()).is_some();
        let qr = code.map(|c| {
            let (w, cells) = (c.width(), c.to_colors());
            let size = 280.0;
            let quiet = 3; // modules of white border, so phone cameras lock on
            let unit = size / (w + 2 * quiet) as f32;
            canvas(
                |_, _, _| {},
                move |b, _, window, _| {
                    window.paint_quad(fill(b, rgb(0xffffff)));
                    for (i, c) in cells.iter().enumerate() {
                        if *c == Color::Dark {
                            let (x, y) = ((i % w + quiet) as f32 * unit, (i / w + quiet) as f32 * unit);
                            let at = Bounds::new(b.origin + point(px(x), px(y)), size_xy(unit + 0.4));
                            window.paint_quad(fill(at, rgb(0x070707)));
                        }
                    }
                },
            )
            .size(px(size))
            .opacity(if live { 1.0 } else { 0.15 })
        });
        Some(
            div()
                .id("pair")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.82))
                .font_family(UI)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.pair = None;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("pair-card")
                        .p(px(24.))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(14.))
                        .rounded(px(12.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(15.)).text_color(rgb(FG)).child("Pair a phone"))
                        .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child("Open Bramble on the phone and scan this."))
                        .children(qr)
                        .child(div().text_size(px(12.)).text_color(rgb(if live || p.link.is_empty() { MUTED } else { RED })).child(status))
                        .child(div().max_w(px(280.)).text_size(px(10.)).text_color(rgb(FAINT)).child(p.link.clone()))
                        .child(
                            div()
                                .id("pair-copy")
                                .px(px(12.))
                                .py(px(6.))
                                .border_1()
                                .border_color(rgb(LINE))
                                .rounded(px(5.))
                                .text_size(px(12.))
                                .text_color(rgb(FG))
                                .cursor_pointer()
                                .hover(|d| d.border_color(rgb(crate::view::ACCENT)))
                                .child("copy link")
                                .on_click({
                                    let link = p.link.clone();
                                    cx.listener(move |this, _, _, cx| {
                                        cx.stop_propagation();
                                        cx.write_to_clipboard(ClipboardItem::new_string(link.clone()));
                                        this.say(false, "pairing link copied".into());
                                        cx.notify();
                                    })
                                }),
                        )
                        .child(div().text_size(px(10.5)).text_color(rgb(FAINT)).child("esc to close")),
                ),
        )
    }
}

fn size_xy(v: f32) -> Size<Pixels> {
    size(px(v), px(v))
}

#[cfg(test)]
mod tests {
    #[test]
    fn countdown() {
        assert_eq!(super::left(700, 100).as_deref(), Some("10:00"));
        assert_eq!(super::left(100, 100), None);
        assert_eq!(super::left(90, 100), None);
    }
}
