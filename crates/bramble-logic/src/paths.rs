//! Paths as people say them (shared by the Mac and the phone).

/// A path as a person says it: the last two folders. `/home/herd/work/.wt/RegenDyna/presentation` -> `RegenDyna/presentation`.
pub fn short_path(p: &str) -> String {
    let parts: Vec<&str> = p.trim_end_matches('/').split('/').filter(|c| !c.is_empty() && !c.starts_with('.') && *c != "~").collect();
    let parts: Vec<&str> = match parts.as_slice() {
        ["home" | "Users", _, rest @ ..] => rest.to_vec(),
        all => all.to_vec(),
    };
    match parts.len() {
        0 => "~".into(),
        1 | 2 => parts.join("/"),
        n => parts[n - 2..].join("/"),
    }
}

/// Text with every absolute path inside it shortened (notifications, toasts, agent questions).
pub fn tidy(s: &str) -> String {
    s.split_inclusive(char::is_whitespace)
        .map(|tok| {
            let word = tok.trim_end();
            let tail = &tok[word.len()..];
            let core = word.trim_end_matches(|c: char| ".,:;)\"'".contains(c));
            let punct = &word[core.len()..];
            let lead = core.trim_start_matches(|c: char| "(\"'".contains(c));
            let open = &core[..core.len() - lead.len()];
            if (lead.starts_with('/') || lead.starts_with("~/")) && lead[1..].contains('/') {
                format!("{open}{}{punct}{tail}", short_path(lead))
            } else {
                tok.to_string()
            }
        })
        .collect()
}

/// `src/main.c:12:5:` or `./a.rs:7` as a compiler prints it: the file and the 1-based line.
pub fn file_ref(word: &str) -> Option<(String, u32)> {
    let w = word.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '\'' | '"' | '`' | ',' | ';'));
    let mut parts = w.splitn(3, ':');
    let path = parts.next()?;
    let line: u32 = parts.next()?.parse().ok()?;
    let ok = (path.contains('/') || path.contains('.')) && !path.is_empty() && !path.contains("//") && line > 0;
    ok.then(|| (path.to_string(), line))
}

#[cfg(test)]
mod tests {
    #[test]
    fn compiler_references() {
        use super::file_ref;
        assert_eq!(file_ref("src/main.c:12:5:"), Some(("src/main.c".into(), 12)));
        assert_eq!(file_ref("./a.rs:7"), Some(("./a.rs".into(), 7)));
        assert_eq!(file_ref("(foo.go:3:1)"), Some(("foo.go".into(), 3)));
        assert_eq!(file_ref("https://x.dev:8080/a"), None);
        assert_eq!(file_ref("12:30"), None);
        assert_eq!(file_ref("error:"), None);
    }

    use super::{short_path, tidy};

    #[test]
    fn paths_become_what_people_say() {
        assert_eq!(short_path("/home/herd/work/.wt/RegenDyna/presentation"), "RegenDyna/presentation");
        assert_eq!(short_path("~/work/herd-vm"), "work/herd-vm");
        assert_eq!(short_path("/home/herd/work"), "work");
        assert_eq!(tidy("Edit /home/herd/work/herd-vm/src/main.rs? (y/n)"), "Edit src/main.rs? (y/n)");
        assert_eq!(tidy("no paths here, a/b is fine"), "no paths here, a/b is fine");
    }
}

