//! The smaller apps around the editor: file transfer, the shared clipboard,
//! the logs viewer and JupyterLab.

use std::collections::VecDeque;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use bramble_proto::ClientMsg;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;

use crate::sys::Mode;
use crate::view::{STEEL, alpha, icon, keycap, ACCENT, AMBER, BG, FAINT, FG, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, TOPBAR, UI};
use crate::Brambler;

/// Bytes per transfer piece.
const PIECE: u32 = 1 << 20;
/// Log lines kept in memory.
const KEEP: usize = 20_000;

// ── file transfer ────────────────────────────────────────────────────────────

pub struct Transfer {
    pub up: bool,
    pub remote: String,
    /// The Mac file being read (up) or the unfinished one being written (down).
    local: PathBuf,
    file: File,
    done: u64,
    size: u64,
    /// A session to type the file's path into once it has arrived (dropped on a pane).
    pub then: Option<bramble_proto::SessionId>,
}

impl Transfer {
    pub fn up(remote: String, local: PathBuf, file: File, size: u64, then: Option<bramble_proto::SessionId>) -> Self {
        Self { up: true, remote, local, file, done: 0, size, then }
    }
}

/// The server answers with the expanded path ("~/x" becomes "/home/u/x").
pub fn same_file(ours: &str, theirs: &str) -> bool {
    name_of(ours) == name_of(theirs)
}

fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `name`, or `name (2).ext` and so on, whichever does not exist yet in `dir`.
pub fn free_name(dir: &Path, name: &str) -> PathBuf {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() => (s, format!(".{e}")),
        _ => (name, String::new()),
    };
    (1..)
        .map(|n| dir.join(if n == 1 { name.to_string() } else { format!("{stem} ({n}){ext}") }))
        .find(|p| !p.exists())
        .unwrap_or_else(|| dir.join(name))
}

// ── logs ─────────────────────────────────────────────────────────────────────

pub struct Logs {
    id: u32,
    pub source: String,
    lines: VecDeque<SharedString>,
    error: Option<String>,
    follow: bool,
    wrap: bool,
    pub filter: Entity<InputState>,
    pub input: Entity<InputState>,
    scroll: UniformListScrollHandle,
    wrap_scroll: ScrollHandle,
}

impl Logs {
    pub fn new(filter: Entity<InputState>, input: Entity<InputState>) -> Self {
        Self {
            id: 0,
            source: String::new(),
            lines: VecDeque::new(),
            error: None,
            follow: true,
            wrap: false,
            filter,
            input,
            scroll: UniformListScrollHandle::new(),
            wrap_scroll: ScrollHandle::new(),
        }
    }
}

/// The colour a log line earns.
pub fn level(line: &str) -> u32 {
    let l = line.to_ascii_lowercase();
    if ["error", "fail", "panic", "fatal"].iter().any(|w| l.contains(w)) {
        RED
    } else if l.contains("warn") {
        AMBER
    } else {
        MUTED
    }
}

/// "http://127.0.0.1:8888/lab?token=x" -> (8888, "lab?token=x")
pub fn loopback_target(url: &str) -> Option<(u16, String)> {
    let rest = url.strip_prefix("http://127.0.0.1:").or_else(|| url.strip_prefix("http://localhost:"))?;
    let (port, path) = rest.split_once('/').unwrap_or((rest, ""));
    Some((port.parse().ok()?, path.to_string()))
}

impl Brambler {
    // transfer

    pub(crate) fn download(&mut self, remote: String) {
        let dir = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Downloads");
        let local = free_name(&dir, &format!("{}.part", name_of(&remote)));
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&local) {
            Err(e) => self.say(true, format!("cannot write to Downloads: {e}")),
            Ok(file) => self.queue(Transfer { up: false, remote, local, file, done: 0, size: 0, then: None }),
        }
    }

    /// Files dropped on the Files screen go into the folder it shows. A name
    /// that is already there needs a second drop.
    pub(crate) fn upload(&mut self, paths: &[PathBuf]) {
        let Some((dir, entries)) = self.sys.dir.clone() else { return };
        for p in paths {
            let Some(name) = p.file_name().and_then(|n| n.to_str()) else { continue };
            let remote = format!("{}/{name}", dir.trim_end_matches('/'));
            let meta = std::fs::metadata(p);
            if !meta.as_ref().map_or(false, |m| m.is_file()) {
                self.say(true, format!("{name}: only single files can be uploaded"));
                continue;
            }
            if entries.iter().any(|e| e.name == name) && self.replace_armed.as_deref() != Some(remote.as_str()) {
                self.replace_armed = Some(remote);
                self.say(true, format!("{name} is already in this folder. drop it again to replace it."));
                continue;
            }
            self.replace_armed = None;
            match File::open(p) {
                Err(e) => self.say(true, format!("{name}: {e}")),
                Ok(file) => self.queue(Transfer { up: true, remote, local: p.clone(), file, done: 0, size: meta.map_or(0, |m| m.len()), then: None }),
            }
        }
    }

    pub(crate) fn queue_upload(&mut self, t: Transfer) {
        self.queue(t);
    }

    fn queue(&mut self, t: Transfer) {
        self.transfers.push_back(t);
        if self.transfers.len() == 1 {
            self.next_piece();
        }
    }

    /// Ask for, or send, the next piece of the first transfer.
    fn next_piece(&mut self) {
        let Some(t) = self.transfers.front_mut() else { return };
        if !t.up {
            let m = ClientMsg::ReadChunk { path: t.remote.clone(), offset: t.done, len: PIECE };
            return self.send(m);
        }
        let mut data = Vec::new();
        let read = t.file.seek(SeekFrom::Start(t.done)).and_then(|_| (&mut t.file).take(PIECE as u64).read_to_end(&mut data));
        if let Err(e) = read {
            return self.end_transfer(Err(e.to_string()));
        }
        if data.is_empty() && t.done < t.size {
            return self.end_transfer(Err("the file got shorter while it was being sent".into()));
        }
        let last = t.done + data.len() as u64 >= t.size;
        let m = ClientMsg::WriteChunk { path: t.remote.clone(), offset: t.done, data, last };
        self.send(m);
    }

    pub(crate) fn on_chunk(&mut self, path: String, offset: u64, data: Vec<u8>, size: u64, eof: bool) {
        let Some(t) = self.transfers.front_mut().filter(|t| !t.up && t.remote == path && t.done == offset) else { return };
        if let Err(e) = t.file.write_all(&data) {
            return self.end_transfer(Err(e.to_string()));
        }
        t.done += data.len() as u64;
        t.size = size;
        if eof {
            let dir = t.local.parent().map(Path::to_path_buf).unwrap_or_default();
            let to = free_name(&dir, name_of(&t.remote));
            let result = t.file.flush().and_then(|_| std::fs::rename(&t.local, &to));
            let saved = format!("saved to Downloads: {}", to.file_name().and_then(|n| n.to_str()).unwrap_or(""));
            self.end_transfer(result.map(|_| saved).map_err(|e| e.to_string()));
        } else if data.is_empty() {
            self.end_transfer(Err("the VM sent nothing more".into()));
        } else {
            self.next_piece();
        }
    }

    pub(crate) fn on_chunk_ack(&mut self, path: &str, received: u64) {
        let Some(t) = self.transfers.front_mut().filter(|t| t.up && name_of(&t.remote) == name_of(path)) else { return };
        t.done = received;
        if received < t.size {
            self.next_piece();
        }
    }

    /// True when this `Wrote` finishes the running upload.
    pub(crate) fn on_uploaded(&mut self, path: &str) -> bool {
        let Some(t) = self.transfers.front().filter(|t| t.up && t.done >= t.size && name_of(&t.remote) == name_of(path)) else { return false };
        let name = name_of(&t.remote).to_string();
        let typed = t.then.map(|s| (s, t.remote.clone()));
        self.end_transfer(Ok(format!("uploaded {name}")));
        if let Some((session, remote)) = typed {
            // like a dropped file in Claude Code: the path, as a bracketed paste, spaces escaped
            let mut data = b"\x1b[200~".to_vec();
            data.extend_from_slice(remote.replace(' ', "\\ ").as_bytes());
            data.extend_from_slice(b"\x1b[201~ ");
            self.send(ClientMsg::Input { session, data });
        }
        if let Some((dir, _)) = &self.sys.dir {
            self.send(ClientMsg::ListDir { path: dir.clone() });
        }
        true
    }

    /// Drop the first transfer, say how it went, and start the next.
    pub(crate) fn end_transfer(&mut self, result: Result<String, String>) {
        let Some(t) = self.transfers.pop_front() else { return };
        match result {
            Ok(done) => self.say(false, done),
            Err(e) => {
                if !t.up {
                    // our own unfinished download
                    let _ = std::fs::remove_file(&t.local);
                }
                self.say(true, format!("{}: {e}", name_of(&t.remote)));
            }
        }
        self.next_piece();
    }

    pub(crate) fn transfer_strip(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.transfers.front()?;
        let part = if t.size == 0 { 0.0 } else { (t.done as f32 / t.size as f32).clamp(0.0, 1.0) };
        let more = self.transfers.len() - 1;
        Some(
            div()
                .absolute()
                .right(px(crate::radial::RAIL + 14.))
                .bottom(px(14.))
                .w(px(280.))
                .p(px(10.))
                .flex()
                .flex_col()
                .gap(px(6.))
                .rounded(px(10.))
                .bg(rgb(PANEL))
                .border_1()
                .border_color(rgb(LINE))
                .shadow_lg()
                .font_family(UI)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(icon(if t.up { "arrow-up" } else { "arrow-down" }, 13., STEEL))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(11.)).text_color(rgb(FG)).child(name_of(&t.remote).to_string()))
                        .child(div().text_size(px(10.5)).text_color(rgb(MUTED)).child(format!("{:.0}%", part * 100.0)))
                        .child(div().id("xfer-cancel").cursor_pointer().child(icon("x", 12., MUTED)).on_click(cx.listener(|this, _, _, cx| {
                            this.end_transfer(Err("cancelled".into()));
                            cx.notify();
                        }))),
                )
                .child(div().h(px(3.)).rounded_full().bg(rgb(LINE)).child(div().h_full().rounded_full().w(relative(part)).bg(rgb(STEEL))))
                .children((more > 0).then(|| div().text_size(px(9.5)).text_color(rgb(FAINT)).child(format!("{more} more waiting")))),
        )
    }

    // clipboard

    pub(crate) fn send_clipboard(&mut self, cx: &mut Context<Self>) {
        match cx.read_from_clipboard().and_then(|c| c.text()) {
            Some(text) if text.len() <= 1 << 20 => {
                self.send(ClientMsg::ClipSet { text });
                self.say(false, "clipboard sent to the VM".into());
            }
            Some(_) => self.say(true, "the clipboard text is over 1 MB".into()),
            None => self.say(true, "the clipboard holds no text".into()),
        }
    }

    /// Text another device shared. It goes on this Mac's clipboard only when
    /// asked: anything on the VM can send one, and it may end up pasted into a shell.
    pub(crate) fn clip_toast(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (text, from) = self.clip_offer.as_ref()?;
        let preview: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
        Some(
            div()
                .absolute()
                .right(px(crate::radial::RAIL + 14.))
                .top(px(TOPBAR + 6.0))
                .w(px(380.))
                .p(px(10.))
                .flex()
                .items_center()
                .gap(px(10.))
                .rounded(px(10.))
                .bg(rgb(PANEL))
                .border_1()
                .border_color(alpha(ACCENT, 0.6))
                .shadow_lg()
                .font_family(UI)
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().text_size(px(10.)).text_color(rgb(FAINT)).child(format!("clipboard from {from}  ·  {} characters", text.chars().count())))
                        .child(div().truncate().text_size(px(11.)).text_color(rgb(FG)).child(preview)),
                )
                .child(keycap("clip-copy", "copy".into(), None, true, false).on_click(cx.listener(|this, _, _, cx| {
                    if let Some((text, _)) = this.clip_offer.take() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.say(false, "copied".into());
                    }
                    cx.notify();
                })))
                .child(div().id("clip-x").cursor_pointer().child(icon("x", 12., MUTED)).on_click(cx.listener(|this, _, _, cx| {
                    this.clip_offer = None;
                    cx.notify();
                }))),
        )
    }

    // jupyter

    pub(crate) fn open_jupyter(&mut self, path: String) {
        self.send(ClientMsg::Jupyter { path });
        self.say(false, "opening JupyterLab on the VM...".into());
    }

    // logs

    pub(crate) fn open_logs(&mut self, source: String) {
        self.logs_stop();
        self.set_mode(Mode::Logs);
        self.next_exec += 1;
        self.logs.id = self.next_exec;
        self.logs.source = source;
        self.logs_start();
    }

    pub(crate) fn logs_start(&mut self) {
        self.logs.lines.clear();
        self.logs.error = None;
        self.logs.follow = true;
        let m = ClientMsg::Tail { id: self.logs.id, source: self.logs.source.clone(), lines: 1000 };
        self.send(m);
    }

    pub(crate) fn logs_stop(&mut self) {
        if self.logs.id != 0 {
            let id = std::mem::take(&mut self.logs.id);
            self.send(ClientMsg::TailStop { id });
        }
    }

    pub(crate) fn on_tail(&mut self, id: u32, lines: Vec<String>) {
        if id != self.logs.id {
            return;
        }
        self.logs.lines.extend(lines.into_iter().map(|l| SharedString::from(l.replace('\t', "    "))));
        let over = self.logs.lines.len().saturating_sub(KEEP);
        self.logs.lines.drain(..over);
    }

    pub(crate) fn on_tail_end(&mut self, id: u32, error: Option<String>) {
        if id == self.logs.id {
            self.logs.error = Some(error.unwrap_or_else(|| "the log ended".into()));
        }
    }

    pub(crate) fn logs_view(&self, cx: &mut Context<Self>) -> Div {
        let l = &self.logs;
        let pattern = l.filter.read(cx).value().to_string();
        let re = regex::RegexBuilder::new(&pattern).case_insensitive(true).build();
        let bad = re.is_err();
        let shown: Rc<Vec<SharedString>> = Rc::new(match &re {
            Ok(re) if !pattern.is_empty() => l.lines.iter().filter(|s| re.is_match(s)).cloned().collect(),
            _ => l.lines.iter().cloned().collect(),
        });
        let field = |w: f32, input: &Entity<InputState>| {
            div().w(px(w)).h(px(26.)).px(px(8.)).flex().items_center().rounded(px(6.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(11.)).child(Input::new(input).appearance(false))
        };
        let count = shown.len();
        let bar = div()
            .flex_none()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(8.))
            .px(px(14.))
            .py(px(8.))
            .bg(alpha(PANEL, 0.9))
            .border_b_1()
            .border_color(rgb(LINE))
            .child(div().text_size(px(12.)).text_color(rgb(FG)).child(l.source.replace("/home/herd", "~")))
            .child(div().text_size(px(10.5)).text_color(rgb(if bad { RED } else { FAINT })).child(if bad { "bad pattern".to_string() } else { format!("{count} lines") }))
            .child(div().flex_1())
            .child(field(220., &l.input))
            .child(field(180., &l.filter))
            .child(keycap("log-sys", "system".into(), None, l.source == "system:", false).on_click(cx.listener(|this, _, _, cx| {
                this.open_logs("system:".into());
                cx.notify();
            })))
            .child(keycap("log-wrap", "wrap".into(), None, l.wrap, false).on_click(cx.listener(|this, _, _, cx| {
                this.logs.wrap = !this.logs.wrap;
                cx.notify();
            })))
            .child(keycap("log-follow", if l.follow { "following".into() } else { "follow".into() }, None, l.follow, false).on_click(cx.listener(|this, _, _, cx| {
                this.logs.follow = !this.logs.follow;
                cx.notify();
            })));
        let row = |s: SharedString| div().text_color(rgb(level(&s))).child(s);
        let body: AnyElement = if shown.is_empty() {
            let hint = if l.error.is_some() { "" } else if l.lines.is_empty() { "waiting for lines..." } else { "no line matches the filter" };
            div().p(px(14.)).text_color(rgb(FAINT)).child(hint).into_any_element()
        } else if l.wrap {
            // ponytail: wrapped rows differ in height, so only the latest 1500 are drawn
            if l.follow {
                l.wrap_scroll.scroll_to_bottom();
            }
            div()
                .id("log-wrapped")
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&l.wrap_scroll)
                .px(px(14.))
                .py(px(6.))
                .flex()
                .flex_col()
                .children(shown.iter().skip(count.saturating_sub(1500)).cloned().map(|s| row(s).flex_none()))
                .into_any_element()
        } else {
            if l.follow {
                l.scroll.scroll_to_item(count - 1, ScrollStrategy::Bottom);
            }
            let rows = shown.clone();
            uniform_list("log-rows", count, move |range, _, _| range.map(|i| row(rows[i].clone()).h(px(17.)).px(px(14.)).whitespace_nowrap().overflow_hidden()).collect())
                .track_scroll(&l.scroll)
                .size_full()
                .into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .pb(px(8.))
            .font_family(UI)
            .child(bar)
            .children(l.error.clone().map(|e| div().flex_none().px(px(14.)).py(px(6.)).bg(alpha(RED, 0.12)).text_size(px(11.)).text_color(rgb(RED)).child(e)))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .bg(alpha(PANEL_HI, 0.25))
                    .font_family(MONO)
                    .text_size(px(11.))
                    // scrolling up means: stop pulling me to the end
                    .on_scroll(cx.listener(|this, ev: &ScrollEvent, window, cx| {
                        if f32::from(ev.delta.pixel_delta(window.line_height()).y) > 0.0 && this.logs.follow {
                            this.logs.follow = false;
                            cx.notify();
                        }
                    }))
                    .child(body),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{free_name, level, loopback_target};
    use crate::view::{AMBER, MUTED, RED};

    #[test]
    fn names_never_overwrite() {
        let dir = std::env::temp_dir().join(format!("brambler-names-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(free_name(&dir, "a.txt"), dir.join("a.txt"));
        std::fs::write(dir.join("a.txt"), "x").unwrap();
        assert_eq!(free_name(&dir, "a.txt"), dir.join("a (2).txt"));
        std::fs::write(dir.join(".env"), "x").unwrap();
        assert_eq!(free_name(&dir, ".env"), dir.join(".env (2)"));
        std::fs::remove_file(dir.join("a.txt")).unwrap();
        std::fs::remove_file(dir.join(".env")).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn levels_and_targets() {
        assert_eq!(level("x ERROR y"), RED);
        assert_eq!(level("Warning: z"), AMBER);
        assert_eq!(level("all good"), MUTED);
        assert_eq!(loopback_target("http://127.0.0.1:8888/lab?token=t"), Some((8888, "lab?token=t".into())));
        assert_eq!(loopback_target("http://evil.example/"), None);
    }
}
