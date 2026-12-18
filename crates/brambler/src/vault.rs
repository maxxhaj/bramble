//! Vault: your keys and passwords, kept on the VM (sops + age). The Mac only ever sees names until you ask for a value;
//! a value you reveal hides itself after 20 s, one you copy is wiped from the clipboard after 30 s. Nothing here is written
//! to disk, to Recent, or to a log, and closing the screen drops everything from memory.

use std::time::{Duration, Instant};

use bramble_proto::*;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::*;

use crate::view::{icon, keycap, AMBER, BG, FAINT, FG, LINE, MONO, MUTED, PANEL, RED, UI};
use crate::Brambler;

const REVEAL: Duration = Duration::from_secs(20);
const CLIP: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, PartialEq)]
enum Want {
    Reveal,
    Copy,
    Edit,
}

pub struct Vault {
    pub open: bool,
    pub mods: Vec<VaultModule>,
    /// Modules folded open in the list.
    unfolded: std::collections::HashSet<String>,
    want: Option<(String, String, Want)>,
    /// The one value on screen: (module, key, value, hides at).
    shown: Option<(String, String, String, Instant)>,
    /// What we put on the clipboard and when to wipe it.
    clip: Option<(String, Instant)>,
    /// (module, key) waiting for a second click on delete.
    confirm: Option<(String, String)>,
    /// The add/edit form is open.
    form: bool,
    /// A value on its way into the edit form (needs the window, so the next render applies it).
    fill: Option<(String, String, String)>,
    /// When the list was last asked for (retried every 5 s while it is empty).
    asked: Option<Instant>,
    /// One line inside the card: what is happening, or what went wrong (text, is_error).
    note: Option<(String, bool)>,
    pub filter: Entity<InputState>,
    f_mod: Entity<InputState>,
    f_key: Entity<InputState>,
    f_val: Entity<InputState>,
}

impl Vault {
    pub fn new(window: &mut Window, cx: &mut Context<Brambler>) -> Self {
        Vault {
            open: false,
            mods: vec![],
            unfolded: Default::default(),
            want: None,
            shown: None,
            clip: None,
            confirm: None,
            form: false,
            fill: None,
            asked: None,
            note: None,
            filter: cx.new(|cx| InputState::new(window, cx).placeholder("search names")),
            f_mod: cx.new(|cx| InputState::new(window, cx).placeholder("module, e.g. PostMortem or local/ntfy")),
            f_key: cx.new(|cx| InputState::new(window, cx).placeholder("key, e.g. OPENAI_API_KEY")),
            f_val: cx.new(|cx| InputState::new(window, cx).placeholder("value (hidden)").masked(true)),
        }
    }
}

/// Names that match what you typed, by module or key, grouped infra / projects / local.
pub fn visible<'a>(mods: &'a [VaultModule], q: &str) -> Vec<(&'static str, Vec<(&'a VaultModule, Vec<&'a String>)>)> {
    let q = q.trim().to_lowercase();
    ["infra", "projects", "local"]
        .into_iter()
        .map(|g| {
            let rows = mods
                .iter()
                .filter(|m| m.group == g)
                .filter_map(|m| {
                    let by_mod = q.is_empty() || m.name.to_lowercase().contains(&q);
                    let keys: Vec<&String> = m.keys.iter().filter(|k| by_mod || k.to_lowercase().contains(&q)).collect();
                    (by_mod || !keys.is_empty()).then_some((m, keys))
                })
                .collect::<Vec<_>>();
            (g, rows)
        })
        .filter(|(_, r)| !r.is_empty())
        .collect()
}

impl Vault {
    /// Demo screenshots: fold the first project open.
    pub fn mods_unfold_demo(&mut self) {
        self.unfolded.insert("PostMortem".into());
    }
}

impl Brambler {
    pub(crate) fn vault_note(&mut self, n: Option<(String, bool)>) {
        self.vault.note = n;
    }

    pub(crate) fn open_vault(&mut self) {
        self.vault.open = true;
        if self.server_ver >= 36 {
            self.send(ClientMsg::VaultList);
        }
    }

    /// Drop every value and form from memory.
    pub(crate) fn close_vault(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = &mut self.vault;
        v.open = false;
        v.shown = None;
        v.note = None;
        v.fill = None;
        v.want = None;
        v.confirm = None;
        v.form = false;
        for s in [&v.f_mod, &v.f_key, &v.f_val] {
            s.update(cx, |s, cx| s.set_value("", window, cx));
        }
    }

    pub(crate) fn on_vault(&mut self, m: ServerMsg, cx: &mut Context<Self>) {
        match m {
            ServerMsg::Vault(v) => {
                if std::env::var("BRAMBLER_LOG").is_ok() {
                    eprintln!("[vault] list: {} modules", v.len());
                }
                self.vault.mods = v;
                self.vault.note = None;
                if std::env::var("BRAMBLER_VAULT_PROBE").is_ok() {
                    if let Some((m, k)) = self.vault.mods.iter().find_map(|m| m.keys.first().map(|k| (m.name.clone(), k.clone()))) {
                        self.ask_value(&m, &k, Want::Reveal);
                    }
                }
            }
            ServerMsg::VaultValue { module, key, value } => {
                if std::env::var("BRAMBLER_LOG").is_ok() {
                    eprintln!("[vault] value for {module}/{key}, {} chars, wanted={}", value.chars().count(), self.vault.want.is_some());
                }
                let Some((wm, wk, what)) = self.vault.want.take() else { return };
                self.vault.note = None;
                if (wm, wk) != (module.clone(), key.clone()) {
                    return;
                }
                match what {
                    Want::Reveal => self.vault.shown = Some((module, key, value, Instant::now() + REVEAL)),
                    Want::Copy => {
                        cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                        self.vault.clip = Some((value, Instant::now() + CLIP));
                        self.say(false, "copied; the clipboard is wiped in 30 seconds".into());
                    }
                    Want::Edit => self.vault.fill = Some((module, key, value)),
                }
            }
            _ => {}
        }
    }

    /// Render-time: put an asked-for value into the edit form.
    pub(crate) fn vault_fill(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((m, k, val)) = self.vault.fill.take() {
            let v = &self.vault;
            v.f_mod.update(cx, |s, cx| s.set_value(m, window, cx));
            v.f_key.update(cx, |s, cx| s.set_value(k, window, cx));
            v.f_val.update(cx, |s, cx| s.set_value(val, window, cx));
            self.vault.form = true;
        }
    }

    /// Called from the 33 ms ticker: hide what timed out, wipe the clipboard if it still holds our value.
    pub(crate) fn vault_tick(&mut self, cx: &mut Context<Self>) {
        let now = Instant::now();
        if self.vault.open && self.vault.mods.is_empty() && self.server_ver >= 36 && self.vault.asked.map_or(true, |t| t.elapsed() > Duration::from_secs(5)) {
            self.vault.asked = Some(now);
            self.send(ClientMsg::VaultList);
        }
        if self.vault.shown.as_ref().map_or(false, |s| now >= s.3) {
            self.vault.shown = None;
            cx.notify();
        }
        if let Some((val, at)) = self.vault.clip.clone() {
            if now >= at {
                if cx.read_from_clipboard().and_then(|c| c.text()).as_deref() == Some(val.as_str()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
                }
                self.vault.clip = None;
            }
        }
    }

    fn ask_value(&mut self, module: &str, key: &str, what: Want) {
        if std::env::var("BRAMBLER_LOG").is_ok() {
            eprintln!("[vault] asking {module}/{key}");
        }
        self.vault.note = Some((format!("asking the VM for {key}..."), false));
        self.vault.want = Some((module.into(), key.into(), what));
        self.send(ClientMsg::VaultGet { module: module.into(), key: key.into() });
    }

    pub(crate) fn vault_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let v = &self.vault;
        if !v.open {
            return None;
        }
        let small = |t: &str| div().text_size(px(11.)).text_color(rgb(FAINT)).child(t.to_string());
        let mut body = div().flex().flex_col().gap(px(14.));
        if self.server_ver < 36 {
            body = body.child(div().text_size(px(13.)).text_color(rgb(MUTED)).child("The VM is too old for the vault. Update brambled on the VM first."));
        } else if v.form {
            let on_save = cx.listener(|this, _, window, cx| {
                let (m, k, val) = (this.vault.f_mod.read(cx).value().trim().to_string(), this.vault.f_key.read(cx).value().trim().to_string(), this.vault.f_val.read(cx).value().to_string());
                if !m.is_empty() && !k.is_empty() && !val.is_empty() {
                    this.send(ClientMsg::VaultSet { module: m, key: k, value: val });
                    for s in [&this.vault.f_mod, &this.vault.f_key, &this.vault.f_val] {
                        s.update(cx, |s, cx| s.set_value("", window, cx));
                    }
                    this.vault.form = false;
                }
                cx.notify();
            });
            let field = |s: &Entity<InputState>| div().h(px(42.)).px(px(14.)).flex().items_center().rounded(px(12.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(13.)).child(Input::new(s).appearance(false));
            body = body
                .child(small("MODULE"))
                .child(field(&v.f_mod))
                .child(small("KEY"))
                .child(field(&v.f_key))
                .child(small("VALUE"))
                .child(field(&v.f_val))
                .child(
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(keycap("vt-save", "save".into(), None, true, false).on_click(on_save))
                        .child(keycap("vt-cancel", "cancel".into(), None, false, false).on_click(cx.listener(|this, _, window, cx| {
                            for s in [&this.vault.f_mod, &this.vault.f_key, &this.vault.f_val] {
                                s.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            this.vault.form = false;
                            cx.notify();
                        }))),
                );
        } else {
            let q = v.filter.read(cx).value().to_string();
            let groups = visible(&v.mods, &q);
            if groups.is_empty() {
                body = body.child(div().text_size(px(13.)).text_color(rgb(FAINT)).child(if v.mods.is_empty() { "Nothing stored yet. Add a key." } else { "No names match." }));
            }
            for (g, rows) in groups {
                body = body.child(small(&g.to_uppercase()));
                for (m, keys) in rows {
                    let name = m.name.clone();
                    let open = v.unfolded.contains(&name) || !q.trim().is_empty();
                    let n = name.clone();
                    let mut card = div().flex().flex_col().child(
                        div()
                            .id(ElementId::Name(format!("vm-{g}-{name}").into()))
                            .h(px(40.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .rounded(px(10.))
                            .cursor_pointer()
                            .hover(|d| d.bg(rgb(PANEL)))
                            .child(icon(if open { "chevron-down" } else { "chevron-right" }, 12., FAINT))
                            .child(div().flex_1().truncate().text_size(px(13.)).text_color(rgb(FG)).child(name.clone()))
                            .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child(format!("{} key{}", m.keys.len(), if m.keys.len() == 1 { "" } else { "s" })))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.vault.unfolded.remove(&n) {
                                    this.vault.unfolded.insert(n.clone());
                                }
                                cx.notify();
                            })),
                    );
                    if open {
                        for (ki, k) in keys.into_iter().enumerate() {
                            let (key, module) = (k.clone(), name.clone());
                            let shown = v.shown.as_ref().filter(|s| s.0 == module && s.1 == key).map(|s| s.2.clone());
                            let asked = v.confirm.as_ref().map_or(false, |c| c.0 == module && c.1 == key);
                            let (m1, k1, m2, k2, m3, k3, m4, k4) = (module.clone(), key.clone(), module.clone(), key.clone(), module.clone(), key.clone(), module.clone(), key.clone());
                            let id = |s: &str| ElementId::Name(format!("{s}-{module}-{key}-{ki}").into());
                            let btn = |s: &str, label: &str, danger: bool| div().id(id(s)).h(px(28.)).px(px(10.)).flex().items_center().rounded_full().border_1().border_color(rgb(if danger { RED } else { LINE })).text_size(px(11.5)).text_color(rgb(if danger { RED } else { MUTED })).cursor_pointer().hover(|d| d.bg(rgb(PANEL))).child(label.to_string());
                            card = card.child(
                                div()
                                    .min_h(px(40.))
                                    .py(px(4.))
                                    .pl(px(34.))
                                    .pr(px(12.))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .gap_x(px(10.))
                                    .gap_y(px(4.))
                                    .child(div().min_w(px(150.)).flex_1().truncate().font_family(MONO).text_size(px(11.5)).text_color(rgb(FG)).child(key.clone()))
                                    .child(div().min_w(px(110.)).max_w(px(300.)).truncate().font_family(MONO).text_size(px(11.5)).text_color(rgb(if shown.is_some() { AMBER } else { FAINT })).child(shown.clone().unwrap_or_else(|| "••••••••".into())))
                                    .child(
                                        div()
                                            .flex()
                                            .gap(px(6.))
                                            .child(btn("rv", if shown.is_some() { "hide" } else { "reveal" }, false).on_click(cx.listener(move |this, _, _, cx| {
                                                if this.vault.shown.as_ref().map_or(false, |s| s.0 == m1 && s.1 == k1) {
                                                    this.vault.shown = None;
                                                } else {
                                                    this.ask_value(&m1, &k1, Want::Reveal);
                                                }
                                                cx.notify();
                                            })))
                                            .child(btn("cp", "copy", false).on_click(cx.listener(move |this, _, _, cx| {
                                                this.ask_value(&m2, &k2, Want::Copy);
                                                cx.notify();
                                            })))
                                            .child(btn("ed", "edit", false).on_click(cx.listener(move |this, _, _, cx| {
                                                this.ask_value(&m3, &k3, Want::Edit);
                                                cx.notify();
                                            })))
                                            .child(btn("rm", if asked { "sure?" } else { "delete" }, true).on_click(cx.listener(move |this, _, _, cx| {
                                                if this.vault.confirm.as_ref().map_or(false, |c| c.0 == m4 && c.1 == k4) {
                                                    this.send(ClientMsg::VaultDelete { module: m4.clone(), key: k4.clone() });
                                                    this.vault.confirm = None;
                                                } else {
                                                    this.vault.confirm = Some((m4.clone(), k4.clone()));
                                                }
                                                cx.notify();
                                            }))),
                                    ),
                            );
                        }
                    }
                    body = body.child(card);
                }
            }
        }
        let head = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(12.))
            .child(div().text_size(px(30.)).text_color(rgb(FG)).child("Vault"))
            .child(div().flex_1())
            .children((self.server_ver >= 36 && !v.form).then(|| {
                div().w(px(200.)).min_w(px(160.)).h(px(36.)).px(px(12.)).flex().items_center().rounded(px(10.)).bg(rgb(BG)).border_1().border_color(rgb(LINE)).text_size(px(12.5)).child(Input::new(&v.filter).appearance(false))
            }))
            .children((self.server_ver >= 36 && !v.form).then(|| keycap("vt-add", "add".into(), None, true, false).on_click(cx.listener(|this, _, _, cx| {
                this.vault.form = true;
                cx.notify();
            }))))
            .child(keycap("vt-close", "close".into(), Some("esc".into()), false, false).on_click(cx.listener(|this, _, window, cx| {
                this.close_vault(window, cx);
                cx.notify();
            })));
        Some(
            div()
                .id("vault")
                .absolute()
                .size_full()
                .top_0()
                .left_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha_bg())
                .font_family(UI)
                .occlude()
                .child(
                    div()
                        .id("vault-card")
                        .w(px((self.win_w - 60.0).clamp(320.0, 820.0)))
                        .max_h(px(self.win_h - 80.0))
                        .p(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .rounded(px(20.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .child(head)
                        .children(v.note.as_ref().map(|(t, bad)| div().text_size(px(12.5)).text_color(rgb(if *bad { RED } else { AMBER })).child(t.clone())))
                        .child(div().text_size(px(12.)).text_color(rgb(MUTED)).child("Values stay on the VM. Reveal hides itself after 20 seconds; a copy is wiped from the clipboard after 30."))
                        .child(div().id("vault-list").flex_1().min_h_0().overflow_y_scroll().child(body)),
                )
                .into_any_element(),
        )
    }
}

fn alpha_bg() -> Hsla {
    crate::view::alpha(BG, 0.9).into()
}

#[cfg(test)]
mod tests {
    use super::visible;
    use bramble_proto::VaultModule;

    fn m(name: &str, group: &str, keys: &[&str]) -> VaultModule {
        VaultModule { name: name.into(), group: group.into(), keys: keys.iter().map(|k| k.to_string()).collect() }
    }

    #[test]
    fn groups_and_search_by_module_or_key() {
        let mods = vec![m("infra", "infra", &["mesh.ip"]), m("PostMortem", "projects", &["OPENAI_API_KEY", "DB_URL"]), m("ntfy", "local", &["token"])];
        let all = visible(&mods, "");
        assert_eq!(all.iter().map(|g| g.0).collect::<Vec<_>>(), ["infra", "projects", "local"]);
        let hit = visible(&mods, "openai");
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].1[0].1.len(), 1);
        assert_eq!(visible(&mods, "postmortem")[0].1[0].1.len(), 2);
    }
}
