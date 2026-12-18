//! What you opened lately (agents and files), newest first, kept in `~/.config/bramble/recent.txt`
//! so Home can offer it again after a restart.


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
