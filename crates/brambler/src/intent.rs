//! The command line talks to the whole pack, not to one chat:
//!   `fix the flaky test`          a new hunt (own worktree, own branch)
//!   `@refactor add tests`         tell one agent (a busy one gets it when it goes idle)
//!   `@all stop and commit`        tell every agent
//!   `/best 3 make it faster`      three hunts race the same prompt, each in its own worktree
//!   `! git status`                run on the VM

#[derive(Debug, PartialEq, Clone)]
pub enum Intent {
    Hunt(String),
    Tell { to: String, text: String },
    All(String),
    Race { n: u8, text: String },
    Run(String),
    /// `at 07:30 task`: start it then, on the VM, even if the Mac sleeps.
    Later { h: u32, m: u32, text: String },
}

/// An agent by exact name, else by the only name that starts with or contains `q`.
pub fn pick<'a>(q: &str, names: &'a [String]) -> Result<&'a String, String> {
    if let Some(n) = names.iter().find(|n| n.eq_ignore_ascii_case(q)) {
        return Ok(n);
    }
    let q = q.to_lowercase();
    for hits in [names.iter().filter(|n| n.to_lowercase().starts_with(&q)).collect::<Vec<_>>(), names.iter().filter(|n| n.to_lowercase().contains(&q)).collect::<Vec<_>>()] {
        match hits.len() {
            0 => continue,
            1 => return Ok(hits[0]),
            _ => return Err(format!("@{q} could be {}", hits.iter().take(3).map(|s| s.as_str()).collect::<Vec<_>>().join(", "))),
        }
    }
    Err(format!("no agent matches @{q}"))
}

pub fn parse(text: &str, names: &[String]) -> Result<Intent, String> {
    let t = text.trim();
    if let Some(cmd) = t.strip_prefix('!') {
        let c = cmd.trim();
        return if c.is_empty() { Err("type a command after !".into()) } else { Ok(Intent::Run(c.into())) };
    }
    if let Some(rest) = t.strip_prefix("at ") {
        let (when, body) = rest.trim_start().split_once(char::is_whitespace).unwrap_or((rest, ""));
        if let Some((h, m)) = when.split_once(':').and_then(|(h, m)| Some((h.parse::<u32>().ok()?, m.parse::<u32>().ok()?))) {
            if h > 23 || m > 59 || body.trim().is_empty() {
                return Err("use: at 07:30 your task".into());
            }
            return Ok(Intent::Later { h, m, text: body.trim().into() });
        }
    }
    if let Some(rest) = t.strip_prefix("/best") {
        let rest = rest.trim_start();
        let (n, body) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let n: u8 = n.parse().map_err(|_| "use /best 3 your task".to_string())?;
        if !(2..=5).contains(&n) || body.trim().is_empty() {
            return Err("use /best 2 to 5, then the task".into());
        }
        return Ok(Intent::Race { n, text: body.trim().into() });
    }
    if let Some(rest) = t.strip_prefix('@') {
        let (who, body) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        if who.is_empty() {
            return Err("name an agent after @".into());
        }
        let body = body.trim();
        if who.eq_ignore_ascii_case("all") {
            return if body.is_empty() { Err("say what to tell everyone".into()) } else { Ok(Intent::All(body.into())) };
        }
        let name = pick(who, names)?.clone();
        return if body.is_empty() { Err(format!("say what to tell {name}")) } else { Ok(Intent::Tell { to: name, text: body.into() }) };
    }
    Ok(Intent::Hunt(t.into()))
}

#[cfg(test)]
mod tests {
    use super::{parse, Intent};

    fn names() -> Vec<String> {
        ["refactor", "herd-vm", "herd-site", "rc"].iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn the_grammar() {
        let n = names();
        assert_eq!(parse("fix it", &n), Ok(Intent::Hunt("fix it".into())));
        assert_eq!(parse("@ref add tests", &n), Ok(Intent::Tell { to: "refactor".into(), text: "add tests".into() }));
        assert_eq!(parse("@all commit", &n), Ok(Intent::All("commit".into())));
        assert_eq!(parse("/best 3 faster", &n), Ok(Intent::Race { n: 3, text: "faster".into() }));
        assert_eq!(parse("! git status", &n), Ok(Intent::Run("git status".into())));
        assert_eq!(parse("at 07:30 fix it", &n), Ok(Intent::Later { h: 7, m: 30, text: "fix it".into() }));
        assert!(parse("at 25:00 x", &n).is_err());
        assert_eq!(parse("at the door", &n), Ok(Intent::Hunt("at the door".into())));
        assert!(parse("@herd go", &n).is_err(), "ambiguous");
        assert!(parse("@zzz go", &n).is_err());
        assert!(parse("@rc", &n).is_err(), "nothing to say");
        assert!(parse("/best 9 x", &n).is_err());
        assert_eq!(parse("@rc hi", &n), Ok(Intent::Tell { to: "rc".into(), text: "hi".into() }));
    }
}
