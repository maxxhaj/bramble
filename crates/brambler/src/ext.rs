//! Extensions: your own library of moves. A folder in `~/.config/bramble/ext/<name>/ext.toml` can add
//! recipes (start a hunt, or a race of N), commands (run on the VM in the chosen project) and tells
//! (send text to an agent). They show up in cmd+K and answer to `;trigger input`. Install from a git URL.
//! Nothing here runs by itself: an extension only describes things; you choose when they happen.

use std::path::PathBuf;

use gpui_kit::*;
use serde::Deserialize;

use crate::view::{alpha, keycap, ACCENT, BG, FAINT, FG, GREEN, LINE, MONO, MUTED, PANEL, PANEL_HI, RED, UI};
use crate::Brambler;

#[derive(Deserialize, Default)]
struct Manifest {
    name: Option<String>,
    about: Option<String>,
    version: Option<String>,
    #[serde(default)]
    recipe: Vec<Recipe>,
    #[serde(default)]
    command: Vec<Command>,
    #[serde(default)]
    tell: Vec<Tell>,
}

#[derive(Deserialize)]
struct Recipe {
    title: String,
    prompt: String,
    about: Option<String>,
    trigger: Option<String>,
    race: Option<u32>,
    kind: Option<String>,
}

#[derive(Deserialize)]
struct Command {
    title: String,
    run: String,
    about: Option<String>,
    trigger: Option<String>,
}

#[derive(Deserialize)]
struct Tell {
    title: String,
    text: String,
    about: Option<String>,
    trigger: Option<String>,
    to: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    /// Start `race` hunts on the prompt (1 = a plain task).
    Hunt { prompt: String, race: u32, agy: bool },
    Run(String),
    /// Send to `to`: "all", an agent's name, or None for the one you are looking at.
    Tell { text: String, to: Option<String> },
}

#[derive(Clone, Debug)]
pub struct Item {
    pub ext: String,
    pub title: String,
    pub about: String,
    pub trigger: String,
    pub what: What,
}

impl Item {
    pub fn template(&self) -> &str {
        match &self.what {
            What::Hunt { prompt, .. } => prompt,
            What::Run(c) => c,
            What::Tell { text, .. } => text,
        }
    }
    pub fn needs_input(&self) -> bool {
        self.template().contains("{input}")
    }
    pub fn kind(&self) -> &'static str {
        match self.what {
            What::Hunt { race, .. } if race > 1 => "race",
            What::Hunt { .. } => "hunt",
            What::Run(_) => "command",
            What::Tell { .. } => "tell",
        }
    }
}

pub struct Ext {
    pub name: String,
    pub about: String,
    pub version: String,
    pub dir: PathBuf,
    pub items: Vec<Item>,
    /// Why it did not load, if it did not.
    pub error: Option<String>,
}

pub fn dir() -> PathBuf {
    match std::env::var("BRAMBLE_EXT") {
        Ok(p) => PathBuf::from(p),
        Err(_) => PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/bramble/ext"),
    }
}

/// The word you type after `;`: the explicit trigger, or the title's first word.
fn trigger_of(t: &Option<String>, title: &str) -> String {
    let raw = t.clone().unwrap_or_else(|| title.split_whitespace().next().unwrap_or("").to_string());
    raw.to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '-').collect()
}

fn parse(dirname: &str, text: &str) -> Result<(Manifest, Vec<Item>), String> {
    let m: Manifest = toml::from_str(text).map_err(|e| e.message().to_string())?;
    let ext = m.name.clone().unwrap_or_else(|| dirname.to_string());
    let mut items = vec![];
    for r in &m.recipe {
        items.push(Item {
            ext: ext.clone(),
            title: r.title.clone(),
            about: r.about.clone().unwrap_or_default(),
            trigger: trigger_of(&r.trigger, &r.title),
            what: What::Hunt { prompt: r.prompt.clone(), race: r.race.unwrap_or(1).clamp(1, 8), agy: r.kind.as_deref() == Some("agy") },
        });
    }
    for c in &m.command {
        items.push(Item { ext: ext.clone(), title: c.title.clone(), about: c.about.clone().unwrap_or_default(), trigger: trigger_of(&c.trigger, &c.title), what: What::Run(c.run.clone()) });
    }
    for t in &m.tell {
        items.push(Item { ext: ext.clone(), title: t.title.clone(), about: t.about.clone().unwrap_or_default(), trigger: trigger_of(&t.trigger, &t.title), what: What::Tell { text: t.text.clone(), to: t.to.clone() } });
    }
    Ok((m, items))
}

const STARTERS: [(&str, &str); 2] = [("pack-basics", include_str!("../assets/ext/pack-basics.toml")), ("night-shift", include_str!("../assets/ext/night-shift.toml"))];

/// Read every extension folder. On a first run (no folder) the two starters are written out, to be edited.
pub fn load() -> Vec<Ext> {
    let root = dir();
    if !root.exists() {
        for (n, text) in STARTERS {
            let _ = std::fs::create_dir_all(root.join(n));
            let _ = std::fs::write(root.join(n).join("ext.toml"), text);
        }
    }
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(&root) else { return out };
    for e in rd.flatten() {
        let path = e.path();
        let file = path.join("ext.toml");
        if !file.exists() {
            continue;
        }
        let dn = e.file_name().to_string_lossy().to_string();
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        out.push(match parse(&dn, &text) {
            Ok((m, items)) => Ext { name: m.name.unwrap_or(dn), about: m.about.unwrap_or_default(), version: m.version.unwrap_or_default(), dir: path, items, error: None },
            Err(e) => Ext { name: dn, about: String::new(), version: String::new(), dir: path, items: vec![], error: Some(e) },
        });
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out
}

/// Fill the placeholders: {input} what you typed, {project}, {branch}, {clipboard}.
pub fn expand(tpl: &str, input: &str, project: &str, branch: &str, clip: &str) -> String {
    tpl.replace("{input}", input.trim()).replace("{project}", project).replace("{branch}", branch).replace("{clipboard}", clip)
}

/// `;trigger rest` -> the items whose trigger starts with it, and the rest.
pub fn by_trigger<'a>(items: impl Iterator<Item = &'a Item>, q: &str) -> (Vec<Item>, String) {
    let q = q.trim_start_matches(';');
    let (t, rest) = q.split_once(char::is_whitespace).unwrap_or((q, ""));
    let t = t.to_lowercase();
    // an exact trigger wins over longer ones that merely start the same way
    let all: Vec<Item> = items.filter(|i| i.trigger.starts_with(&t)).cloned().collect();
    let exact: Vec<Item> = all.iter().filter(|i| i.trigger == t).cloned().collect();
    (if exact.is_empty() { all } else { exact }, rest.trim().to_string())
}

fn shq(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn repo_name(url: &str) -> String {
    url.trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next().unwrap_or("ext").to_string()
}

const SCAFFOLD: &str = r#"name = "mine"
about = "My own moves."
version = "1"

# a recipe starts a hunt; `;mine something` in cmd+K fills {input}. race = 3 starts three.
[[recipe]]
title = "Mine: do the thing"
trigger = "mine"
prompt = "Do this in {project}: {input}"

# a command runs on the VM in the chosen project
[[command]]
title = "Mine: where am I"
trigger = "where"
run = "pwd; git status -sb | head"

# a tell sends text to an agent (to = "all", an agent name, or leave it out for the one you are looking at)
[[tell]]
title = "Mine: keep going"
trigger = "go"
text = "Keep going. If you are blocked, say exactly what you need."
"#;

impl Brambler {
    pub(crate) fn reload_ext(&mut self) {
        self.exts = load();
    }

    pub(crate) fn ext_items(&self) -> impl Iterator<Item = &Item> {
        self.exts.iter().flat_map(|e| e.items.iter())
    }

    /// Do what an extension item says.
    pub(crate) fn ext_run(&mut self, it: &Item, input: &str, cx: &mut Context<Self>) {
        let repo = self.repos.get(self.repo_pick);
        let (project, branch, path) = (repo.map_or("this project".to_string(), |r| r.name.clone()), repo.map_or(String::new(), |r| r.branch.clone()), repo.map(|r| r.path.clone()));
        let clip = cx.read_from_clipboard().and_then(|c| c.text()).unwrap_or_default();
        let text = expand(it.template(), input, &project, &branch, &clip);
        match &it.what {
            What::Run(_) => {
                self.set_mode(crate::sys::Mode::Work);
                self.view = crate::View::Board;
                let cmd = match path {
                    Some(p) => format!("cd {} && {}", shq(&p), text),
                    None => text,
                };
                self.run_command(cmd);
            }
            What::Tell { to, .. } => {
                let agents: Vec<String> = self.tmux.iter().filter(|t| t.agent.is_some()).map(|t| t.name.clone()).collect();
                let looking = match self.view {
                    crate::View::Term(id) => self.tmux_name(id),
                    _ => None,
                };
                let targets: Vec<String> = match to.as_deref() {
                    Some("all") => agents,
                    Some(n) => vec![n.to_string()],
                    None => looking.into_iter().collect(),
                };
                if targets.is_empty() {
                    self.say(true, "Nobody to tell. Open an agent first, or set `to = \"all\"`.".into());
                    return;
                }
                // one line, so a pasted trace cannot press enter half way
                let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(1500).collect();
                for n in &targets {
                    self.send(bramble_proto::ClientMsg::TmuxPrompt { name: n.clone(), text: text.clone(), from: None });
                }
                self.say(false, format!("{}: told {}", it.title, if targets.len() == 1 { targets[0].clone() } else { format!("{} agents", targets.len()) }));
            }
            What::Hunt { race, agy, .. } => {
                let Some(repo) = path else {
                    self.say(true, "No repository known yet. Waiting for the server's repo list.".into());
                    return;
                };
                let kind = if *agy { bramble_proto::AgentKind::Agy } else { self.new_kind };
                let title: String = text.lines().next().unwrap_or("").chars().take(70).collect();
                for k in 1..=*race {
                    let title = if *race > 1 { format!("{title} (race {k}/{race})") } else { title.clone() };
                    self.send(bramble_proto::ClientMsg::NewTask { repo: repo.clone(), title, prompt: text.clone(), kind });
                }
                self.say(false, if *race > 1 { format!("{}: racing {race} hunts...", it.title) } else { format!("{}: hunt started", it.title) });
            }
        }
    }

    /// git clone a URL into the extension folder, off the UI thread.
    pub(crate) fn ext_install(&mut self, url: String, cx: &mut Context<Self>) {
        let name = repo_name(&url);
        let dest = dir().join(&name);
        self.say(false, format!("installing {name}..."));
        cx.spawn(async move |this, cx| {
            let d2 = dest.clone();
            let res = cx
                .background_executor()
                .spawn(async move {
                    if d2.exists() {
                        return Err("already installed".to_string());
                    }
                    let o = std::process::Command::new("git").args(["clone", "--depth", "1", &url]).arg(&d2).output().map_err(|e| e.to_string())?;
                    if !o.status.success() {
                        return Err(String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("git failed").to_string());
                    }
                    if !d2.join("ext.toml").exists() {
                        let _ = std::fs::remove_dir_all(&d2);
                        return Err("no ext.toml in that repository".to_string());
                    }
                    Ok(())
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                match res {
                    Ok(()) => {
                        app.reload_ext();
                        app.say(false, format!("installed {name}"));
                    }
                    Err(e) => app.say(true, format!("could not install {name}: {e}")),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn ext_scaffold(&mut self) {
        let d = dir().join("mine");
        if !d.exists() {
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join("ext.toml"), SCAFFOLD);
        }
        self.reload_ext();
        let _ = std::process::Command::new("open").arg("-R").arg(d.join("ext.toml")).spawn();
        self.say(false, "your extension is at ~/.config/bramble/ext/mine/ext.toml".into());
    }

    pub(crate) fn ext_view(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        if !self.ext_open {
            return None;
        }
        let w = (self.win_w - 60.0).min(760.0);
        let mut list = div().id("ext-list").flex().flex_col().gap(px(12.)).max_h(px((self.win_h - 250.0).max(200.0))).overflow_y_scroll();
        for e in &self.exts {
            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(14.))
                .rounded(px(12.))
                .bg(rgb(BG))
                .border_1()
                .border_color(if e.error.is_some() { alpha(RED, 0.7) } else { alpha(LINE, 1.0) })
                .child(
                    div()
                        .flex()
                        .items_baseline()
                        .gap(px(10.))
                        .child(div().text_size(px(18.)).text_color(rgb(FG)).child(e.name.clone()))
                        .child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(FAINT)).child(format!("v{}", e.version)))
                        .child(div().flex_1())
                        .child(div().text_size(px(12.)).text_color(rgb(if e.error.is_some() { RED } else { GREEN })).child(if e.error.is_some() { "broken".to_string() } else { format!("{} moves", e.items.len()) })),
                )
                .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child(e.about.clone()));
            if let Some(err) = &e.error {
                card = card.child(div().font_family(MONO).text_size(px(11.)).text_color(rgb(RED)).child(err.clone()));
            }
            for it in &e.items {
                card = card.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .h(px(24.))
                        .child(div().w(px(58.)).text_size(px(11.)).text_color(rgb(ACCENT)).child(it.kind()))
                        .child(div().font_family(MONO).w(px(90.)).text_size(px(11.)).text_color(rgb(FAINT)).child(format!(";{}", it.trigger)))
                        .child(div().flex_none().text_size(px(13.)).text_color(rgb(FG)).child(it.title.clone()))
                        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(rgb(FAINT)).child(it.about.clone())),
                );
            }
            list = list.child(card);
        }
        if self.exts.is_empty() {
            list = list.child(div().text_size(px(14.)).text_color(rgb(MUTED)).child("Nothing installed. Make your own, or paste a git URL."));
        }
        Some(
            div()
                .id("ext")
                .absolute()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .bg(alpha(BG, 0.86))
                .font_family(UI)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.ext_open = false;
                    cx.notify();
                }))
                .child(
                    div()
                        .id("ext-card")
                        .w(px(w))
                        .p(px(24.))
                        .flex()
                        .flex_col()
                        .gap(px(14.))
                        .rounded(px(18.))
                        .bg(rgb(PANEL))
                        .border_1()
                        .border_color(rgb(LINE))
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(div().text_size(px(30.)).text_color(rgb(FG)).child("Your library"))
                        .child(div().text_size(px(13.)).line_height(px(19.)).text_color(rgb(MUTED)).child("Recipes, commands and tells that live in your own folder. They appear in cmd+K, and `;trigger something` runs one from anywhere. They only describe moves; nothing runs until you choose it."))
                        .child(list)
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(8.))
                                .child(keycap("ext-new", "make my own".into(), None, true, false).on_click(cx.listener(|this, _, _, cx| {
                                    this.ext_scaffold();
                                    cx.notify();
                                })))
                                .child(keycap("ext-url", "install from the git URL I copied".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                                    match cx.read_from_clipboard().and_then(|c| c.text()) {
                                        Some(u) if u.trim().starts_with("http") || u.trim().starts_with("git@") => this.ext_install(u.trim().to_string(), cx),
                                        _ => this.say(true, "Copy a git URL first.".into()),
                                    }
                                    cx.notify();
                                })))
                                .child(keycap("ext-reload", "reload".into(), None, false, false).on_click(cx.listener(|this, _, _, cx| {
                                    this.reload_ext();
                                    cx.notify();
                                })))
                                .child(keycap("ext-folder", "open folder".into(), None, false, false).on_click(cx.listener(|_, _, _, _| {
                                    let _ = std::fs::create_dir_all(dir());
                                    let _ = std::process::Command::new("open").arg(dir()).spawn();
                                }))),
                        )
                        .child(div().text_size(px(11.)).text_color(rgb(FAINT)).child("esc to close"))
                        .with_animation(crate::fx::id("ext", 0), crate::fx::ms(320, crate::fx::out_back), |el, e| el.opacity(e.clamp(0.0, 1.0)).mt(px((1.0 - e) * 26.0))),
                ),
        )
        .map(|d| {
            let _ = PANEL_HI;
            d
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{by_trigger, expand, parse, repo_name, STARTERS};

    #[test]
    fn starters_parse() {
        for (n, text) in STARTERS {
            let (_, items) = parse(n, text).unwrap_or_else(|e| panic!("{n}: {e}"));
            assert!(items.len() >= 5, "{n}");
            assert!(items.iter().all(|i| !i.trigger.is_empty()));
        }
    }

    #[test]
    fn bad_toml_is_an_error_not_a_crash() {
        assert!(parse("x", "[[recipe]]\ntitle = 3").is_err());
    }

    #[test]
    fn triggers_and_placeholders() {
        let (_, items) = parse("pack-basics", STARTERS[0].1).unwrap();
        let (hit, rest) = by_trigger(items.iter(), ";test src/lib.rs");
        assert_eq!(hit.len(), 1);
        assert_eq!(rest, "src/lib.rs");
        assert!(hit[0].needs_input());
        assert_eq!(expand("a {input} in {project} on {branch}", " x ", "p", "m", ""), "a x in p on m");
        let (hit, _) = by_trigger(items.iter(), ";ra");
        assert_eq!(hit[0].kind(), "race");
        assert_eq!(repo_name("https://github.com/a/b-c.git"), "b-c");
    }
}
