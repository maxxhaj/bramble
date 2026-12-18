//! Files: new file, new folder, rename, delete (to ~/work/.trash, never rm) and search, all in one bar above the tree.
//! The selected row is what rename and delete act on; new goes into the selected folder (or beside the selected file).

use bramble_proto::{ClientMsg, EntryKind, SearchHit};
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;

use crate::projects::quote;
use crate::sys::Mode;
use crate::termview::Ask;
use crate::view::{ACCENT, BG, FAINT, FG, LINE, MUTED, PANEL, RED};
use crate::Brambler;

const OK: &str = "@@ok@@";

#[derive(Clone)]
pub enum Op {
    NewFile(String),
    NewDir(String),
    Rename(String),
}

pub struct Fs {
    pub op: Option<Op>,
    pub name: Entity<InputState>,
    pub q: Entity<InputState>,
    /// The query last sent, its hits, and whether it looked inside files.
    pub asked: String,
    pub hits: Vec<SearchHit>,
    pub content: bool,
    pub open_after: Option<String>,
    armed: Option<String>,
}

impl Fs {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Self {
            op: None,
            name: cx.new(|cx| InputState::new(window, cx).placeholder("name, then enter")),
            q: cx.new(|cx| InputState::new(window, cx).placeholder("search this project")),
            asked: String::new(),
            hits: vec![],
            content: false,
            open_after: None,
            armed: None,
        }
    }
}

/// A name that stays inside the folder: no leading slash, no `..`.
pub fn clean_name(s: &str) -> Option<String> {
    let t = s.trim().trim_matches('/');
    (!t.is_empty() && !t.starts_with('/') && t.split('/').all(|p| !p.is_empty() && p != ".." && p != ".")).then(|| t.to_string())
}

fn small(id: String, label: String, on: bool, danger: bool) -> Stateful<Div> {
    div()
        .id(ElementId::Name(id.into()))
        .h(px(22.))
        .px(px(8.))
        .flex()
        .flex_none()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(rgb(if danger { RED } else if on { ACCENT } else { LINE }))
        .text_size(px(12.))
        .text_color(rgb(if danger { RED } else if on { ACCENT } else { MUTED }))
        .cursor_pointer()
        .hover(|d| d.border_color(rgb(ACCENT)).text_color(rgb(FG)))
        .child(label)
}

impl Brambler {
    fn fs_selected(&self) -> Option<(String, String, EntryKind)> {
        self.tree_rows().get(self.sys.file_sel).map(|(p, n, k, _)| (p.clone(), n.clone(), *k))
    }

    /// Where "new" goes: the selected folder, the folder of the selected file, else the project root.
    fn fs_dir(&self) -> Option<String> {
        let root = self.sys.root.clone()?;
        Some(match self.fs_selected() {
            Some((p, _, EntryKind::Dir)) => p,
            Some((p, _, _)) => p.rsplit_once('/').map_or(root, |(d, _)| d.to_string()),
            None => root,
        })
    }

    fn fs_ask(&mut self, what: String, cmd: String) {
        self.next_exec += 1;
        let id = self.next_exec;
        self.execs.insert(id, (Ask::Acted(what), Vec::new()));
        self.send(ClientMsg::Exec { id, cwd: "~".into(), cmd, timeout_s: 30 });
    }

    /// Reload every folder that is open (after a change).
    pub(crate) fn fs_refresh(&mut self) {
        let mut dirs: Vec<String> = self.sys.open.iter().cloned().collect();
        if let Some(r) = &self.sys.root {
            if !dirs.contains(r) {
                dirs.push(r.clone());
            }
        }
        for d in dirs {
            self.send(ClientMsg::ListDir { path: d });
        }
        if let Some(p) = self.fs.open_after.take() {
            self.reveal(&p);
            self.send(ClientMsg::ReadFile { path: p, max: 2 << 20 });
        }
    }

    fn fs_begin(&mut self, op: Op, preset: String, window: &mut Window, cx: &mut Context<Self>) {
        self.fs.op = Some(op);
        self.fs.name.update(cx, |s, cx| {
            s.set_value(preset, window, cx);
            s.focus(window, cx);
        });
    }

    pub(crate) fn fs_commit(&mut self, cx: &mut Context<Self>) {
        let Some(op) = self.fs.op.take() else { return };
        let raw = self.fs.name.read(cx).value().to_string();
        let Some(name) = clean_name(&raw) else {
            self.say(true, "type a name; no leading slash and no ..".into());
            self.fs.op = Some(op);
            return;
        };
        match op {
            Op::NewFile(dir) => {
                let f = format!("{dir}/{name}");
                let cmd = format!("f={}; if [ -e \"$f\" ]; then echo exists; else mkdir -p \"$(dirname \"$f\")\" && : > \"$f\" && echo {OK}; fi", quote(&f));
                self.fs.open_after = Some(f);
                self.fs_ask(format!("made {name}"), cmd);
            }
            Op::NewDir(dir) => {
                let f = format!("{dir}/{name}");
                let cmd = format!("f={}; if [ -e \"$f\" ]; then echo exists; else mkdir -p \"$f\" && echo {OK}; fi", quote(&f));
                self.sys.open.insert(dir);
                self.fs_ask(format!("made folder {name}"), cmd);
            }
            Op::Rename(old) => {
                let dir = old.rsplit_once('/').map_or("", |(d, _)| d).to_string();
                let new = format!("{dir}/{name}");
                let cmd = format!("o={}; n={}; if [ -e \"$n\" ]; then echo exists; else mv \"$o\" \"$n\" && echo {OK}; fi", quote(&old), quote(&new));
                self.fs_ask(format!("renamed to {name}"), cmd);
            }
        }
    }

    fn fs_delete(&mut self) {
        let Some((p, name, _)) = self.fs_selected() else { return };
        let key = format!("del:{p}");
        if self.fs.armed.as_deref() != Some(key.as_str()) {
            self.fs.armed = Some(key);
            self.say(true, format!("press delete again to move {name} to ~/work/.trash"));
            return;
        }
        self.fs.armed = None;
        let cmd = format!("mkdir -p \"$HOME\"/work/.trash && mv {} \"$HOME\"/work/.trash/\"$(date +%Y%m%d-%H%M%S)-\"{} && echo {OK}", quote(&p), quote(&name));
        if self.sys.file.as_ref().map_or(false, |f| f.path == p || f.path.starts_with(&format!("{p}/"))) {
            self.sys.file = None;
        }
        self.fs_ask(format!("moved {name} to ~/work/.trash"), cmd);
    }

    /// The search box changed: ask the VM (file names, or inside files when that is on).
    pub(crate) fn fs_search(&mut self, cx: &mut Context<Self>) {
        let q = self.fs.q.read(cx).value().trim().to_string();
        let Some(root) = self.sys.root.clone() else { return };
        let key = format!("{}{q}", if self.fs.content { "?" } else { "" });
        if key == self.fs.asked {
            return;
        }
        self.fs.asked = key;
        if q.len() < 2 {
            self.fs.hits.clear();
            return;
        }
        self.send(ClientMsg::Search { root, query: q, content: self.fs.content, max: 80 });
    }

    /// Search results that belong to the Files box (true), else they are the palette's.
    pub(crate) fn fs_hits(&mut self, query: &str, hits: &[SearchHit]) -> bool {
        let want = self.fs.asked.trim_start_matches('?');
        if self.mode == Mode::Files && !want.is_empty() && want == query {
            self.fs.hits = hits.to_vec();
            true
        } else {
            false
        }
    }

    /// browse | recent: the two faces of Files (recent is what agents wrote lately, opened in a page viewer).
    pub(crate) fn files_tabs(&self, cx: &mut Context<Self>) -> Div {
        let tab = |id: &'static str, label: &'static str, on: bool| div().id(id).px(px(2.)).text_size(px(13.)).text_color(rgb(if on { FG } else { FAINT })).border_b_1().border_color(rgb(if on { ACCENT } else { BG })).cursor_pointer().hover(|d| d.text_color(rgb(FG))).child(label);
        div()
            .flex()
            .items_center()
            .gap(px(16.))
            .child(tab("ft-browse", "browse", self.mode == Mode::Files).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Files);
                cx.notify();
            })))
            .child(tab("ft-recent", if self.web.fresh > 0 { "recent •" } else { "recent" }, self.mode == Mode::Web).on_click(cx.listener(|this, _, _, cx| {
                this.set_mode(Mode::Web);
                this.web.url.clear();
                cx.notify();
            })))
    }

    /// The bar above the tree.
    pub(crate) fn fs_bar(&self, cx: &mut Context<Self>) -> Div {
        let sel = self.fs_selected();
        let dir = self.fs_dir();
        let armed = sel.as_ref().map_or(false, |(p, _, _)| self.fs.armed.as_deref() == Some(format!("del:{p}").as_str()));
        let (d1, d2, s1) = (dir.clone(), dir, sel.clone());
        let mut buttons = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .child(small("fs-nf".into(), "new file".into(), matches!(self.fs.op, Some(Op::NewFile(_))), false).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(d) = d1.clone() {
                    this.fs_begin(Op::NewFile(d), String::new(), window, cx);
                }
                cx.notify();
            })))
            .child(small("fs-nd".into(), "new folder".into(), matches!(self.fs.op, Some(Op::NewDir(_))), false).on_click(cx.listener(move |this, _, window, cx| {
                if let Some(d) = d2.clone() {
                    this.fs_begin(Op::NewDir(d), String::new(), window, cx);
                }
                cx.notify();
            })));
        if let Some((p, n, _)) = s1 {
            buttons = buttons
                .child(small("fs-rn".into(), "rename".into(), matches!(self.fs.op, Some(Op::Rename(_))), false).on_click(cx.listener(move |this, _, window, cx| {
                    this.fs_begin(Op::Rename(p.clone()), n.clone(), window, cx);
                    cx.notify();
                })))
                .child(small("fs-rm".into(), if armed { "delete?".into() } else { "delete".into() }, false, armed).on_click(cx.listener(|this, _, _, cx| {
                    this.fs_delete();
                    cx.notify();
                })));
        }
        let kind = match &self.fs.op {
            Some(Op::NewFile(d)) => Some(format!("new file in {}", crate::tools::short_path(d))),
            Some(Op::NewDir(d)) => Some(format!("new folder in {}", crate::tools::short_path(d))),
            Some(Op::Rename(p)) => Some(format!("rename {}", p.rsplit('/').next().unwrap_or(p))),
            None => None,
        };
        let mut bar = div().flex().flex_col().gap(px(6.)).px(px(12.)).py(px(8.)).border_b_1().border_color(rgb(LINE)).child(buttons);
        if let Some(k) = kind {
            bar = bar.child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(k)).child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(div().flex_1().h(px(26.)).px(px(8.)).flex().items_center().rounded(px(4.)).bg(rgb(BG)).border_1().border_color(rgb(ACCENT)).text_size(px(12.)).child(Input::new(&self.fs.name).appearance(false)))
                    .child(small("fs-ok".into(), "ok".into(), true, false).on_click(cx.listener(|this, _, _, cx| {
                        this.fs_commit(cx);
                        cx.notify();
                    })))
                    .child(small("fs-no".into(), "cancel".into(), false, false).on_click(cx.listener(|this, _, _, cx| {
                        this.fs.op = None;
                        cx.notify();
                    }))),
            );
        }
        bar.child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(div().flex_1().h(px(26.)).px(px(8.)).flex().items_center().rounded(px(4.)).bg(rgb(PANEL)).border_1().border_color(rgb(LINE)).text_size(px(12.)).child(Input::new(&self.fs.q).appearance(false)))
                .child(small("fs-in".into(), "in files".into(), self.fs.content, false).on_click(cx.listener(|this, _, _, cx| {
                    this.fs.content = !this.fs.content;
                    this.fs_search(cx);
                    cx.notify();
                }))),
        )
    }

    /// Search hits, in place of the tree while there is a query.
    pub(crate) fn fs_results(&self, cx: &mut Context<Self>) -> Div {
        let root = self.sys.root.clone().unwrap_or_default();
        let mut col = div().flex().flex_col();
        if self.fs.hits.is_empty() {
            return col.child(div().px(px(12.)).py(px(10.)).text_size(px(12.)).text_color(rgb(FAINT)).child(if self.fs.q_len() < 2 { "type two letters" } else { "no matches" }));
        }
        for (i, h) in self.fs.hits.iter().enumerate() {
            let abs = format!("{root}/{}", h.path);
            let line = h.line;
            col = col.child(
                div()
                    .id(ElementId::Name(format!("fh{i}").into()))
                    .flex()
                    .flex_col()
                    .px(px(12.))
                    .py(px(3.))
                    .rounded(px(4.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.sys.goto = line.map(|l| (abs.clone(), l));
                        this.reveal(&abs);
                        this.send(ClientMsg::ReadFile { path: abs.clone(), max: 2 << 20 });
                        cx.notify();
                    }))
                    .child(div().truncate().text_size(px(13.)).text_color(rgb(FG)).child(match line {
                        Some(l) => format!("{}:{l}", h.path),
                        None => h.path.clone(),
                    }))
                    .children((!h.text.trim().is_empty()).then(|| div().truncate().text_size(px(11.)).text_color(rgb(FAINT)).child(h.text.trim().to_string()))),
            );
        }
        col
    }
}

impl Fs {
    fn q_len(&self) -> usize {
        self.asked.trim_start_matches('?').len()
    }
}

#[cfg(test)]
mod tests {
    use super::clean_name;

    #[test]
    fn names_stay_inside() {
        assert_eq!(clean_name(" src/new.rs "), Some("src/new.rs".into()));
        assert_eq!(clean_name("/etc/x"), Some("etc/x".into()));
        assert_eq!(clean_name("../x"), None);
        assert_eq!(clean_name("a/../b"), None);
        assert_eq!(clean_name("  "), None);
    }
}
