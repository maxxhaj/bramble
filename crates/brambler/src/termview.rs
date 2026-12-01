//! Live panes: every attached session (Claude Code, agy, shells) streams at
//! once, tiled like herdr — the lead big on the left, workers beside it.
//! Keys go to the focused pane, Esc included. Each pane is sized to its own
//! rectangle, the wheel scrolls that pane's history, and borders carry status.

use bramble_proto::{AgentStatus, ClientMsg, SessionId, Style};
use gpui_kit::*;

use crate::term::{self, theme};
use crate::view::{alpha, hs, ACCENT, AMBER, DISPLAY, FAINT, LINE, MONO, MUTED, PAD, RED, STATUS, TOPBAR};
use crate::{Brambler, Conn, View};

const HEAD: f32 = 26.0;
const GAP: f32 = 1.0;

/// Tile n panes into (x, y, w, h): 1 full, 2 side by side, 3 lead left + 2
/// stacked, 4+ a grid. The first pane is the lead and gets the most room.
pub fn tile(n: usize, x: f32, y: f32, w: f32, h: f32) -> Vec<(f32, f32, f32, f32)> {
    match n {
        0 => vec![],
        1 => vec![(x, y, w, h)],
        2 => vec![(x, y, w / 2.0, h), (x + w / 2.0, y, w / 2.0, h)],
        3 => {
            let lw = w * 0.58;
            vec![(x, y, lw, h), (x + lw, y, w - lw, h / 2.0), (x + lw, y + h / 2.0, w - lw, h / 2.0)]
        }
        _ => {
            let cols = (n as f32).sqrt().ceil() as usize;
            let rows = n.div_ceil(cols);
            let (cw, ch) = (w / cols as f32, h / rows as f32);
            (0..n).map(|i| (x + (i % cols) as f32 * cw, y + (i / cols) as f32 * ch, cw, ch)).collect()
        }
    }
}

impl Brambler {
    /// Pane rectangles in window coordinates, in pane order (zoom shows one).
    pub(crate) fn pane_rects(&self) -> Vec<(SessionId, f32, f32, f32, f32)> {
        let (x, y, w, h) = (self.left_w(), TOPBAR, self.win_w - self.left_w(), self.win_h - TOPBAR - STATUS);
        let focus = match self.view {
            View::Term(id) => Some(id),
            _ => None,
        };
        if self.zoom {
            if let Some(f) = focus.filter(|f| self.panes.contains(f)) {
                return vec![(f, x, y, w, h)];
            }
        }
        self.panes.iter().zip(tile(self.panes.len(), x, y, w, h)).map(|(id, (a, b, c, d))| (*id, a, b, c, d)).collect()
    }

    /// Size every visible pane to its rectangle (the server keeps one size per session).
    pub(crate) fn fit_panes(&mut self, window: &mut Window) {
        let fid = window.text_system().resolve_font(&font(self.font.clone()));
        let cw: f32 = window.text_system().advance(fid, px(self.font_size), 'm').map(|s| s.width.into()).unwrap_or(self.font_size * 0.6);
        let lh = (self.font_size * 1.32).round();
        self.cell = (cw, lh);
        if self.conn != Conn::Online {
            return;
        }
        for (id, _, _, w, h) in self.pane_rects() {
            // pane = gap + 1px border on each side + padding
            let cols = (((w - GAP * 2.0 - 2.0 - PAD * 2.0) / cw).floor() as u16).max(20);
            let rows = (((h - GAP * 2.0 - 2.0 - HEAD - 4.0) / lh).floor() as u16).max(4);
            if self.sent_sizes.get(&id) != Some(&(cols, rows)) {
                self.sent_sizes.insert(id, (cols, rows));
                self.send(ClientMsg::Resize { session: id, cols, rows });
            }
        }
    }

    fn pane_at(&self, p: Point<Pixels>) -> Option<(SessionId, f32, f32)> {
        if !matches!(self.view, View::Term(_)) {
            return None;
        }
        let (px_, py_) = (f32::from(p.x), f32::from(p.y));
        self.pane_rects().into_iter().find(|(_, x, y, w, h)| px_ >= *x && px_ < x + w && py_ >= *y && py_ < y + h).map(|(id, x, y, _, _)| (id, x, y))
    }

    fn cell_in(&self, id: SessionId, ox: f32, oy: f32, p: Point<Pixels>) -> Option<(u16, u16)> {
        let sc = self.screens.get(&id)?;
        let col = ((f32::from(p.x) - ox - PAD) / self.cell.0).floor().clamp(0.0, sc.cols.saturating_sub(1) as f32);
        let row = ((f32::from(p.y) - oy - HEAD) / self.cell.1).floor().clamp(0.0, sc.rows.saturating_sub(1) as f32);
        Some((row as u16, col as u16))
    }

    /// SGR mouse report (what iTerm sends): b = button code, cell 0-based.
    fn report(&self, id: SessionId, b: u8, cell: (u16, u16), press: bool) {
        let data = format!("\x1b[<{};{};{}{}", b, cell.1 + 1, cell.0 + 1, if press { 'M' } else { 'm' }).into_bytes();
        self.send(ClientMsg::Input { session: id, data });
    }

    fn wants_mouse(&self, id: SessionId) -> bool {
        self.screens.get(&id).map_or(false, |s| s.mouse)
    }

    pub(crate) fn in_terminal(&self, p: Point<Pixels>) -> bool {
        self.pane_at(p).is_some()
    }

    /// Mouse down in a pane focuses it and starts a selection there.
    pub(crate) fn term_mouse_down(&mut self, ev: &MouseDownEvent) {
        self.sel = None;
        self.dragging = false;
        if let Some((id, x, y)) = self.pane_at(ev.position) {
            if self.view != View::Term(id) {
                self.view = View::Term(id);
            }
            if f32::from(ev.position.y) > y + HEAD {
                if let Some(c) = self.cell_in(id, x, y, ev.position) {
                    // the program asked for the mouse: give it the click (⇧ still selects)
                    if self.wants_mouse(id) && !ev.modifiers.shift {
                        self.report(id, 0, c, true);
                        self.mouse_down_in = Some(id);
                        return;
                    }
                    self.sel = Some((c, c));
                    self.dragging = true;
                }
            }
        }
    }

    pub(crate) fn term_mouse_move(&mut self, ev: &MouseMoveEvent) -> bool {
        if let Some(id) = self.mouse_down_in {
            if let Some((_, x, y, _, _)) = self.pane_rects().into_iter().find(|r| r.0 == id) {
                if let Some(c) = self.cell_in(id, x, y, ev.position) {
                    if self.last_motion != Some(c) {
                        self.last_motion = Some(c);
                        self.report(id, 32, c, true); // drag with the left button held
                    }
                }
            }
            return false;
        }
        if !self.dragging {
            return false;
        }
        let View::Term(id) = self.view else { return false };
        let Some((_, x, y, _, _)) = self.pane_rects().into_iter().find(|r| r.0 == id) else { return false };
        if let (Some(c), Some((a, _))) = (self.cell_in(id, x, y, ev.position), self.sel) {
            self.sel = Some((a, c));
            return true;
        }
        false
    }

    pub(crate) fn term_mouse_up(&mut self, ev: &MouseUpEvent) {
        if let Some(id) = self.mouse_down_in.take() {
            self.last_motion = None;
            if let Some((_, x, y, _, _)) = self.pane_rects().into_iter().find(|r| r.0 == id) {
                if let Some(c) = self.cell_in(id, x, y, ev.position) {
                    self.report(id, 0, c, false);
                }
            }
            return;
        }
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

    /// Wheel over a pane: its server-side history, or arrows on the alt screen.
    pub(crate) fn term_wheel(&mut self, ev: &ScrollEvent) -> bool {
        let Some((id, _, _)) = self.pane_at(ev.position) else { return false };
        let Some(sc) = self.screens.get(&id) else { return false };
        let dy = f32::from(ev.delta.pixel_delta(px(self.cell.1)).y);
        self.wheel_acc += dy / self.cell.1;
        let lines = self.wheel_acc.trunc();
        if lines == 0.0 {
            return false;
        }
        self.wheel_acc -= lines;
        if sc.mouse {
            if let Some((_, x, y, _, _)) = self.pane_rects().into_iter().find(|r| r.0 == id) {
                if let Some(c) = self.cell_in(id, x, y, ev.position) {
                    let b = if lines > 0.0 { 64 } else { 65 };
                    for _ in 0..(lines.abs() as usize).min(10) {
                        self.report(id, b, c, true);
                    }
                }
            }
        } else if sc.alt_screen {
            let key: &[u8] = if lines > 0.0 { b"\x1b[A" } else { b"\x1b[B" };
            self.send(ClientMsg::Input { session: id, data: key.repeat(lines.abs() as usize) });
        } else {
            let off = (sc.offset as f32 + lines).round().clamp(0.0, sc.history as f32) as u32;
            if off != sc.offset {
                self.send(ClientMsg::Scroll { session: id, offset: off });
            }
        }
        true
    }

    /// Detach a pane (for tmux this never kills the session).
    pub(crate) fn close_pane(&mut self, id: SessionId) {
        self.panes.retain(|p| *p != id);
        self.sent_sizes.remove(&id);
        self.send(ClientMsg::Unsubscribe { session: id });
        if self.tmux_att.values().any(|v| *v == id) {
            self.send(ClientMsg::Kill { session: id }); // kills the attach client only
            self.tmux_att.retain(|_, v| *v != id);
        }
        if self.view == View::Term(id) {
            self.zoom = false;
            match self.panes.first().copied() {
                Some(next) => self.view = View::Term(next),
                None => self.view = View::Board,
            }
        }
    }

    /// The tmux name and status behind a pane, if it is an attachment.
    fn pane_meta(&self, id: SessionId) -> (String, String, Option<AgentStatus>, bool) {
        if let Some((name, _)) = self.tmux_att.iter().find(|(_, v)| **v == id) {
            if let Some(t) = self.tmux.iter().find(|t| &t.name == name) {
                let kind = match t.agent {
                    Some(bramble_proto::AgentKind::Claude) => " · claude",
                    Some(bramble_proto::AgentKind::Agy) => " · agy",
                    None => "",
                };
                return (format!("{}{kind}", crate::side::pretty(t)), t.cwd.replace("/home/herd", "~"), Some(t.status), t.agent.is_some());
            }
            return (name.clone(), String::new(), None, false);
        }
        let s = self.sessions.iter().find(|s| s.id == id);
        (s.map_or("terminal".into(), |s| s.name.clone()), s.map_or(String::new(), |s| s.cwd.replace("/home/herd", "~")), None, false)
    }

    fn pane_body(&self, id: SessionId, focused: bool) -> Div {
        let Some(screen) = self.screens.get(&id) else {
            return div().p(px(PAD)).font_family(MONO).text_size(px(12.)).text_color(rgb(MUTED)).child(match &self.conn {
                Conn::Online => "attaching...".to_string(),
                _ => format!("waiting for {}...", self.host),
            });
        };
        let (cw, lh) = self.cell;
        let mut body = div().relative().font_family(self.font.clone()).text_size(px(self.font_size)).line_height(px(lh));
        // Exact grid: every ASCII stretch sits at its column, and every other glyph gets
        // its own fixed-width cell, so fallback glyphs (box drawing, symbols) can never
        // push a row past the pane edge.
        let row_w = screen.cols as f32 * cw;
        for row in &screen.lines {
            let mut line = div().relative().h(px(lh)).w(px(row_w)).overflow_hidden();
            let mut col: u16 = 0;
            for run in &row.runs {
                let st = run.style;
                let (mut fg, mut bg) = (term::color(st.fg, theme::FG), term::color(st.bg, theme::BG));
                if st.flags & Style::INVERSE != 0 {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if st.flags & Style::DIM != 0 {
                    fg.a = 0.6;
                }
                let has_bg = bg != rgb(theme::BG);
                let cell = |text: String, at: u16, cells: u16| {
                    let mut d = div()
                        .absolute()
                        .top_0()
                        .left(px(at as f32 * cw))
                        .w(px(cells as f32 * cw))
                        .h(px(lh))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_color(fg);
                    if has_bg {
                        d = d.bg(bg);
                    }
                    if st.flags & Style::BOLD != 0 {
                        d = d.font_weight(FontWeight::BOLD);
                    }
                    if st.flags & Style::ITALIC != 0 {
                        d = d.italic();
                    }
                    d.child(text)
                };
                if st.flags & Style::WIDE != 0 {
                    line = line.child(cell(run.text.clone(), col, 2));
                    col += 2;
                    continue;
                }
                let (mut seg, mut seg_at) = (String::new(), col);
                let mut chars = run.text.chars().peekable();
                while let Some(ch) = chars.next() {
                    if matches!(ch, '\u{2500}' | '\u{2501}') {
                        // a rule: draw it, so it has no seams between cells
                        if !seg.is_empty() {
                            let n = seg.chars().count() as u16;
                            line = line.child(cell(std::mem::take(&mut seg), seg_at, n));
                        }
                        let mut n = 1u16;
                        while chars.peek() == Some(&ch) {
                            chars.next();
                            n += 1;
                        }
                        let thick = if ch == '\u{2501}' { 2.0 } else { 1.0 };
                        let mut rule = div().absolute().top_0().left(px(col as f32 * cw)).w(px(n as f32 * cw)).h(px(lh));
                        if has_bg {
                            rule = rule.bg(bg);
                        }
                        line = line.child(rule.child(div().absolute().left_0().w_full().top(px((lh / 2.0).floor())).h(px(thick)).bg(fg)));
                        col += n;
                        continue;
                    }
                    if ch.is_ascii() {
                        if seg.is_empty() {
                            seg_at = col;
                        }
                        seg.push(ch);
                    } else {
                        if !seg.is_empty() {
                            let n = seg.chars().count() as u16;
                            line = line.child(cell(std::mem::take(&mut seg), seg_at, n));
                        }
                        line = line.child(cell(ch.to_string(), col, 1));
                    }
                    col += 1;
                }
                if !seg.is_empty() {
                    let n = seg.chars().count() as u16;
                    line = line.child(cell(seg, seg_at, n));
                }
            }
            body = body.child(line);
        }
        if focused {
            if let Some((a, b)) = self.sel {
                let (s, e) = if a <= b { (a, b) } else { (b, a) };
                for r in s.0..=e.0.min(screen.rows.saturating_sub(1)) {
                    let c0 = if r == s.0 { s.1 } else { 0 };
                    let c1 = if r == e.0 { e.1 } else { screen.cols.saturating_sub(1) };
                    body = body.child(div().absolute().left(px(c0 as f32 * cw)).top(px(r as f32 * lh)).w(px((c1 - c0 + 1) as f32 * cw)).h(px(lh)).bg(alpha(ACCENT, 0.28)));
                }
            }
        }
        if screen.cursor.visible {
            let c = if focused { alpha(ACCENT, 0.7) } else { alpha(MUTED, 0.35) };
            body = body.child(div().absolute().left(px(screen.cursor.col as f32 * cw)).top(px(screen.cursor.row as f32 * lh)).w(px(cw)).h(px(lh)).bg(c));
        }
        div().px(px(PAD)).child(body)
    }

    pub(crate) fn panes_view(&self, cx: &mut Context<Self>) -> Div {
        let focus = match self.view {
            View::Term(id) => Some(id),
            _ => None,
        };
        let (ox, oy) = (self.left_w(), TOPBAR);
        let mut root = div().flex_1().min_w_0().h_full().relative().bg(rgb(0x0a0d0b));
        for (n, (id, x, y, w, h)) in self.pane_rects().into_iter().enumerate() {
            let focused = focus == Some(id);
            let (name, cwd, status, agent) = self.pane_meta(id);
            let border = match status {
                Some(AgentStatus::NeedsYou) => hs(RED),
                Some(AgentStatus::Working) if !focused => alpha(AMBER, 0.6),
                _ if focused => hs(ACCENT),
                _ => hs(LINE),
            };
            let (dot, st) = match status {
                Some(AgentStatus::NeedsYou) => (RED, "needs you"),
                Some(AgentStatus::Working) => (AMBER, "working"),
                Some(AgentStatus::Idle) if agent => (0x7ee2a8, "idle"),
                _ => (0x5c7064, if agent { "ready" } else { "shell" }),
            };
            let size = self.screens.get(&id).map(|s| format!("{}×{}", s.cols, s.rows)).unwrap_or_default();
            let lead = n == 0 && self.panes.len() > 1 && !self.zoom;
            let header = div()
                .flex_none()
                .h(px(HEAD))
                .px(px(10.))
                .flex()
                .items_center()
                .justify_between()
                .bg(if focused { hs(0x131a15) } else { hs(0x0d110e) })
                .border_b_1()
                .border_color(rgb(LINE))
                .font_family(MONO)
                .text_size(px(11.5))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w_0()
                        .child(div().size(px(7.)).bg(rgb(dot)))
                        .child(div().truncate().font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(11.0)).text_color(rgb(if focused { 0xffffff } else { 0xc5d4ca })).child(name.to_uppercase()))
                        .children(lead.then(|| div().px(px(4.)).bg(rgb(ACCENT)).font_family(DISPLAY).font_weight(FontWeight::BOLD).text_size(px(10.0)).text_color(rgb(0x0a0d0b)).child("LEAD")))
                        .child(div().text_color(rgb(if status == Some(AgentStatus::NeedsYou) { RED } else { FAINT })).child(st))
                        .child(div().truncate().text_color(rgb(0x3f5245)).child(cwd)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .text_color(rgb(FAINT))
                        .children((n < 9).then(|| div().child(format!("cmd+{}", n + 1))))
                        .child(div().child(size))
                        .child(
                            div()
                                .id(ElementId::Name(format!("zoom{id}").into()))
                                .cursor_pointer()
                                .hover(|d| d.text_color(rgb(0xffffff)))
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.view = View::Term(id);
                                    this.zoom = !this.zoom;
                                    cx.notify();
                                }))
                                .child(crate::view::icon(if self.zoom { "minimize-2" } else { "maximize-2" }, 13., FAINT)),
                        )
                        .child(
                            div()
                                .id(ElementId::Name(format!("close{id}").into()))
                                .cursor_pointer()
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.close_pane(id);
                                    cx.notify();
                                }))
                                .child(crate::view::icon("x", 14., FAINT)),
                        ),
                );
            root = root.child(
                div()
                    .absolute()
                    .left(px(x - ox + GAP))
                    .top(px(y - oy + GAP))
                    .w(px(w - GAP * 2.0))
                    .h(px(h - GAP * 2.0))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .bg(rgb(theme::BG))
                    .border_1()
                    .border_color(border)
                    .child(header)
                    .child(div().flex_1().min_h_0().overflow_hidden().child(self.pane_body(id, focused))),
            );
            if focused && self.panes.len() > 1 {
                // HUD brackets on the focused pane
                let (l, t, r, b) = (x - ox + GAP, y - oy + GAP, x - ox + w - GAP, y - oy + h - GAP);
                let (len, th) = (14.0, 2.0);
                for (bx, by, horiz) in [(l, t, true), (l, t, false), (r - len, t, true), (r - th, t, false), (l, b - th, true), (l, b - len, false), (r - len, b - th, true), (r - th, b - len, false)] {
                    root = root.child(div().absolute().left(px(bx)).top(px(by)).w(px(if horiz { len } else { th })).h(px(if horiz { th } else { len })).bg(rgb(ACCENT)));
                }
            }
            if let Some(sc) = self.screens.get(&id).filter(|s| s.offset > 0) {
                let off = sc.offset;
                root = root.child(
                    div()
                        .id(ElementId::Name(format!("live{id}").into()))
                        .absolute()
                        .left(px(x - ox + w - 130.))
                        .top(px(y - oy + h - 34.))
                        .px(px(8.))
                        .py(px(3.))
                        .bg(rgb(0x162019))
                        .border_1()
                        .border_color(rgb(ACCENT))
                        .font_family(MONO)
                        .text_size(px(11.))
                        .text_color(rgb(0xffffff))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.send(ClientMsg::Scroll { session: id, offset: 0 });
                            cx.notify();
                        }))
                        .child(format!("down live  -{off}")),
                );
            }
        }
        if self.panes.is_empty() {
            root = root.child(div().p(px(24.)).font_family(MONO).text_size(px(12.5)).text_color(rgb(MUTED)).child("No panes. Pick a session on the left, or + shell / + claude / + agy / + team."));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::tile;

    #[test]
    fn tiling() {
        assert_eq!(tile(1, 0., 0., 100., 50.), vec![(0., 0., 100., 50.)]);
        let t3 = tile(3, 0., 0., 100., 50.);
        assert!(t3[0].2 > t3[1].2 && t3[0].3 == 50. && t3[1].3 == 25.); // lead wider, workers stacked
        let t5 = tile(5, 0., 0., 90., 60.);
        assert_eq!(t5.len(), 5);
        assert!(t5.iter().all(|r| r.0 + r.2 <= 90.01 && r.1 + r.3 <= 60.01));
    }
}
