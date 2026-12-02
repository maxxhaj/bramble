//! v29 auto-approve. Rules are Claude Code's own permission rules
//! (`Bash(cargo test:*)`, `Edit(src/**)`, `WebFetch(domain:docs.rs)`), stored
//! where Claude Code reads them: `<project>/.claude/settings.local.json`, or
//! `~/.claude/settings.json` for the global scope. Claude Code applies them
//! itself; the server also reads permission prompts off the screen and answers
//! the ones a rule covers (rules added while a session runs, other agents'
//! sessions), so they never reach the inbox. Manual approvals are logged to
//! suggest rules.

use anyhow::{Context, Result};
use bramble_proto::{PermRule, Policy, RuleAction};
use parking_lot::Mutex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}

fn state_dir() -> PathBuf {
    std::env::var_os("BRAMBLE_POLICY_DIR").map(PathBuf::from).unwrap_or_else(|| home().join(".local/state/bramble"))
}

fn settings_path(scope: &str) -> PathBuf {
    if scope.is_empty() {
        crate::accounts::dir("default").join("settings.json")
    } else {
        Path::new(scope).join(".claude/settings.local.json")
    }
}

fn read_json(p: &Path) -> Value {
    std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| json!({}))
}

fn rules_in(v: &Value) -> Vec<PermRule> {
    let mut out = vec![];
    for (key, action) in [("deny", RuleAction::Deny), ("ask", RuleAction::Ask), ("allow", RuleAction::Allow)] {
        if let Some(a) = v.pointer(&format!("/permissions/{key}")).and_then(|x| x.as_array()) {
            out.extend(a.iter().filter_map(|r| r.as_str()).map(|r| PermRule { rule: r.to_string(), action }));
        }
    }
    out
}

static AUTO: Mutex<Option<HashMap<String, bool>>> = Mutex::new(None);

fn auto_map() -> HashMap<String, bool> {
    let mut g = AUTO.lock();
    g.get_or_insert_with(|| serde_json::from_value(read_json(&state_dir().join("policy.json"))).unwrap_or_default()).clone()
}

fn auto_answer(scope: &str) -> bool {
    let m = auto_map();
    m.get(scope).or_else(|| m.get("")).copied().unwrap_or(true)
}

pub fn get(scope: &str) -> Policy {
    Policy { scope: scope.to_string(), rules: rules_in(&read_json(&settings_path(scope))), auto_answer: auto_answer(scope) }
}

pub fn set(p: &Policy) -> Result<Policy> {
    for r in &p.rules {
        parse_rule(&r.rule).with_context(|| format!("bad rule {:?}", r.rule))?;
    }
    if !p.scope.is_empty() && !Path::new(&p.scope).is_dir() {
        anyhow::bail!("{} is not a directory", p.scope);
    }
    let path = settings_path(&p.scope);
    let mut v = read_json(&path);
    if !v.is_object() {
        v = json!({});
    }
    let list = |a: RuleAction| -> Vec<Value> { p.rules.iter().filter(|r| r.action == a).map(|r| Value::String(r.rule.clone())).collect() };
    let perms = v.as_object_mut().unwrap().entry("permissions").or_insert_with(|| json!({}));
    if !perms.is_object() {
        *perms = json!({});
    }
    let o = perms.as_object_mut().unwrap();
    for (k, a) in [("allow", RuleAction::Allow), ("deny", RuleAction::Deny), ("ask", RuleAction::Ask)] {
        let l = list(a);
        if l.is_empty() {
            o.remove(k);
        } else {
            o.insert(k.into(), Value::Array(l));
        }
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    let tmp = path.with_extension("json.bramble-tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&v)? + "\n")?;
    std::fs::rename(&tmp, &path)?;
    {
        let mut m = auto_map();
        m.insert(p.scope.clone(), p.auto_answer);
        std::fs::create_dir_all(state_dir())?;
        std::fs::write(state_dir().join("policy.json"), serde_json::to_string_pretty(&m)?)?;
        *AUTO.lock() = Some(m);
    }
    crate::audit::log("policy", &format!("{} rules for {}", p.rules.len(), if p.scope.is_empty() { "global" } else { &p.scope }));
    Ok(get(&p.scope))
}

/// `Tool` or `Tool(spec)`.
fn parse_rule(r: &str) -> Option<(&str, Option<&str>)> {
    let r = r.trim();
    match r.find('(') {
        None => (!r.is_empty() && r.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')).then_some((r, None)),
        Some(i) => {
            let inner = r[i + 1..].strip_suffix(')')?;
            Some((&r[..i], Some(inner)))
        }
    }
}

/// `*` (and `**`) match anything, including `/`.
fn glob(pat: &str, s: &str) -> bool {
    let p: Vec<&str> = pat.split('*').collect();
    if p.len() == 1 {
        return pat == s;
    }
    let mut rest = s;
    if !rest.starts_with(p[0]) {
        return false;
    }
    rest = &rest[p[0].len()..];
    for (i, part) in p.iter().enumerate().skip(1) {
        if part.is_empty() {
            continue;
        }
        if i == p.len() - 1 {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(j) => rest = &rest[j + part.len()..],
            None => return false,
        }
    }
    true
}

/// A permission prompt read off the screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Prompt {
    /// Bash | Edit | Write | WebFetch
    pub tool: String,
    /// command, path or domain
    pub arg: String,
    pub yes: String,
    pub no: String,
}

fn clean(l: &str) -> &str {
    l.trim_matches(|c: char| c.is_whitespace() || c == '│')
}

pub fn parse_prompt(screen: &str) -> Option<Prompt> {
    let lines: Vec<&str> = screen.lines().collect();
    let ask = lines.iter().rposition(|l| clean(l).starts_with("Do you want to"))?;
    // the dialog starts at the last full-width rule above the question
    let top = lines[..ask].iter().rposition(|l| clean(l).starts_with("────")).map(|i| i + 1).unwrap_or(0);
    let body: Vec<&str> = lines[top..ask].iter().map(|l| clean(l)).filter(|l| !l.is_empty()).collect();
    let header = *body.first()?;
    let dashed: Vec<usize> = body.iter().enumerate().filter(|(_, l)| l.starts_with('╌')).map(|(i, _)| i).collect();
    let boxed = |a: usize, b: usize| body[a + 1..b].join(" ").trim().to_string();
    let (tool, arg) = match header {
        "Bash command" => {
            let [a, b, ..] = dashed[..] else { return None };
            ("Bash", boxed(a, b))
        }
        "Edit file" => ("Edit", body.get(1)?.to_string()),
        "Create file" | "Write file" | "Overwrite file" => ("Write", body.get(1)?.to_string()),
        "Fetch" => {
            let url = body.iter().find_map(|l| l.strip_prefix("url:"))?.trim();
            let host = url.split("://").nth(1).unwrap_or(url).split(['/', ':']).next().unwrap_or("").to_string();
            ("WebFetch", host)
        }
        _ => return None,
    };
    if arg.is_empty() {
        return None;
    }
    let opts = crate::inbox::options(&lines[ask..].join("\n"));
    let num = |o: &String| o.split('.').next().unwrap_or("").trim_start_matches(|c: char| !c.is_ascii_digit()).to_string();
    let label = |o: &String| o.split_once(". ").map(|x| x.1.trim().to_string()).unwrap_or_default();
    let yes = opts.iter().find(|o| label(o) == "Yes").map(num)?;
    let no = opts.iter().find(|o| label(o) == "No" || label(o).starts_with("No,")).map(num)?;
    Some(Prompt { tool: tool.into(), arg, yes, no })
}

fn rule_covers(rule: &str, p: &Prompt, cwd: &str) -> bool {
    let Some((tool, spec)) = parse_rule(rule) else { return false };
    let tool_ok = tool == p.tool || (tool == "Edit" && p.tool == "Write");
    if !tool_ok {
        return false;
    }
    let Some(spec) = spec else { return true };
    match p.tool.as_str() {
        "Bash" => match spec.strip_suffix(":*") {
            Some(pre) => p.arg == pre || p.arg.starts_with(&format!("{pre} ")),
            None => glob(spec, &p.arg),
        },
        "Edit" | "Write" => {
            let abs = if p.arg.starts_with('/') { p.arg.clone() } else { format!("{}/{}", cwd.trim_end_matches('/'), p.arg) };
            let rel = abs.strip_prefix(&format!("{}/", cwd.trim_end_matches('/'))).unwrap_or(&abs).to_string();
            if let Some(a) = spec.strip_prefix("//") {
                glob(&format!("/{a}"), &abs)
            } else if let Some(a) = spec.strip_prefix("~/") {
                glob(&format!("{}/{a}", home().display()), &abs)
            } else {
                glob(spec.trim_start_matches("./"), &rel)
            }
        }
        "WebFetch" => spec.strip_prefix("domain:").is_some_and(|d| p.arg == d || p.arg.ends_with(&format!(".{d}"))),
        _ => false,
    }
}

/// Split a shell command into its simple commands (`a && b | c; d`).
fn parts(cmd: &str) -> Vec<String> {
    let mut v = vec![cmd.to_string()];
    for sep in ["&&", "||", ";", "|"] {
        v = v.iter().flat_map(|s| s.split(sep).map(|x| x.trim().to_string()).collect::<Vec<_>>()).collect();
    }
    v.retain(|s| !s.is_empty());
    v
}

/// The decision for a prompt and the rule behind it: deny beats ask beats
/// allow, and a compound command is allowed only if every part is.
pub fn decide(rules: &[PermRule], p: &Prompt, cwd: &str) -> Option<(RuleAction, String)> {
    let pieces: Vec<Prompt> = if p.tool == "Bash" {
        parts(&p.arg).into_iter().map(|a| Prompt { arg: a, ..p.clone() }).collect()
    } else {
        vec![p.clone()]
    };
    let hit = |a: RuleAction, q: &Prompt| rules.iter().find(|r| r.action == a && rule_covers(&r.rule, q, cwd)).map(|r| r.rule.clone());
    for a in [RuleAction::Deny, RuleAction::Ask] {
        if let Some(r) = hit(a, p).or_else(|| pieces.iter().find_map(|q| hit(a, q))) {
            return Some((a, r));
        }
    }
    if pieces.len() <= 1 {
        return hit(RuleAction::Allow, p).map(|r| (RuleAction::Allow, r));
    }
    let all: Option<Vec<String>> = pieces.iter().map(|q| hit(RuleAction::Allow, q)).collect();
    all.filter(|v| !v.is_empty()).map(|v| (RuleAction::Allow, v.join(" + ")))
}

/// Project + global rules that apply in `cwd`.
fn rules_for(cwd: &str) -> (Vec<PermRule>, bool) {
    let mut out = vec![];
    let mut auto = auto_answer("");
    let mut d = Some(Path::new(cwd));
    while let Some(x) = d {
        let s = x.to_string_lossy();
        let local = read_json(&x.join(".claude/settings.local.json"));
        let shared = read_json(&x.join(".claude/settings.json"));
        if local.get("permissions").is_some() || shared.get("permissions").is_some() {
            out.extend(rules_in(&local));
            out.extend(rules_in(&shared));
            auto = auto_answer(&s);
            break;
        }
        if x.join(".git").exists() {
            break;
        }
        d = x.parent();
    }
    out.extend(rules_in(&read_json(&settings_path(""))));
    (out, auto)
}

/// Called for a session that just started waiting. If a rule decides the
/// prompt, answer it and return what was done (for an Info item).
pub fn auto(tmux: &str, cwd: &str, screen: &str) -> Option<String> {
    let p = parse_prompt(screen)?;
    let (rules, on) = rules_for(cwd);
    if !on {
        return None;
    }
    let (act, rule) = decide(&rules, &p, cwd)?;
    let key = match act {
        RuleAction::Allow => &p.yes,
        RuleAction::Deny => &p.no,
        RuleAction::Ask => return None,
    };
    crate::accounts::tmux(&["send-keys", "-t", &format!("={tmux}:"), key])?;
    let verb = if act == RuleAction::Allow { "allowed" } else { "denied" };
    crate::audit::log("auto-answer", &format!("{verb} {}({}) in {tmux} by {rule}", p.tool, p.arg));
    Some(format!("{verb} {}({}) · {rule}", p.tool, p.arg))
}

/// A person answered a prompt by hand: remember approvals for suggestions.
pub fn record(cwd: &str, screen: &str, choice: &str) {
    let Some(p) = parse_prompt(screen) else { return };
    if choice != p.yes {
        return;
    }
    let line = json!({"scope": cwd, "tool": p.tool, "arg": p.arg, "ts": crate::usage::now()});
    let _ = std::fs::create_dir_all(state_dir());
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(state_dir().join("approvals.jsonl")) {
        let _ = writeln!(f, "{line}");
    }
}

const TWO_WORD: &[&str] = &["git", "cargo", "npm", "pnpm", "yarn", "bun", "go", "uv", "pip", "docker", "kubectl", "make", "gh", "systemctl", "just"];

/// The rule a person would write for an approved call.
fn generalize(tool: &str, arg: &str) -> String {
    match tool {
        "Bash" => {
            let first = parts(arg).into_iter().next().unwrap_or_default();
            let w: Vec<&str> = first.split_whitespace().collect();
            match w.as_slice() {
                [a, b, ..] if TWO_WORD.contains(a) && !b.starts_with('-') => format!("Bash({a} {b}:*)"),
                [a, ..] => format!("Bash({a}:*)"),
                [] => "Bash".into(),
            }
        }
        "Edit" | "Write" => match arg.rsplit_once('/') {
            Some((dir, _)) if !dir.is_empty() && !arg.starts_with('/') => format!("Edit({dir}/**)"),
            _ => "Edit".into(),
        },
        "WebFetch" => format!("WebFetch(domain:{arg})"),
        t => t.to_string(),
    }
}

pub fn suggest(scope: &str) -> Vec<(PermRule, u32)> {
    let have = get(scope).rules;
    let mut n: HashMap<String, u32> = HashMap::new();
    if let Ok(f) = std::fs::File::open(state_dir().join("approvals.jsonl")) {
        for l in std::io::BufReader::new(f).lines().map_while(|l| l.ok()) {
            let Ok(v) = serde_json::from_str::<Value>(&l) else { continue };
            let s = v["scope"].as_str().unwrap_or("");
            if !scope.is_empty() && !s.starts_with(scope) {
                continue;
            }
            *n.entry(generalize(v["tool"].as_str().unwrap_or(""), v["arg"].as_str().unwrap_or(""))).or_default() += 1;
        }
    }
    let mut v: Vec<(PermRule, u32)> = n
        .into_iter()
        .filter(|(r, _)| !have.iter().any(|h| &h.rule == r))
        .map(|(rule, c)| (PermRule { rule, action: RuleAction::Allow }, c))
        .collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.rule.cmp(&b.0.rule)));
    v.truncate(20);
    v
}

#[cfg(test)]
mod t {
    use super::*;
    const BASH: &str = " Bash command\n Tip: auto mode handles these prompts for you — choose \"switch to auto mode\"\n below\n Write current epoch timestamp to stamp.txt\n╌╌╌╌╌╌╌╌╌╌\n date +%s > stamp.txt\n╌╌╌╌╌╌╌╌╌╌\n Do you want to proceed?\n ❯ 1. Yes\n   2. Yes, and always allow access to /x from\n      this project\n   3. Yes, and switch to auto mode · auto mode handles these prompts for you\n   4. No\n Esc to cancel · Tab to amend";
    const EDIT: &str = "● Update(note.txt)\n────────────────\n Edit file\n src/note.txt\n╌╌╌╌\n 1 -hello\n 1 +hi\n╌╌╌╌\n Do you want to make this edit to note.txt?\n ❯ 1. Yes\n   2. Yes, and switch to accept edits (auto-approve file edits and common file\n      commands) for this session (shift+tab)\n   3. No\n\n Esc to cancel · Tab to amend";
    const FETCH: &str = "────────\n Fetch\n Claude wants to fetch content from docs.rs\n╌╌╌\n url: https://docs.rs/\n prompt: What is it?\n╌╌╌\n Do you want to allow Claude to fetch this content?\n ❯ 1. Yes\n   2. Yes, and don't ask again for docs.rs\n   3. No, and tell Claude what to do differently (esc)";

    fn r(rule: &str, action: RuleAction) -> PermRule {
        PermRule { rule: rule.into(), action }
    }

    #[test]
    fn parses_real_prompts() {
        assert_eq!(parse_prompt(BASH), Some(Prompt { tool: "Bash".into(), arg: "date +%s > stamp.txt".into(), yes: "1".into(), no: "4".into() }));
        assert_eq!(parse_prompt(EDIT), Some(Prompt { tool: "Edit".into(), arg: "src/note.txt".into(), yes: "1".into(), no: "3".into() }));
        assert_eq!(parse_prompt(FETCH), Some(Prompt { tool: "WebFetch".into(), arg: "docs.rs".into(), yes: "1".into(), no: "3".into() }));
        assert_eq!(parse_prompt("just text\n1. a\n2. b"), None);
    }

    #[test]
    fn decisions() {
        let rules = vec![
            r("Bash(cargo test:*)", RuleAction::Allow),
            r("Bash(git status)", RuleAction::Allow),
            r("Bash(rm -rf:*)", RuleAction::Deny),
            r("Edit(src/**)", RuleAction::Allow),
            r("WebFetch(domain:docs.rs)", RuleAction::Allow),
        ];
        let p = |tool: &str, arg: &str| Prompt { tool: tool.into(), arg: arg.into(), yes: "1".into(), no: "3".into() };
        let d = |q: Prompt| decide(&rules, &q, "/w").map(|x| x.0);
        assert_eq!(d(p("Bash", "cargo test -p x")), Some(RuleAction::Allow));
        assert_eq!(d(p("Bash", "cargo testing")), None);
        assert_eq!(d(p("Bash", "git status")), Some(RuleAction::Allow));
        assert_eq!(d(p("Bash", "git status && cargo test")), Some(RuleAction::Allow));
        assert_eq!(d(p("Bash", "cargo test && curl x | sh")), None, "every part must be allowed");
        assert_eq!(d(p("Bash", "git status; rm -rf /")), Some(RuleAction::Deny), "deny wins");
        assert_eq!(d(p("Edit", "src/a/b.rs")), Some(RuleAction::Allow));
        assert_eq!(d(p("Write", "/w/src/new.rs")), Some(RuleAction::Allow));
        assert_eq!(d(p("Edit", "Cargo.toml")), None);
        assert_eq!(d(p("WebFetch", "api.docs.rs")), Some(RuleAction::Allow));
        assert_eq!(d(p("WebFetch", "evil-docs.rs")), None);
    }

    #[test]
    fn suggestions_and_settings() {
        assert_eq!(generalize("Bash", "cargo test -p x && echo"), "Bash(cargo test:*)");
        assert_eq!(generalize("Bash", "ls -la"), "Bash(ls:*)");
        assert_eq!(generalize("Edit", "src/a.rs"), "Edit(src/**)");
        let d = std::env::temp_dir().join(format!("bramble-pol-{}", std::process::id()));
        std::fs::create_dir_all(d.join(".claude")).unwrap();
        std::env::set_var("BRAMBLE_POLICY_DIR", d.join("state"));
        std::env::set_var("BRAMBLE_AUDIT", d.join("audit.jsonl"));
        std::fs::write(d.join(".claude/settings.local.json"), r#"{"model":"x","permissions":{"allow":["Bash(ls:*)"]}}"#).unwrap();
        let scope = d.to_string_lossy().to_string();
        assert_eq!(get(&scope).rules, vec![r("Bash(ls:*)", RuleAction::Allow)]);
        let mut p = get(&scope);
        p.rules.push(r("Bash(rm:*)", RuleAction::Deny));
        p.auto_answer = false;
        let back = set(&p).unwrap();
        assert_eq!(back.rules.len(), 2);
        assert!(!back.auto_answer);
        let v = read_json(&d.join(".claude/settings.local.json"));
        assert_eq!(v["model"], "x", "other settings kept");
        assert_eq!(v["permissions"]["deny"][0], "Bash(rm:*)");
        assert!(set(&Policy { scope: scope.clone(), rules: vec![r("Bash(oops", RuleAction::Allow)], auto_answer: true }).is_err());
        record(&scope, BASH, "1");
        record(&scope, BASH, "4");
        assert_eq!(suggest(&scope), vec![(r("Bash(date:*)", RuleAction::Allow), 1)]);
        std::fs::remove_dir_all(&d).ok();
    }
}
