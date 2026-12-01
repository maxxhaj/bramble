//! A real terminal on the VM, drawn as cells. Low-level control: every key
//! goes to the PTY (Esc included), the wheel scrolls the server-side history,
//! and the window decides how many columns and rows the shell gets.

use bramble_proto::{ClientMsg, SessionId, Style};
use gpui_kit::*;

use crate::term::{self, theme};
use crate::view::{PAD, STATUS, TERM_HEAD, TOPBAR};
use crate::{Brambler, Conn, View};

impl Brambler {
    /// Size follows the window: tell brambled how many cells fit, and
    /// remember the cell metrics for mouse hit-testing.
    pub(crate) fn fit_terminal(&mut self, window: &mut Window, id: SessionId) {
        let fid = window.text_system().resolve_font(&font(self.font.clone()));
        let cw: f32 = window.text_system().advance(fid, px(self.font_size), 'm').map(|s| s.width.into()).unwrap_or(self.font_size * 0.6);
        let lh = (self.font_size * 1.32).round();
        self.cell = (cw, lh);
        let vp = window.viewport_size();
        let w = f32::from(vp.width) - self.left_w() - PAD * 2.0;
        let h = f32::from(vp.height) - TOPBAR - TERM_HEAD - STATUS - PAD * 2.0;
        let (cols, rows) = (((w / cw).floor() as u16).max(20), ((h / lh).floor() as u16).max(5));
        if self.conn == Conn::Online && self.sent_size != Some((id, cols, rows)) {
            self.sent_size = Some((id, cols, rows));
            self.send(ClientMsg::Resize { session: id, cols, rows });
        }
    }

    fn cell_at(&self, p: Point<Pixels>) -> Option<(u16, u16)> {
        let View::Term(id) = self.view else { return None };
        let sc = self.screens.get(&id)?;
        let col = ((f32::from(p.x) - self.left_w() - PAD) / self.cell.0).floor().clamp(0.0, sc.cols.saturating_sub(1) as f32);
        let row = ((f32::from(p.y) - TOPBAR - TERM_HEAD - PAD) / self.cell.1).floor().clamp(0.0, sc.rows.saturating_sub(1) as f32);
        Some((row as u16, col as u16))
    }

    fn in_terminal(&self, p: Point<Pixels>) -> bool {
        matches!(self.view, View::Term(_)) && f32::from(p.x) >= self.left_w() && f32::from(p.y) >= TOPBAR + TERM_HEAD
    }

    pub(crate) fn term_mouse_down(&mut self, ev: &MouseDownEvent) {
        self.sel = None;
        self.dragging = false;
        if self.in_terminal(ev.position) {
            if let Some(c) = self.cell_at(ev.position) {
                self.sel = Some((c, c));
                self.dragging = true;
            }
        }
    }

    pub(crate) fn term_mouse_move(&mut self, ev: &MouseMoveEvent) -> bool {
        if !self.dragging {
            return false;
        }
        if let (Some(c), Some((a, _))) = (self.cell_at(ev.position), self.sel) {
            self.sel = Some((a, c));
            return true;
        }
        false
    }

    pub(crate) fn term_mouse_up(&mut self) {
        self.dragging = false;
        if self.sel.map_or(false, |(a, b)| a == b) {
            self.sel = None; // a click, not a drag
        }
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let View::Term(id) = self.view else { return None };
        let (a, b) = self.sel?;
        let t = self.screens.get(&id)?.text_between(a, b);
        (!t.is_empty()).then_some(t)
    }

    /// Wheel: scroll the server-side history, or arrows on the alt screen
    /// (vim, less), so the wheel always does what the program expects.
    pub(crate) fn term_wheel(&mut self, ev: &ScrollEvent) -> bool {
        let View::Term(id) = self.view else { return false };
        if !self.in_terminal(ev.position) {
            return false;
        }
        let Some(sc) = self.screens.get(&id) else { return false };
        let dy = f32::from(ev.delta.pixel_delta(px(self.cell.1)).y);
        self.wheel_acc += dy / self.cell.1;
        let lines = self.wheel_acc.trunc();
        if lines == 0.0 {
            return false;
        }
        self.wheel_acc -= lines;
        if sc.alt_screen {
            let key: &[u8] = if lines > 0.0 { b"\x1b[A" } else { b"\x1b[B" };
            let data = key.repeat(lines.abs() as usize);
            self.send(ClientMsg::Input { session: id, data });
        } else {
            let off = (sc.offset as f32 + lines).round().clamp(0.0, sc.history as f32) as u32;
            if off != sc.offset {
                self.send(ClientMsg::Scroll { session: id, offset: off });
            }
        }
        true
    }

    pub(crate) fn terminal_pane(&self, id: SessionId, cx: &mut Context<Self>) -> Div {
        let pane = div().flex_1().min_w_0().h_full().flex().flex_col();
        let info = self.sessions.iter().find(|s| s.id == id);
        let name = info.map_or("terminal".to_string(), |s| s.name.clone());
        let Some(screen) = self.screens.get(&id) else {
            return pane.px(px(28.)).pt(px(22.)).child(div().font_family("Menlo").text_size(px(12.)).text_color(rgb(theme::MUTED)).child(match &self.conn {
                Conn::Online => "attaching…".to_string(),
                _ => format!("waiting for {}…", self.host),
            }));
        };
        let (cw, lh) = self.cell;
        let fs = px(self.font_size);
        let mut body = div().relative().font_family(self.font.clone()).text_size(fs).line_height(px(lh));
        for row in &screen.lines {
            let mut line = div().h(px(lh)).flex().flex_row().whitespace_nowrap();
            for run in &row.runs {
                let st = run.style;
                let (mut fg, mut bg) = (term::color(st.fg, theme::FG), term::color(st.bg, theme::BG));
                if st.flags & Style::INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if st.flags & Style::DIM != 0 {
                    fg.a = 0.6;
                }
                let mut span = div().text_color(fg);
                if bg != rgb(theme::BG) {
                    span = span.bg(bg);
                }
                if st.flags & Style::BOLD != 0 {
                    span = span.font_weight(FontWeight::BOLD);
                }
                if st.flags & Style::ITALIC != 0 {
                    span = span.italic();
                }
                if st.flags & Style::WIDE != 0 {
                    span = span.w(px(cw * 2.0)).flex_none();
                }
                line = line.child(span.child(run.text.clone()));
            }
            body = body.child(line);
        }
        if let Some((a, b)) = self.sel {
            let (s, e) = if a <= b { (a, b) } else { (b, a) };
            let mut c = rgb(theme::ACCENT);
            c.a = 0.28;
            for r in s.0..=e.0.min(screen.rows.saturating_sub(1)) {
                let c0 = if r == s.0 { s.1 } else { 0 };
                let c1 = if r == e.0 { e.1 } else { screen.cols.saturating_sub(1) };
                body = body.child(div().absolute().left(px(c0 as f32 * cw)).top(px(r as f32 * lh)).w(px((c1 - c0 + 1) as f32 * cw)).h(px(lh)).bg(c));
            }
        }
        if screen.cursor.visible {
            let mut c = rgb(theme::ACCENT);
            c.a = 0.6;
            body = body.child(div().absolute().left(px(screen.cursor.col as f32 * cw)).top(px(screen.cursor.row as f32 * lh)).w(px(cw)).h(px(lh)).bg(c));
        }
        let title = if screen.title.is_empty() { name } else { screen.title.clone() };
        let cwd = info.map(|s| s.cwd.replace("/home/herd", "~")).unwrap_or_default();
        pane.child(
            div()
                .flex_none()
                .h(px(TERM_HEAD))
                .px(px(28.))
                .flex()
                .items_center()
                .justify_between()
                .border_b_1()
                .border_color(rgb(theme::LINE))
                .font_family("Menlo")
                .text_size(px(12.))
                .child(div().flex().gap(px(12.)).child(div().text_color(rgb(theme::FG)).child(title)).child(div().text_color(rgb(theme::MUTED)).child(cwd)))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .text_color(rgb(0x6d7876))
                        .children((screen.offset > 0).then(|| {
                            div()
                                .id("live")
                                .cursor_pointer()
                                .px(px(6.))
                                .border_1()
                                .border_color(rgb(theme::ACCENT))
                                .text_color(rgb(theme::FG))
                                .child(format!("↓ live  (−{})", screen.offset))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.send(ClientMsg::Scroll { session: id, offset: 0 });
                                    cx.notify();
                                }))
                        }))
                        .child(format!("{}×{}", screen.cols, screen.rows)),
                ),
        )
        .child(div().flex_1().min_h_0().p(px(PAD)).overflow_hidden().child(body))
    }
}
