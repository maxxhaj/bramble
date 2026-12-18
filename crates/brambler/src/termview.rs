//! Live panes: Claude Code, agy and shells, tiled. Rows are painted on the GPU.
//! Selection, copy, links and clicks behave like a native app; scrolling a pane
//! opens its history as a native list (smooth, momentum and all) unless the
//! program draws full screen, in which case the wheel goes to the program.

use std::rc::Rc;
use std::time::Instant;

use bramble_proto::{AgentStatus, ClientMsg, Row, Run, SessionId, Style};
use gpui_kit::*;

use crate::term::theme;
use crate::termrender::{self, Painter};
use crate::view::{STEEL, alpha, hs, icon, ACCENT, AMBER, BG, FAINT, FG, GREEN, LINE, MUTED, PANEL, RED, TOPBAR, UI};
use crate::{Brambler, Conn, View};

const HEAD: f32 = 26.0;
const PADX: f32 = 8.0;
const PADY: f32 = 3.0;
const MARK: &str = "@@br@@";

/// A (row, column) in a pane's buffer: the live screen, or its history list.
pub type Cell = (usize, u16);

#[derive(Default)]
pub struct PaneState {
    /// Is the program inside tmux drawing full screen? (None until asked.)
    alt: Option<bool>,
    /// tmux status-bar rows hidden at the top and bottom of the pane.
    skip: (u16, u16),
    pub hist: Option<Rc<Vec<Row>>>,
    hist_scroll: UniformListScrollHandle,
    waiting_history: bool,
    /// the answer in flight is a background prefetch, not a scroll the user asked for
    prefetch: bool,
    /// scrollback fetched ahead of time, so the first wheel flick opens at once
    cache: Option<(Rc<Vec<Row>>, Instant)>,
    asked: Option<Instant>,
}

#[derive(Clone)]
pub enum Ask {
    Info(SessionId),
    History(SessionId),
    /// A command typed on Home; its output streams into the console there.
    Run,
    /// The launcher preparing a folder (new project or worktree).
    Launch,
    /// `git worktree list` for the launcher, for this repo.
    Worktrees(String),
    /// A create/rename/remove from the workspace list, and what to say when done.
    Acted(String),
    /// Making the folder for a pasted image; the image waits in `paste_wait`.
    PasteDir,
    /// Making the folder for dropped files; they wait in `drop_wait`.
    DropDir,
    /// The plain text of an agent's pane, for the chat view.
    Chat(String),
    /// Making a new project folder (name), then a session in it.
    NewProject(String),
}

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

/// Single-quote for the remote shell.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

impl Brambler {
    // ───────────────────────── geometry ─────────────────────────

    /// Pane rectangles in window coordinates, in pane order (zoom shows one).
    pub(crate) fn pane_rects(&self) -> Vec<(SessionId, f32, f32, f32, f32)> {
        let (x, y, w, h) = (crate::radial::RAIL + self.side_w(), TOPBAR, self.win_w - self.side_w() - self.team_w(), self.win_h - TOPBAR);
        // an agent on its own gets the session page: room for a title, the moment card and the scrubber
        if self.session_page().is_some() && self.chat_mode {
            return vec![];
        }
        if let Some((id, _)) = self.session_page() {
            let right = if self.has_moment_panel() { crate::moment::PANEL_W + crate::moment::PAD } else { 0.0 };
            let (pad, top, bottom) = (crate::moment::PAD, crate::moment::TITLE_H, crate::moment::SCRUB_H);
            return vec![(id, x + pad, y + top, w - pad * 2.0 - right + if right > 0.0 { crate::moment::PAD } else { 0.0 }, h - top - bottom - 14.0)];
        }
        if self.zoom {
            if let View::Term(f) = self.view {
                if self.panes.contains(&f) {
                    return vec![(f, x, y, w, h)];
                }
            }
        }
        self.panes.iter().zip(tile(self.panes.len(), x, y, w, h)).map(|(id, (a, b, c, d))| (*id, a, b, c, d)).collect()
    }

    /// Top-left of a pane's first visible cell.
    fn origin(&self, id: SessionId) -> Option<(f32, f32)> {
        self.pane_rects().into_iter().find(|r| r.0 == id).map(|(_, x, y, _, _)| (x + 1.0 + PADX, y + 1.0 + HEAD + PADY))
    }

    fn skip(&self, id: SessionId) -> (u16, u16) {
        self.pstate.get(&id).map_or((0, 0), |p| p.skip)
    }

    /// Size every visible pane to its rectangle (hidden status rows are extra).
    pub(crate) fn fit_panes(&mut self, window: &mut Window) {
        let fid = window.text_system().resolve_font(&font(self.font.clone()));
        let cw: f32 = window.text_system().advance(fid, px(self.font_size), 'm').map(|s| s.width.into()).unwrap_or(self.font_size * 0.6);
        let lh = (self.font_size * 1.38).round();
        self.cell = (cw, lh);
        if self.conn != Conn::Online {
            return;
        }
        for (id, _, _, w, h) in self.pane_rects() {
            // another device (the phone) can hold a terminal's size; the pane you are looking at takes it back, once per focus
            if self.view == View::Term(id) && self.taken != Some(id) && self.size_owner.get(&id).map_or(false, |(you, _)| !*you) {
                self.taken = Some(id);
                self.send(ClientMsg::TakeSize { session: id });
                self.sent_sizes.remove(&id);
            }
            let (top, bot) = self.skip(id);
            let cols = (((w - 2.0 - PADX * 2.0) / cw).floor() as u16).max(20);
            let rows = (((h - 2.0 - HEAD - PADY * 2.0) / lh).floor() as u16).max(4) + top + bot;
            if self.sent_sizes.get(&id) != Some(&(cols, rows)) {
                self.sent_sizes.insert(id, (cols, rows));
                self.send(ClientMsg::Resize { session: id, cols, rows });
            }
        }
    }

    /// The rows the pointer selects in: history when open, else the live screen.
    fn buffer(&self, id: SessionId) -> Option<&[Row]> {
        match self.pstate.get(&id).and_then(|p| p.hist.as_ref()) {
            Some(h) => Some(h.as_slice()),
            None => self.screens.get(&id).map(|s| s.lines.as_slice()),
        }
    }

    fn cell_at(&self, id: SessionId, p: Point<Pixels>) -> Option<Cell> {
        let (ox, oy) = self.origin(id)?;
        let (cw, lh) = self.cell;
        let cols = self.screens.get(&id)?.cols;
        let n = self.buffer(id)?.len();
        let col = ((f32::from(p.x) - ox) / cw).floor().clamp(0.0, cols.saturating_sub(1) as f32) as u16;
        let row = match self.pstate.get(&id).filter(|s| s.hist.is_some()) {
            // history scrolls by pixels: the offset is negative as you go down
            Some(s) => (f32::from(p.y) - (oy - PADY) - f32::from(s.hist_scroll.0.borrow().base_handle.offset().y)) / lh,
            None => (f32::from(p.y) - oy) / lh + self.skip(id).0 as f32,
        };
        Some((row.floor().clamp(0.0, n.saturating_sub(1) as f32) as usize, col))
    }

    // ───────────────────────── tmux questions ─────────────────────────

    /// cmd-click on `file:line` in a pane: open it, relative to that session's folder.
    fn open_ref(&mut self, id: SessionId, path: String, line: u32) {
        let abs = if path.starts_with('/') || path.starts_with('~') {
            path
        } else {
            let cwd = self.tmux_name(id).and_then(|n| self.tmux.iter().find(|t| t.name == n)).map(|t| t.cwd.clone()).unwrap_or_default();
            let rel = path.trim_start_matches("./");
            format!("{}/{}", cwd.trim_end_matches('/'), rel)
        };
        self.sys.goto = Some((abs.clone(), line));
        self.show_file(abs);
    }

    pub(crate) fn tmux_name(&self, id: SessionId) -> Option<String> {
        self.tmux_att.iter().find(|(_, v)| **v == id).map(|(n, _)| n.clone())
    }

    pub(crate) fn ask_pane_text(&mut self, name: String) {
        let t = quote(&format!("={name}:"));
        self.ask_vm(Ask::Chat(name), format!("tmux capture-pane -p -J -t {t} -S -2500"));
    }

    fn ask_vm(&mut self, ask: Ask, script: String) {
        self.next_exec += 1;
        let id = self.next_exec;
        self.execs.insert(id, (ask, Vec::new()));
        self.send(ClientMsg::Exec { id, cwd: "/".into(), cmd: format!("echo {MARK}; {script}"), timeout_s: 10 });
    }

    pub(crate) fn query_info(&mut self, id: SessionId) {
        let Some(name) = self.tmux_name(id) else { return };
        self.pstate.entry(id).or_default().asked = Some(Instant::now());
        let t = quote(&format!("={name}:"));
        self.ask_vm(Ask::Info(id), format!("tmux display -p -t {t} '#{{alternate_on}} #{{status}} #{{status-position}}'"));
    }

    fn query_history(&mut self, id: SessionId) {
        self.fetch_history(id, false);
    }

    /// Keeps the focused pane's scrollback warm (called from the ticker): a scroll then never waits on the network.
    pub(crate) fn prefetch_history(&mut self) {
        let View::Term(id) = self.view else { return };
        let stale = self.pstate.get(&id).map_or(true, |p| p.hist.is_none() && p.cache.as_ref().map_or(true, |(_, t)| t.elapsed().as_secs() >= 20));
        if stale && self.conn == Conn::Online {
            self.fetch_history(id, true);
        }
    }

    fn fetch_history(&mut self, id: SessionId, prefetch: bool) {
        let Some(name) = self.tmux_name(id) else { return };
        let p = self.pstate.entry(id).or_default();
        if p.waiting_history {
            return;
        }
        p.waiting_history = true;
        p.prefetch = prefetch;
        let t = quote(&format!("={name}:"));
        self.ask_vm(Ask::History(id), format!("tmux display -p -t {t} '#{{alternate_on}}'; tmux capture-pane -p -e -t {t} -S -5000"));
    }

    pub(crate) fn exec_out(&mut self, id: u32, data: Vec<u8>, stderr: bool) {
        match self.execs.get_mut(&id) {
            Some((Ask::Run, buf)) => {
                buf.extend(data);
                if buf.len() > 64 << 10 {
                    buf.drain(..buf.len() - (48 << 10));
                }
                self.run_out = termrender::parse_ansi(&String::from_utf8_lossy(buf));
            }
            Some((Ask::Launch | Ask::Acted(_) | Ask::NewProject(_), buf)) => buf.extend(data),
            Some((_, buf)) if !stderr => buf.extend(data),
            _ => {}
        }
    }

    /// ⌘V with a picture on the clipboard: the agent runs on the VM and cannot see our clipboard, so the
    /// picture goes to a file there and the file's path is typed into the session (agents attach image paths).
    pub(crate) fn paste_image(&mut self, session: SessionId, img: &gpui_kit::Image) {
        const MAX: usize = 12 << 20;
        if img.bytes.len() > MAX {
            self.say(true, format!("that image is {} MB; the limit for pasting is 12 MB", img.bytes.len() >> 20));
            return;
        }
        let ext = match img.format {
            gpui_kit::ImageFormat::Png => "png",
            gpui_kit::ImageFormat::Jpeg => "jpg",
            gpui_kit::ImageFormat::Webp => "webp",
            gpui_kit::ImageFormat::Gif => "gif",
            _ => "png",
        };
        self.say(false, "sending the image to the VM...".into());
        // old pastes are tidied after a week
        self.ask_vm(Ask::PasteDir, "mkdir -p \"$HOME/.cache/bramble/paste\" && find \"$HOME/.cache/bramble/paste\" -type f -mtime +7 -delete; printf '%s' \"$HOME\"".into());
        let exec = self.next_exec;
        self.paste_wait.insert(exec, (session, img.bytes.clone(), ext.to_string()));
    }

    /// Files or folders dropped on a pane (or pasted from Finder): sent to the VM, then their paths are typed
    /// into the session, which is what attaching a file in Claude Code does. Folders go up as a zip.
    pub(crate) fn drop_into(&mut self, session: SessionId, paths: &[std::path::PathBuf]) {
        let paths: Vec<_> = paths.iter().filter(|p| p.exists()).cloned().collect();
        if paths.is_empty() {
            return;
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        self.say(false, format!("sending {} item{} to the VM...", paths.len(), if paths.len() == 1 { "" } else { "s" }));
        self.ask_vm(Ask::DropDir, format!("mkdir -p \"$HOME/.cache/bramble/drop/{stamp}\" && printf '%s' \"$HOME\""));
        let exec = self.next_exec;
        self.drop_wait.insert(exec, (session, paths, stamp));
    }

    fn finish_drop(&mut self, exec: u32, home: &str) {
        let Some((session, paths, stamp)) = self.drop_wait.remove(&exec) else { return };
        if home.is_empty() {
            self.say(true, "could not prepare the drop folder on the VM".into());
            return;
        }
        for p in paths {
            let Some(name) = p.file_name().and_then(|n| n.to_str()).map(String::from) else { continue };
            let (local, name) = if p.is_dir() {
                // a folder travels as one zip (macOS ditto keeps the folder name inside)
                let zip = std::env::temp_dir().join(format!("bramble-drop-{stamp}-{name}.zip"));
                let ok = std::process::Command::new("/usr/bin/ditto").args(["-c", "-k", "--keepParent"]).arg(&p).arg(&zip).status().map_or(false, |s| s.success());
                if !ok {
                    self.say(true, format!("{name}: could not zip the folder"));
                    continue;
                }
                (zip, format!("{name}.zip"))
            } else {
                (p.clone(), name)
            };
            let size = std::fs::metadata(&local).map_or(0, |m| m.len());
            match std::fs::File::open(&local) {
                Err(e) => self.say(true, format!("{name}: {e}")),
                Ok(file) => {
                    let remote = format!("{home}/.cache/bramble/drop/{stamp}/{name}");
                    self.queue_upload(crate::apps::Transfer::up(remote, local, file, size, Some(session)));
                }
            }
        }
    }

    fn finish_paste(&mut self, exec: u32, home: &str) {
        let Some((session, bytes, ext)) = self.paste_wait.remove(&exec) else { return };
        if home.is_empty() {
            self.say(true, "could not prepare the paste folder on the VM".into());
            return;
        }
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let path = format!("{home}/.cache/bramble/paste/image-{stamp}.{ext}");
        self.send(ClientMsg::WriteFile { path: path.clone(), data: bytes, expect_mtime: None });
        // typed as a bracketed paste, so the agent treats it like a dropped file
        let mut data = b"\x1b[200~".to_vec();
        data.extend_from_slice(path.as_bytes());
        data.extend_from_slice(b"\x1b[201~ ");
        self.send(ClientMsg::Input { session, data });
        self.say(false, "image pasted".into());
    }

    pub(crate) fn exec_done(&mut self, id: u32) {
        let Some((ask, buf)) = self.execs.remove(&id) else { return };
        let text = String::from_utf8_lossy(&buf);
        let body = text.split_once(&format!("{MARK}\n")).map(|x| x.1);
        match ask {
            Ask::Run => self.running = None,
            Ask::Launch => self.on_prepared(&text),
            Ask::Worktrees(repo) => self.on_worktrees(repo, &text),
            Ask::Acted(what) => self.on_acted(what, &text),
            Ask::NewProject(name) => self.on_project_made(name, &text),
            Ask::PasteDir => self.finish_paste(id, body.unwrap_or("").trim()),
            Ask::DropDir => self.finish_drop(id, body.unwrap_or("").trim()),
            Ask::Chat(name) => {
                if let Some(c) = self.chats.get_mut(&name) {
                    c.inflight = false;
                }
                if let Some(b) = body {
                    self.on_chat_text(name, b);
                }
            }
            Ask::Info(pane) => {
                let Some(body) = body else { return };
                let mut f = body.split_whitespace();
                let alt = f.next() == Some("1");
                let rows = match f.next() {
                    Some("on") => 1,
                    Some(n) => n.parse().unwrap_or(0),
                    None => 0,
                };
                let top = f.next() == Some("top");
                let p = self.pstate.entry(pane).or_default();
                p.alt = Some(alt);
                p.skip = if top { (rows, 0) } else { (0, rows) };
            }
            Ask::History(pane) => {
                let visible = self.screens.get(&pane).map_or(0, |s| s.rows as usize);
                let p = self.pstate.entry(pane).or_default();
                p.waiting_history = false;
                let Some((alt, rest)) = body.and_then(|b| b.split_once('\n')) else { return };
                p.alt = Some(alt.trim() == "1");
                let rows = termrender::parse_ansi(rest);
                if p.alt == Some(false) && rows.len() + 2 > visible {
                    let rows = Rc::new(rows);
                    p.cache = Some((rows.clone(), Instant::now()));
                    if !std::mem::take(&mut p.prefetch) {
                        p.hist = Some(rows);
                        p.hist_scroll = UniformListScrollHandle::new();
                        p.hist_scroll.scroll_to_bottom();
                        if self.view == View::Term(pane) {
                            self.sel = None;
                        }
                    }
                }
                p.prefetch = false;
            }
        }
    }

    /// Back to the live screen.
    pub(crate) fn leave_history(&mut self, id: SessionId) {
        if let Some(p) = self.pstate.get_mut(&id) {
            if p.hist.take().is_some() {
                self.sel = None;
            }
        }
    }

    // ───────────────────────── mouse ─────────────────────────

    /// SGR mouse report (what iTerm sends): b = button code, cell 0-based.
    fn report(&self, id: SessionId, b: u8, cell: Cell, press: bool) {
        let data = format!("\x1b[<{};{};{}{}", b, cell.1 + 1, cell.0 + 1, if press { 'M' } else { 'm' }).into_bytes();
        self.send(ClientMsg::Input { session: id, data });
    }

    fn wants_mouse(&self, id: SessionId) -> bool {
        self.screens.get(&id).map_or(false, |s| s.mouse)
    }

    fn pane_down(&mut self, id: SessionId, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.view != View::Term(id) {
            self.view = View::Term(id);
            self.sel = None;
        }
        window.focus(&self.focus, cx);
        cx.notify();
        // a click is you saying "this is the screen I am using": take the size if another device holds it
        if self.size_owner.get(&id).map_or(false, |(you, _)| !*you) {
            self.send(ClientMsg::TakeSize { session: id });
            self.sent_sizes.remove(&id);
        }
        let Some(c) = self.cell_at(id, ev.position) else { return };
        // alt-drag hands the whole gesture to the program
        if ev.modifiers.alt && self.wants_mouse(id) {
            self.report(id, 0, c, true);
            self.mouse_down_in = Some(id);
            return;
        }
        let Some(row) = self.buffer(id).and_then(|b| b.get(c.0)).cloned() else { return };
        if ev.modifiers.platform {
            if let Some(url) = termrender::url_at(&row, c.1) {
                // a loopback link is a port on the VM: show it in the preview, through the tunnel
                match crate::apps::loopback_target(&url).filter(|_| !self.demo) {
                    Some((port, path)) => self.preview_port(port, path, cx),
                    None => cx.open_url(&url),
                }
            } else if let Some((path, line)) = termrender::file_at(&row, c.1) {
                self.open_ref(id, path, line);
            }
            return;
        }
        match ev.click_count {
            2 => self.sel = termrender::word_at(&row, c.1).map(|(a, b)| ((c.0, a), (c.0, b))),
            3 => self.sel = Some(((c.0, 0), (c.0, u16::MAX - 1))),
            _ if ev.modifiers.shift && self.sel.is_some() => self.sel = self.sel.map(|(a, _)| (a, c)),
            _ => {
                self.sel = None;
                self.press = Some((id, c));
            }
        }
    }

    pub(crate) fn term_mouse_move(&mut self, ev: &MouseMoveEvent) -> bool {
        if let Some(id) = self.mouse_down_in {
            if let Some(c) = self.cell_at(id, ev.position) {
                if self.last_motion != Some(c) {
                    self.last_motion = Some(c);
                    self.report(id, 32, c, true);
                }
            }
            return false;
        }
        let Some((id, anchor)) = self.press else { return false };
        if ev.pressed_button != Some(MouseButton::Left) {
            self.press = None;
            return false;
        }
        // dragging past the top or bottom of history scrolls it
        if let Some(p) = self.pstate.get(&id).filter(|p| p.hist.is_some()) {
            if let Some((_, _, y, _, h)) = self.pane_rects().into_iter().find(|r| r.0 == id) {
                let py = f32::from(ev.position.y);
                let step = if py < y + HEAD + 8.0 { 24.0 } else if py > y + h - 8.0 { -24.0 } else { 0.0 };
                if step != 0.0 {
                    let handle = p.hist_scroll.0.borrow().base_handle.clone();
                    let (off, max) = (handle.offset(), handle.max_offset());
                    handle.set_offset(point(off.x, (off.y + px(step)).clamp(-max.y, px(0.))));
                }
            }
        }
        match self.cell_at(id, ev.position) {
            Some(c) if c != anchor || self.sel.is_some() => {
                self.sel = Some((anchor, c));
                true
            }
            _ => false,
        }
    }

    pub(crate) fn term_mouse_up(&mut self, ev: &MouseUpEvent) {
        if let Some(id) = self.mouse_down_in.take() {
            self.last_motion = None;
            if let Some(c) = self.cell_at(id, ev.position) {
                self.report(id, 0, c, false);
            }
            return;
        }
        // a click that never became a selection goes to the program
        if let Some((id, c)) = self.press.take() {
            let live = self.pstate.get(&id).map_or(true, |p| p.hist.is_none());
            if self.sel.is_none() && live && self.wants_mouse(id) {
                self.report(id, 0, c, true);
                self.report(id, 0, c, false);
            }
        }
    }

    pub(crate) fn selected_text(&self) -> Option<String> {
        let View::Term(id) = self.view else { return None };
        let (a, b) = self.sel?;
        let t = termrender::text_between(self.buffer(id)?, a, b);
        (!t.is_empty()).then_some(t)
    }

    fn pane_wheel(&mut self, id: SessionId, ev: &ScrollEvent, cx: &mut Context<Self>) {
        let lh = self.cell.1.max(1.0);
        let dy = f32::from(ev.delta.pixel_delta(px(lh)).y);
        // history is a native list: it scrolls itself; we only close it at the bottom
        if let Some(p) = self.pstate.get(&id).filter(|p| p.hist.is_some()) {
            let handle = p.hist_scroll.0.borrow().base_handle.clone();
            if dy < -1.0 && -handle.offset().y >= handle.max_offset().y - px(2.) {
                self.leave_history(id);
            }
            cx.notify();
            return;
        }
        let tmux = self.tmux_name(id).is_some();
        let (alt, stale) = self.pstate.get(&id).map_or((None, true), |p| (p.alt, p.asked.map_or(true, |t| t.elapsed().as_secs() >= 3)));
        if tmux && stale {
            self.query_info(id);
        }
        if tmux && alt != Some(true) {
            if dy > 0.5 {
                // the warm copy opens at once; only a cold pane waits on the VM
                let warm = self.pstate.get(&id).and_then(|p| p.cache.as_ref().map(|(r, _)| r.clone()));
                match warm {
                    Some(rows) => {
                        let p = self.pstate.entry(id).or_default();
                        p.hist = Some(rows);
                        p.hist_scroll = UniformListScrollHandle::new();
                        p.hist_scroll.scroll_to_bottom();
                        self.sel = None;
                    }
                    None => self.query_history(id),
                }
                cx.notify();
            }
            return;
        }
        // whole lines from here: the program (or the server's scrollback) draws them
        self.wheel_acc += dy / lh;
        let lines = self.wheel_acc.trunc();
        if lines == 0.0 {
            return;
        }
        self.wheel_acc -= lines;
        let Some(sc) = self.screens.get(&id) else { return };
        let up = lines > 0.0;
        if sc.mouse {
            let cell = self.cell_at(id, ev.position).unwrap_or((0, 0));
            for _ in 0..(lines.abs() as usize).min(6) {
                self.report(id, if up { 64 } else { 65 }, cell, true);
            }
        } else if sc.alt_screen {
            let key: &[u8] = if up { b"\x1b[A" } else { b"\x1b[B" };
            self.send(ClientMsg::Input { session: id, data: key.repeat((lines.abs() as usize).min(6)) });
        } else {
            let off = (sc.offset as f32 + lines).round().clamp(0.0, sc.history as f32) as u32;
            if off != sc.offset {
                self.send(ClientMsg::Scroll { session: id, offset: off });
            }
        }
    }

    // ───────────────────────── panes ─────────────────────────

    /// Detach a pane (for tmux this never kills the session).
    pub(crate) fn close_pane(&mut self, id: SessionId) {
        self.panes.retain(|p| *p != id);
        self.sent_sizes.remove(&id);
        self.pstate.remove(&id);
        self.send(ClientMsg::Unsubscribe { session: id });
        if self.tmux_att.values().any(|v| *v == id) {
            self.send(ClientMsg::Kill { session: id }); // kills the attach client only
            self.tmux_att.retain(|_, v| *v != id);
        }
        if self.view == View::Term(id) {
            self.zoom = false;
            self.view = self.panes.first().map_or(View::Live, |p| View::Term(*p));
        }
    }

    /// The name, status and agent flag behind a pane.
    pub(crate) fn pane_meta(&self, id: SessionId) -> (String, Option<AgentStatus>, bool) {
        if let Some(name) = self.tmux_name(id) {
            if let Some(t) = self.tmux.iter().find(|t| t.name == name) {
                let kind = match t.agent {
                    Some(bramble_proto::AgentKind::Claude) => "  claude",
                    Some(bramble_proto::AgentKind::Agy) => "  agy",
                    None => "",
                };
                return (format!("{}{kind}", crate::side::pretty(t)), Some(t.status), t.agent.is_some());
            }
            return (name, None, false);
        }
        (self.sessions.iter().find(|s| s.id == id).map_or("terminal".into(), |s| s.name.clone()), None, false)
    }

    fn painter(&self) -> Painter {
        let mut face = font(self.font.clone());
        face.features = FontFeatures::disable_ligatures();
        Painter { font: face, size: self.font_size, cw: self.cell.0, lh: self.cell.1 }
    }

    fn pane_body(&self, id: SessionId, focused: bool) -> AnyElement {
        let Some(screen) = self.screens.get(&id) else {
            return div().px(px(PADX)).py(px(8.)).text_size(px(12.)).text_color(rgb(FAINT)).child(if self.conn == Conn::Online { "attaching..." } else { "waiting for the VM..." }).into_any_element();
        };
        let painter = self.painter();
        let sel = if focused { self.sel } else { None };
        let cols = screen.cols;
        if let Some((p, hist)) = self.pstate.get(&id).and_then(|p| p.hist.clone().map(|h| (p, h))) {
            let rows = hist.clone();
            let (cw, lh) = self.cell;
            return uniform_list(ElementId::Name(format!("hist{id}").into()), hist.len(), move |range, _, _| {
                range
                    .map(|i| {
                        let (rows, painter) = (rows.clone(), painter.clone());
                        canvas(|_, _, _| {}, move |b, _, window, cx| painter.row(&rows[i], b.origin + point(px(PADX), px(0.)), termrender::sel_on_row(sel, i, cols), window, cx))
                            .h(px(lh))
                            .w(px(cols as f32 * cw + PADX))
                    })
                    .collect()
            })
            .track_scroll(&p.hist_scroll)
            .size_full()
            .into_any_element();
        }
        let (top, bot) = self.skip(id);
        let keep = screen.lines.len().saturating_sub((top + bot) as usize);
        // when the VM keeps the session bigger than the pane (another client is attached), show the bottom: that is where the prompt is
        let fit = self.pane_rects().into_iter().find(|r| r.0 == id).map(|r| (((r.4 - 2.0 - HEAD - PADY * 2.0) / self.cell.1).floor() as usize).max(4));
        let extra = fit.map_or(0, |f| keep.saturating_sub(f));
        let lines: Vec<(usize, Row)> = screen.lines.iter().cloned().enumerate().skip(top as usize + extra).take(keep - extra).collect();
        let cursor = screen.cursor.visible.then(|| (screen.cursor.row, screen.cursor.col));
        let guess = screen.pred.view(Instant::now());
        canvas(
            |_, _, _| {},
            move |b, _, window, cx| {
                let (ox, oy) = (b.origin.x + px(PADX), b.origin.y + px(PADY));
                for (n, (i, row)) in lines.iter().enumerate() {
                    let y = oy + px(n as f32 * painter.lh);
                    painter.row(row, point(ox, y), termrender::sel_on_row(sel, *i, cols), window, cx);
                    if let Some((_, c, text)) = guess.as_ref().filter(|(r, _, _)| *r as usize == *i) {
                        let g = Row { runs: vec![Run { text: text.clone(), style: Style { flags: Style::UNDERLINE | Style::DIM, ..Default::default() } }] };
                        painter.row(&g, point(ox + px(*c as f32 * painter.cw), y), None, window, cx);
                    }
                    if let Some((_, c)) = cursor.filter(|(r, _)| *r as usize == *i) {
                        let at = Bounds::new(point(ox + px(c as f32 * painter.cw), y), size(px(painter.cw), px(painter.lh)));
                        if focused {
                            window.paint_quad(fill(at, alpha(theme::ACCENT, 0.55)));
                        } else {
                            window.paint_quad(outline(at, alpha(theme::MUTED, 0.5), BorderStyle::Solid));
                        }
                    }
                }
            },
        )
        .size_full()
        .into_any_element()
    }

    /// Live with nothing attached: choose what to watch.
    fn live_picker(&self, cx: &mut Context<Self>) -> Div {
        let mut grid = div().flex().flex_wrap().justify_center().gap(px(10.)).max_w(px(760.));
        for (i, t) in self.tmux.iter().enumerate() {
            let (c, st) = match t.status {
                AgentStatus::NeedsYou => (RED, "needs you"),
                AgentStatus::Working => (AMBER, "working"),
                _ if t.agent.is_some() => (GREEN, "idle"),
                _ => (FAINT, "shell"),
            };
            let name = t.name.clone();
            grid = grid.child(
                div()
                    .id(ElementId::Name(format!("pick{i}").into()))
                    .w(px(240.))
                    .p(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .rounded(px(10.))
                    .bg(alpha(PANEL, 0.92))
                    .border_1()
                    .border_color(rgb(LINE))
                    .cursor_pointer()
                    .hover(|d| d.border_color(rgb(ACCENT)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_tmux(&name);
                        cx.notify();
                    }))
                    .child(div().truncate().text_size(px(12.5)).text_color(rgb(FG)).child(crate::side::pretty(t)))
                    .child(div().flex().items_center().gap(px(6.)).text_size(px(10.5)).text_color(rgb(c)).child(div().size(px(6.)).rounded_full().bg(rgb(c))).child(st))
                    .child(div().truncate().text_size(px(10.)).text_color(rgb(FAINT)).child(t.cwd.replace("/home/herd", "~"))),
            );
        }
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(16.))
            .child(div().text_size(px(15.)).text_color(rgb(FG)).child("Live: your sessions, side by side"))
            .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(if self.tmux.is_empty() { "nothing is running on the VM yet. start one from the dock." } else { "click one or several to watch them here" }))
            .child(grid)
    }

    pub(crate) fn panes_view(&self, cx: &mut Context<Self>) -> Div {
        let focus = match self.view {
            View::Term(id) => Some(id),
            _ => None,
        };
        let oy = TOPBAR;
        let mut root = div().size_full().relative().font_family(UI);
        let session_page = self.session_page().is_some();
        for (id, x, y, w, h) in self.pane_rects() {
            let focused = focus == Some(id);
            let (name, status, agent) = self.pane_meta(id);
            let (dot, st) = match status {
                Some(AgentStatus::NeedsYou) => (RED, "needs you"),
                Some(AgentStatus::Working) => (AMBER, "working"),
                _ if agent => (GREEN, ""),
                _ => (FAINT, ""),
            };
            let history = self.pstate.get(&id).map_or(false, |p| p.hist.is_some());
            let queued = self.tmux_name(id).map_or(0, |n| self.queued_for(&n));
            let in_team = self.tmux_name(id).map_or(false, |n| crate::team::team_of(&n).is_some());
            let offset = self.screens.get(&id).map_or(0, |s| s.offset);
            let button = |key: &str, ic: &str| {
                div()
                    .id(ElementId::Name(format!("{key}{id}").into()))
                    .size(px(20.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(LINE)))
                    .child(icon(ic, 12., if focused { MUTED } else { FAINT }))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            };
            let word = |key: String, text: &'static str| {
                div()
                    .id(ElementId::Name(key.into()))
                    .h(px(20.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .rounded(px(5.))
                    .cursor_pointer()
                    .text_size(px(12.))
                    .text_color(rgb(MUTED))
                    .hover(|d| d.bg(rgb(LINE)).text_color(rgb(FG)))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(text)
            };
            let header = div()
                .id(ElementId::Name(format!("head{id}").into()))
                .flex_none()
                .h(px(HEAD))
                .px(px(PADX))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .bg(if focused { alpha(PANEL, 0.9) } else { alpha(BG, 0.0) })
                .on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                    this.view = View::Term(id);
                    if ev.click_count() == 2 {
                        this.zoom = !this.zoom;
                    }
                    window.focus(&this.focus, cx);
                    cx.notify();
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .min_w_0()
                        .child(div().size(px(6.)).flex_none().rounded_full().bg(rgb(dot)))
                        .children((!session_page).then(|| div().truncate().text_size(px(12.)).text_color(rgb(if focused { FG } else { MUTED })).child(name.clone())))
                        .children((!st.is_empty() && !session_page).then(|| div().flex_none().text_size(px(11.)).text_color(rgb(dot)).child(st)))
                        // a plain PTY dies when brambled restarts; tmux sessions don't
                        .children(self.tmux_name(id).is_none().then(|| div().flex_none().px(px(5.)).rounded_full().bg(alpha(RED, 0.18)).text_size(px(10.)).text_color(rgb(RED)).child("not persistent")))
                        .children((queued > 0).then(|| div().flex_none().px(px(5.)).rounded_full().bg(alpha(AMBER, 0.2)).text_size(px(10.)).text_color(rgb(AMBER)).child(format!("{queued} queued"))))
                        // your own one-tap nudges (extension tells), on the agent you are looking at
                        .children((agent && focused && w > 620.0 && !session_page).then(|| {
                            let mut row = div().flex().items_center().gap(px(5.)).ml(px(8.));
                            for (k, it) in self.ext_items().filter(|i| matches!(&i.what, crate::ext::What::Tell { to: None, .. })).take(if w > 900.0 { 4 } else { 2 }).enumerate() {
                                let it = it.clone();
                                row = row.child(
                                    div()
                                        .id(ElementId::Name(format!("nudge{id}-{k}").into()))
                                        .flex_none()
                                        .h(px(18.))
                                        .px(px(8.))
                                        .flex()
                                        .items_center()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgb(LINE))
                                        .text_size(px(10.5))
                                        .text_color(rgb(MUTED))
                                        .cursor_pointer()
                                        .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                        .child(it.title.clone())
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.view = View::Term(id);
                                            this.ext_run(&it, "", cx);
                                            cx.notify();
                                        })),
                                );
                            }
                            row
                        })),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .children((in_team && self.team_hidden && focused).then(|| button("team", "users").on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.team_hidden = false;
                            cx.notify();
                        }))))
                        .children((agent && focused && w > 620.0 && !session_page).then(|| {
                            word(format!("stop{id}"), "Stop").on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.send(ClientMsg::Input { session: id, data: vec![0x1b] });
                                cx.notify();
                            }))
                        }))
                        .children((focused && w > 620.0 && !session_page).then(|| {
                            let cwd = self.tmux_name(id).and_then(|n| self.tmux.iter().find(|t| t.name == n).map(|t| t.cwd.clone()));
                            word(format!("files{id}"), "Files").on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                if let Some(c) = &cwd {
                                    this.open_workspace(c.clone(), true);
                                }
                                cx.notify();
                            }))
                        }))
                        .child(button("split", "plus").on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.open_launcher(crate::launch::Who::Solo(Some(bramble_proto::AgentKind::Claude)), Some(id));
                            cx.notify();
                        })))
                        .child(button("zoom", if self.zoom { "minimize-2" } else { "maximize-2" }).on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.view = View::Term(id);
                            this.zoom = !this.zoom;
                            cx.notify();
                        })))
                        .child(button("close", "x").on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.close_pane(id);
                            cx.notify();
                        }))),
                );
            let body = div()
                .id(ElementId::Name(format!("body{id}").into()))
                .flex_1()
                .min_h_0()
                .overflow_hidden()
                .cursor(CursorStyle::IBeam)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, window, cx| this.pane_down(id, ev, window, cx)))
                .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| this.pane_wheel(id, ev, cx)))
                .child(self.pane_body(id, focused));
            let border = match status {
                Some(AgentStatus::NeedsYou) => alpha(RED, 0.8),
                _ if focused && self.panes.len() > 1 => alpha(ACCENT, 0.55),
                _ => hs(LINE),
            };
            root = root.child(
                div()
                    .absolute()
                    .left(px(x - crate::radial::RAIL - self.side_w()))
                    .top(px(y - oy))
                    // files dragged from Finder onto a pane are sent to the VM and attached
                    .drag_over::<ExternalPaths>(|d, _, _, _| d.bg(alpha(ACCENT, 0.10)))
                    .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                        this.drop_into(id, paths.paths());
                        cx.notify();
                    }))
                    .w(px(w))
                    .h(px(h))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .border_1()
                    .border_color(border)
                    .rounded(px(if session_page { 14. } else { 0. }))
                    .child(header)
                    .child(body),
            );
            if history || offset > 0 {
                root = root.child(
                    div()
                        .id(ElementId::Name(format!("live{id}").into()))
                        .absolute()
                        .left(px(x - crate::radial::RAIL - self.side_w() + w - 128.))
                        .top(px(y - oy + h - 36.))
                        .h(px(24.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded_full()
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(alpha(ACCENT, 0.7))
                        .text_size(px(11.))
                        .text_color(rgb(FG))
                        .cursor_pointer()
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.leave_history(id);
                            this.send(ClientMsg::Scroll { session: id, offset: 0 });
                            cx.notify();
                        }))
                        .child(icon("arrow-down", 11., STEEL))
                        .child("back to live"),
                );
            }
        }
        if let Some((_, name)) = self.session_page() {
            for el in self.session_chrome(&name, self.win_w - self.side_w() - self.team_w(), self.win_h - TOPBAR, cx) {
                root = root.child(el);
            }
        }
        if self.panes.is_empty() {
            root = root.child(self.live_picker(cx));
        }
        if self.team_w() > 0.0 {
            root = root.child(self.team_view(cx));
        }
        root
    }
}

#[cfg(test)]
mod tests {
    use super::{quote, tile};

    #[test]
    fn tiling() {
        assert_eq!(tile(1, 0., 0., 100., 50.), vec![(0., 0., 100., 50.)]);
        let t3 = tile(3, 0., 0., 100., 50.);
        assert!(t3[0].2 > t3[1].2 && t3[0].3 == 50. && t3[1].3 == 25.); // lead wider, workers stacked
        let t5 = tile(5, 0., 0., 90., 60.);
        assert_eq!(t5.len(), 5);
        assert!(t5.iter().all(|r| r.0 + r.2 <= 90.01 && r.1 + r.3 <= 60.01));
    }

    #[test]
    fn shell_quoting() {
        assert_eq!(quote("a'b; rm"), "'a'\\''b; rm'");
    }
}
