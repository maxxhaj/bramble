//! v17: pull-request review through `gh` (the VM's own GitHub login).
//! Runs in the repo dir so gh picks the right remote.

use std::process::Command;

use anyhow::{bail, Context, Result};
use bramble_proto::{Pr, PrAction, PrCheck, PrComment};
use serde_json::Value;

const FIELDS: &str = "number,title,author,headRefName,baseRefName,isDraft,reviewDecision,statusCheckRollup,additions,deletions,mergeable,url,updatedAt";
const DIFF_CAP: usize = 4 << 20;

fn gh(dir: &std::path::Path, args: &[&str]) -> Result<String> {
    let o = Command::new("gh").args(args).current_dir(dir).env("GH_PROMPT_DISABLED", "1").env("NO_COLOR", "1").output().context("run gh")?;
    if !o.status.success() {
        let e = String::from_utf8_lossy(&o.stderr);
        bail!("{}", e.trim());
    }
    Ok(String::from_utf8_lossy(&o.stdout).into_owned())
}

fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// Roll up the checks to one word, like the GitHub badge.
fn rollup(v: &Value) -> String {
    let Some(a) = v.as_array() else { return String::new() };
    if a.is_empty() {
        return String::new();
    }
    let mut pending = false;
    for c in a {
        // CheckRun: status + conclusion; StatusContext: state.
        let concl = s(c, "conclusion").to_uppercase();
        let state = s(c, "state").to_uppercase();
        let status = s(c, "status").to_uppercase();
        if ["FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE"].contains(&concl.as_str()) || ["FAILURE", "ERROR"].contains(&state.as_str()) {
            return "fail".into();
        }
        if (!status.is_empty() && status != "COMPLETED") || state == "PENDING" || state == "EXPECTED" {
            pending = true;
        }
    }
    if pending { "pending" } else { "pass" }.into()
}

fn pr(v: &Value) -> Pr {
    let n = |k: &str| v.get(k).and_then(Value::as_u64).unwrap_or(0) as u32;
    Pr {
        number: n("number"),
        title: s(v, "title"),
        author: v.get("author").map(|a| s(a, "login")).unwrap_or_default(),
        head: s(v, "headRefName"),
        base: s(v, "baseRefName"),
        draft: v.get("isDraft").and_then(Value::as_bool).unwrap_or(false),
        review: s(v, "reviewDecision"),
        checks: v.get("statusCheckRollup").map(rollup).unwrap_or_default(),
        additions: n("additions"),
        deletions: n("deletions"),
        mergeable: s(v, "mergeable"),
        url: s(v, "url"),
        updated: s(v, "updatedAt"),
    }
}

pub fn list(repo: &str) -> Result<Vec<Pr>> {
    let dir = crate::gitops::root(repo)?;
    // Check rollups make this query heavy; GitHub's GraphQL sometimes 502s. Retry once.
    let args = ["pr", "list", "--state", "open", "--limit", "50", "--json", FIELDS];
    let out = match gh(&dir, &args) {
        Err(e) if e.to_string().contains("HTTP 50") => gh(&dir, &args)?,
        r => r?,
    };
    let v: Value = serde_json::from_str(&out)?;
    Ok(v.as_array().map(|a| a.iter().map(pr).collect()).unwrap_or_default())
}

pub struct Detail {
    pub pr: Pr,
    pub body: String,
    pub diff: String,
    pub diff_truncated: bool,
    pub checks: Vec<PrCheck>,
    pub comments: Vec<PrComment>,
}

pub fn get(repo: &str, number: u32) -> Result<Detail> {
    let dir = crate::gitops::root(repo)?;
    let n = number.to_string();
    let v: Value = serde_json::from_str(&gh(&dir, &["pr", "view", &n, "--json", &format!("{FIELDS},body,comments,reviews")])?)?;
    let mut diff = gh(&dir, &["pr", "diff", &n, "--color", "never"]).unwrap_or_else(|e| format!("(no diff: {e})"));
    let diff_truncated = diff.len() > DIFF_CAP;
    if diff_truncated {
        let mut cut = DIFF_CAP;
        while !diff.is_char_boundary(cut) {
            cut -= 1;
        }
        diff.truncate(cut);
    }
    // `gh pr checks` exits 8 while checks are pending and 1 when there are none; parse what it printed.
    let checks = Command::new("gh")
        .args(["pr", "checks", &n, "--json", "name,bucket,link"])
        .current_dir(&dir)
        .env("GH_PROMPT_DISABLED", "1")
        .output()
        .ok()
        .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .map(|c| PrCheck { name: s(c, "name"), state: s(c, "bucket"), url: s(c, "link") })
        .collect();
    let mut comments: Vec<PrComment> = Vec::new();
    let login = |c: &Value| c.get("author").map(|a| s(a, "login")).unwrap_or_default();
    for c in v.get("comments").and_then(Value::as_array).into_iter().flatten() {
        comments.push(PrComment { author: login(c), body: s(c, "body"), path: None, line: None, state: String::new(), created: s(c, "createdAt") });
    }
    for r in v.get("reviews").and_then(Value::as_array).into_iter().flatten() {
        let state = s(r, "state");
        if s(r, "body").is_empty() && state == "COMMENTED" {
            continue; // the line comments carry these
        }
        comments.push(PrComment { author: login(r), body: s(r, "body"), path: None, line: None, state, created: s(r, "submittedAt") });
    }
    // Line comments are only on the REST API.
    if let Ok(out) = gh(&dir, &["api", &format!("repos/{{owner}}/{{repo}}/pulls/{n}/comments?per_page=100")]) {
        if let Ok(Value::Array(a)) = serde_json::from_str::<Value>(&out) {
            for c in a {
                let line = c.get("line").or_else(|| c.get("original_line")).and_then(Value::as_u64).map(|l| l as u32);
                comments.push(PrComment {
                    author: c.get("user").map(|u| s(u, "login")).unwrap_or_default(),
                    body: s(&c, "body"),
                    path: Some(s(&c, "path")),
                    line,
                    state: String::new(),
                    created: s(&c, "created_at"),
                });
            }
        }
    }
    comments.sort_by(|a, b| a.created.cmp(&b.created));
    Ok(Detail { pr: pr(&v), body: s(&v, "body"), diff, diff_truncated, checks, comments })
}

pub fn act(repo: &str, number: u32, action: PrAction) -> Result<String> {
    let dir = crate::gitops::root(repo)?;
    let n = number.to_string();
    let out = match action {
        PrAction::Comment { body } => gh(&dir, &["pr", "comment", &n, "--body", &body])?,
        PrAction::Approve { body } => gh(&dir, &["pr", "review", &n, "--approve", "--body", &body])?,
        PrAction::RequestChanges { body } => {
            if body.trim().is_empty() {
                bail!("request changes needs a comment");
            }
            gh(&dir, &["pr", "review", &n, "--request-changes", "--body", &body])?
        }
        PrAction::LineComment { path, line, body } => {
            let head = gh(&dir, &["pr", "view", &n, "--json", "headRefOid", "-q", ".headRefOid"])?;
            gh(
                &dir,
                &[
                    "api", "-X", "POST",
                    &format!("repos/{{owner}}/{{repo}}/pulls/{n}/comments"),
                    "-f", &format!("body={body}"),
                    "-f", &format!("commit_id={}", head.trim()),
                    "-f", &format!("path={path}"),
                    "-F", &format!("line={line}"),
                    "-f", "side=RIGHT",
                    "-q", ".html_url",
                ],
            )?
        }
        PrAction::Checkout => gh(&dir, &["pr", "checkout", &n])?,
        PrAction::Merge { method } => {
            let flag = match method.as_str() {
                "squash" => "--squash",
                "rebase" => "--rebase",
                "merge" => "--merge",
                m => bail!("unknown merge method {m:?}"),
            };
            gh(&dir, &["pr", "merge", &n, flag, "--delete-branch"])?
        }
        PrAction::Close => gh(&dir, &["pr", "close", &n])?,
    };
    Ok(out.trim().to_string())
}
