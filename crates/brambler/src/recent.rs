//! What you opened lately (agents and files), newest first, kept in `~/.config/bramble/recent.txt`
//! so Home can offer it again after a restart.

use gpui_kit::*;

use crate::view::{icon, ACCENT, FAINT, FG, MUTED, PANEL};
use crate::Brambler;

const MAX: usize = 8;

fn file() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".config/bramble/recent.txt")
}

/// `a<TAB>name` for an agent or shell, `f<TAB>path` for a file.
pub fn load() -> Vec<(char, String)> {
    std::fs::read_to_string(file())
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.split_once('\t').and_then(|(k, v)| Some((k.chars().next()?, v.to_string()))))
        .take(MAX)
        .collect()
}

/// Put `item` first, drop its older copy, keep MAX.
pub fn bump(list: &mut Vec<(char, String)>, kind: char, name: &str) {
    list.retain(|(k, n)| !(*k == kind && n == name));
    list.insert(0, (kind, name.to_string()));
    list.truncate(MAX);
}

impl Brambler {
    pub(crate) fn remember(&mut self, kind: char, name: &str) {
        bump(&mut self.recent, kind, name);
        let _ = std::fs::create_dir_all(file().parent().unwrap());
        let _ = std::fs::write(file(), self.recent.iter().map(|(k, n)| format!("{k}\t{n}\n")).collect::<String>());
    }

    /// The Home list: click one to open it again.
    pub(crate) fn recent_view(&self, cx: &mut Context<Self>) -> Option<Div> {
        let rows: Vec<&(char, String)> = self.recent.iter().filter(|(k, n)| *k != 'a' || self.tmux.iter().any(|t| &t.name == n)).collect();
        if rows.is_empty() {
            return None;
        }
        let mut col = div().flex().flex_col().gap(px(2.)).child(div().mb(px(8.)).text_size(px(11.)).text_color(rgb(FAINT)).child("RECENT"));
        for (i, (kind, name)) in rows.into_iter().enumerate() {
            let (kind, name) = (*kind, name.clone());
            let label = if kind == 'a' { crate::side::pretty_name(&name) } else { crate::tools::short_path(&name) };
            let go = name.clone();
            col = col.child(
                div()
                    .id(ElementId::Name(format!("rc{i}").into()))
                    .h(px(40.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .rounded(px(10.))
                    .cursor_pointer()
                    .hover(|d| d.bg(rgb(PANEL)))
                    .child(icon(match kind { 'f' => "file", 'w' => "folder-open", _ => "bot" }, 16., MUTED))
                    .child(div().flex_1().min_w_0().truncate().text_size(px(16.)).text_color(rgb(FG)).child(label))
                    .child(div().flex_none().text_size(px(12.)).text_color(rgb(ACCENT)).child(if kind == 'a' { "go" } else { "open" }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match kind {
                            'f' => this.show_file(go.clone()),
                            'w' => this.open_workspace(go.clone(), true),
                            _ => this.open_tmux(&go),
                        }
                        cx.notify();
                    })),
            );
        }
        Some(col)
    }
}

#[cfg(test)]
mod tests {
    use super::{bump, MAX};

    #[test]
    fn newest_first_no_duplicates_capped() {
        let mut l = vec![];
        for n in ["a", "b", "c"] {
            bump(&mut l, 'a', n);
        }
        bump(&mut l, 'a', "a");
        assert_eq!(l.iter().map(|x| x.1.as_str()).collect::<Vec<_>>(), ["a", "c", "b"]);
        for i in 0..20 {
            bump(&mut l, 'f', &format!("/x/{i}"));
        }
        assert_eq!(l.len(), MAX);
    }
}
