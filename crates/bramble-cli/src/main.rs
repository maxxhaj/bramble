//! bramble: test/fallback client in a plain terminal.
//!
//!   bramble [--ssh HOST] ls
//!   bramble [--ssh HOST] new NAME [-- CMD ARGS..]
//!   bramble [--ssh HOST] peek ID [N]    print the screen once (N lines back in history)
//!   bramble [--ssh HOST] attach ID      live; ctrl+] detaches
//!   bramble [--ssh HOST] kill ID
//!
//! With --ssh it runs `ssh HOST brambled bridge` and speaks over its stdio.

use std::io::{Read, Write};

use anyhow::{bail, Context, Result};
use bramble_proto::{
    read_msg, write_msg, AgentKind, Block, ClientMsg, Member, Color, DeviceKind, Row, ServerMsg, Style,
    TaskAction, VERSION, PermRule, RuleAction,
};
use crossterm::style::{
    self as cs, Attribute, Print, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use crossterm::{cursor, execute, queue, terminal};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::sync::mpsc;

type Rd = Box<dyn AsyncRead + Unpin + Send>;
type Wr = Box<dyn AsyncWrite + Unpin + Send>;

fn device_key() -> Result<iroh::SecretKey> {
    let dir = std::path::PathBuf::from(std::env::var("HOME")?).join(".config/bramble");
    let p = dir.join("device.key");
    if let Ok(b) = std::fs::read(&p) {
        let b: [u8; 32] = b.as_slice().try_into().context("bad device.key")?;
        return Ok(iroh::SecretKey::from_bytes(&b));
    }
    std::fs::create_dir_all(&dir)?;
    let k = iroh::SecretKey::generate();
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&p)?
        .write_all(&k.to_bytes())?;
    Ok(k)
}

async fn connect(ssh: Option<&str>) -> Result<(Rd, Wr, Option<tokio::process::Child>)> {
    match ssh {
        Some(host) => {
            let mut child = tokio::process::Command::new("ssh")
                .args([
                    "-T",
                    "-o",
                    "ServerAliveInterval=5",
                    "-o",
                    "ServerAliveCountMax=2",
                    host,
                    "~/.local/bin/brambled bridge",
                ])
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .context("spawn ssh")?;
            let r = child.stdout.take().unwrap();
            let w = child.stdin.take().unwrap();
            Ok((Box::new(r), Box::new(w), Some(child)))
        }
        // BRAMBLE_QUIC=<server endpoint id>: dial over iroh QUIC with this
        // device's key (~/.config/bramble/device.key; pair its id on the VM).
        None if std::env::var("BRAMBLE_QUIC").is_ok() => {
            let server: iroh::EndpointId = std::env::var("BRAMBLE_QUIC")?
                .parse()
                .context("BRAMBLE_QUIC")?;
            let ep = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
                .secret_key(device_key()?)
                .bind()
                .await?;
            let conn = ep
                .connect(server, bramble_proto::ALPN)
                .await
                .context("quic connect")?;
            let (mut send, recv) = conn.open_bi().await?;
            // First connect from a new device: BRAMBLE_PAIR_TOKEN from `brambled pair-qr`.
            if let Ok(token) = std::env::var("BRAMBLE_PAIR_TOKEN") {
                bramble_proto::write_msg(&mut send, &ClientMsg::Pair { token, name: "cli".into() }).await?;
            }
            // Keep the endpoint and connection alive for the whole process.
            std::mem::forget((ep, conn));
            Ok((Box::new(recv), Box::new(send), None))
        }
        None => {
            let path = std::env::var("BRAMBLE_SOCKET")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|_| {
                    std::path::PathBuf::from(
                        std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into()),
                    )
                    .join("brambled.sock")
                });
            let s = tokio::net::UnixStream::connect(&path)
                .await
                .with_context(|| format!("connect {}", path.display()))?;
            let (r, w) = s.into_split();
            Ok((Box::new(r), Box::new(w), None))
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("card") && args.get(1).map(|s| s.as_str()) == Some("wait") { args.remove(1); args[0] = "card-wait".into(); }
    if args.first().map(|s| s.as_str()) == Some("card") && args.get(1).map(|s| s.as_str()) == Some("answer") { args.remove(1); args[0] = "card-answer".into(); }
    let mut ssh = None;
    if args.first().map(|s| s.as_str()) == Some("--ssh") {
        args.remove(0);
        ssh = Some(args.remove(0));
    }
    // device-id: this device's QUIC id, to pair on the VM with `brambled pair <id>`.
    if args.first().map(|s| s.as_str()) == Some("device-id") {
        println!("{}", device_key()?.public());
        return Ok(());
    }
    // forward VMPORT [LOCALPORT]: open the VM's 127.0.0.1:VMPORT here on
    // 127.0.0.1:LOCALPORT (default same) over QUIC (needs BRAMBLE_QUIC).
    if args.first().map(|s| s.as_str()) == Some("forward") {
        return forward(&args[1..]).await;
    }
    let (mut r, mut w, _child) = connect(ssh.as_deref()).await?;
    write_msg(
        &mut w,
        &ClientMsg::Hello {
            version: VERSION,
            device: "cli".into(),
            kind: DeviceKind::Cli,
        },
    )
    .await?;
    let cmd = args.first().cloned().unwrap_or_else(|| "ls".into());
    let id_arg = || -> Result<u32> { Ok(args.get(1).context("need session ID")?.parse()?) };
    match cmd.as_str() {
        "ls" => loop {
            match read_msg(&mut r).await? {
                Some(ServerMsg::Sessions(v)) => {
                    if v.is_empty() {
                        println!("no sessions");
                    }
                    for s in v {
                        let state = if !s.alive { "exited".to_string() } else { format!("{:?}", s.status).to_lowercase() };
                        println!("{:>3}  {:<16} {:<9} {}x{}  {}  {}", s.id, s.name, state, s.cols, s.rows, s.cwd, s.title);
                    }
                    return Ok(());
                }
                None => bail!("disconnected"),
                _ => {}
            }
        },
        "new" => {
            let name = args.get(1).cloned().unwrap_or_else(|| "shell".into());
            let cmdv: Vec<String> = args.iter().skip_while(|a| *a != "--").skip(1).cloned().collect();
            let cwd = if ssh.is_some() { None } else { std::env::current_dir().ok().map(|p| p.display().to_string()) };
            write_msg(&mut w, &ClientMsg::Spawn { name, cwd, cmd: cmdv }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Spawned { session }) => {
                        println!("{session}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!(e),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "kill" => {
            write_msg(&mut w, &ClientMsg::Kill { session: id_arg()? }).await?;
            write_msg(&mut w, &ClientMsg::Ping(1)).await?;
            loop {
                if let Some(ServerMsg::Pong(_)) | None = read_msg(&mut r).await? {
                    return Ok(());
                }
            }
        }
        "peek" => {
            let id = id_arg()?;
            // optional: peek ID OFFSET  (lines above the live bottom)
            let want: u32 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(0);
            write_msg(&mut w, &ClientMsg::Subscribe { session: id }).await?;
            if want > 0 {
                write_msg(&mut w, &ClientMsg::Scroll { session: id, offset: want }).await?;
            }
            let mut screen: Vec<String> = Vec::new();
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Frame(f)) => {
                        screen.resize(f.rows as usize, String::new());
                        for (i, row) in &f.changed {
                            screen[*i as usize] = row.text();
                        }
                        if f.offset != want.min(f.history) {
                            continue;
                        }
                        let mut lines = screen.clone();
                        while lines.last().is_some_and(|l| l.trim().is_empty()) {
                            lines.pop();
                        }
                        println!("{}", lines.join("\n"));
                        if want > 0 {
                            eprintln!("[offset {} of {} history lines]", f.offset, f.history);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!(e),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "attach" => attach(id_arg()?, r, w).await,
        // pairlink  one-time pairing link for a new device (v24)
        "pairlink" => {
            write_msg(&mut w, &ClientMsg::PairLink).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::PairLink { link, expires }) => { println!("{link} (expires {expires})"); return Ok(()); }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // accounts [label ID TEXT | switch TMUX ID | login ID | add ID [LABEL] | rm ID]  (v26)
        "accounts" => {
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let m = match a(1).as_str() {
                "" => ClientMsg::WatchAccounts(true),
                "label" => ClientMsg::AccountLabel { id: a(2), label: a(3) },
                "switch" => ClientMsg::AccountSwitch { tmux: a(2), to: a(3) },
                "login" => ClientMsg::AccountLogin { id: a(2) },
                "add" => ClientMsg::AccountAdd { id: a(2), label: a(3) },
                "rm" => ClientMsg::AccountRemove { id: a(2) },
                x => bail!("accounts: unknown {x}"),
            };
            let list = matches!(m, ClientMsg::WatchAccounts(_));
            write_msg(&mut w, &m).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::AccountList(v)) if list => {
                        for x in v {
                            println!("{}\t{}\t{}\t{}\tlogged_in={}\tlimited={}\t{}", x.id, x.label, x.email.unwrap_or_default(), x.plan.unwrap_or_default(), x.logged_in, x.limited, x.sessions.join(","));
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::AccountLoginUrl { url, tmux, .. }) => { println!("login url: {url}\n(paste the code in tmux {tmux})"); return Ok(()); }
                    Some(ServerMsg::AccountDone { ok, msg }) => {
                        println!("{msg}");
                        if !ok { bail!("failed"); }
                        if !matches!(a(1).as_str(), "login" | "add") { return Ok(()); }
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // usage  tokens + list-price $ per account and session (v28)
        "usage" => {
            write_msg(&mut w, &ClientMsg::WatchUsage(true)).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Usage(u)) => {
                        for a in &u.accounts {
                            println!(
                                "account {}\t5h ${:.2} ({} out)\t7d ${:.2}\twindow_ends={:?}\tlimited={:?}",
                                a.id, a.usd_5h, a.w5h.output, a.usd_7d, a.window_ends, a.limited_until
                            );
                        }
                        for s in &u.sessions {
                            println!("{}\t{}\t{}\t${:.2}\tctx {}k\t{}", s.name, s.account, s.model, s.usd, s.context / 1000, s.cwd);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // inbox [reply ID TEXT | dismiss ID(0=all)]  (v28)
        "inbox" => {
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let m = match a(1).as_str() {
                "" => ClientMsg::WatchInbox(true),
                "reply" => ClientMsg::InboxReply { id: a(2).parse()?, text: args.get(3..).map(|x| x.join(" ")).unwrap_or_default() },
                "dismiss" => ClientMsg::InboxDismiss { id: a(2).parse()? },
                x => bail!("inbox: unknown {x}"),
            };
            let dismiss = matches!(m, ClientMsg::InboxDismiss { .. });
            write_msg(&mut w, &m).await?;
            if dismiss {
                write_msg(&mut w, &ClientMsg::WatchInbox(true)).await?;
            }
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Inbox(v)) => {
                        for i in v {
                            println!("#{}\t{:?}\t{}\t{}\t{}", i.id, i.kind, i.title, i.tmux.unwrap_or_default(), i.options.join(" | "));
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Done { what }) => { println!("{what}"); return Ok(()); }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // policy [DIR] [allow|deny|ask RULE | rm RULE | auto on|off | suggest]  (v29)
        // DIR "-" or omitted = global (~/.claude/settings.json)
        "policy" => {
            let mut rest: Vec<String> = args[1..].to_vec();
            let scope = match rest.first().map(|s| s.as_str()) {
                Some(x) if x == "-" => { rest.remove(0); String::new() }
                Some(x) if x.starts_with('/') || x.starts_with('.') || x.starts_with('~') => {
                    let x = rest.remove(0);
                    std::fs::canonicalize(&x).map(|p| p.to_string_lossy().to_string()).unwrap_or(x)
                }
                _ => String::new(),
            };
            let verb = rest.first().cloned().unwrap_or_default();
            let arg = rest.get(1..).map(|x| x.join(" ")).unwrap_or_default();
            let first = if verb == "suggest" { ClientMsg::SuggestRules { scope: scope.clone() } } else { ClientMsg::GetPolicy { scope: scope.clone() } };
            write_msg(&mut w, &first).await?;
            let mut sent = false;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::RuleSuggestions { rules, .. }) => {
                        for (r, n) in rules { println!("{n}x\t{}", r.rule); }
                        return Ok(());
                    }
                    Some(ServerMsg::Policy(mut p)) => {
                        if !sent && !verb.is_empty() {
                            match verb.as_str() {
                                "allow" | "deny" | "ask" => {
                                    let action = match verb.as_str() { "allow" => RuleAction::Allow, "deny" => RuleAction::Deny, _ => RuleAction::Ask };
                                    p.rules.retain(|r| r.rule != arg);
                                    p.rules.push(PermRule { rule: arg.clone(), action });
                                }
                                "rm" => p.rules.retain(|r| r.rule != arg),
                                "auto" => p.auto_answer = arg != "off",
                                x => bail!("policy: unknown {x}"),
                            }
                            write_msg(&mut w, &ClientMsg::SetPolicy(p)).await?;
                            sent = true;
                            continue;
                        }
                        println!("scope {}\tauto_answer {}", if p.scope.is_empty() { "global" } else { &p.scope }, p.auto_answer);
                        for r in p.rules { println!("{:?}\t{}", r.action, r.rule); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // audit [N]  (v29)
        "audit" => {
            let n = args.get(1).and_then(|x| x.parse().ok()).unwrap_or(30);
            write_msg(&mut w, &ClientMsg::GetAudit { before: 0, limit: n }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Audit(v)) => {
                        for e in v { println!("{}\t{}\t{}\t{}", e.ts, if e.device.is_empty() { "server" } else { &e.device }, e.action, e.detail); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // push [off | test | ENDPOINT P256DH AUTH [quiet FROM TO]]  (v30)
        // show FILE: open it on every connected screen (v32)
        "show" => {
            let f = args.get(1).context("usage: bramble show FILE")?;
            let path = std::fs::canonicalize(f).map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|_| f.clone());
            write_msg(&mut w, &ClientMsg::Show { path }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Show { url, .. }) => {
                        println!("{url}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // ---- v33
        // ext: the VM's extension library
        "ext" => {
            write_msg(&mut w, &ClientMsg::ExtList).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Ext { exts }) => {
                        if exts.is_empty() { println!("no extensions in ~/.config/bramble/ext"); }
                        for e in exts {
                            let n = e.toml.lines().filter(|l| l.trim_start().starts_with("[[")).count();
                            println!("{:<20} {n} entries", e.name);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // beam: list the drop folder (~/beam)
        "beam" => {
            write_msg(&mut w, &ClientMsg::BeamList).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Beam { dir, files }) => {
                        println!("{dir}");
                        for f in files { println!("  {:>10}  {}  {}", f.size, f.mtime, f.name); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // cp-branch ID NAME: a branch with the files of checkpoint ID
        // rails: `bramble rails` lists; `bramble rails TMUX "rule" ...` sets; `bramble rails TMUX` clears
        "rails" => {
            let set = args.get(1).is_some();
            if let Some(tmux) = args.get(1) {
                write_msg(&mut w, &ClientMsg::SetRails { tmux: tmux.clone(), rules: args[2..].to_vec() }).await?;
            }
            let mut skip = set; // the Hello-time list comes first; wait for the update
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Rails(v)) if !skip => {
                        if v.is_empty() { println!("no rails"); }
                        for s in v {
                            println!("{}", s.tmux);
                            for r in s.rules { println!("  - {r}"); }
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Rails(_)) => skip = false,
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "cp-branch" => {
            let id: u64 = args.get(1).context("usage: bramble cp-branch ID NAME")?.parse()?;
            let name = args.get(2).context("usage: bramble cp-branch ID NAME")?.clone();
            write_msg(&mut w, &ClientMsg::CheckpointBranch { id, name }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::CheckpointDone { ok, msg }) => {
                        println!("{msg}");
                        if !ok { bail!("failed"); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // card ask QUESTION [-o OPTION]... [--title T] [--no-free] [--no-wait]
        // card diff [DIR] [--note TEXT] [-o OPTION]... [--no-wait]
        // Puts a card on every screen and (by default) waits for the answer, printed on stdout.
        "card" => {
            let sub = args.get(1).cloned().unwrap_or_default();
            let mut opts = vec![];
            let mut items = vec![];
            let (mut title, mut note, mut free, mut wait) = (None, String::new(), true, true);
            let mut pos = vec![];
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "-o" | "--option" => { i += 1; opts.push(args.get(i).cloned().context("-o needs a value")?); }
                    "-i" | "--item" => { i += 1; items.push(args.get(i).cloned().context("-i needs a value")?); }
                    "--title" => { i += 1; title = args.get(i).cloned(); }
                    "--note" => { i += 1; note = args.get(i).cloned().unwrap_or_default(); }
                    "--no-free" => free = false,
                    "--no-wait" => wait = false,
                    x => pos.push(x.to_string()),
                }
                i += 1;
            }
            let from = std::env::var("BRAMBLE_FROM").ok().or_else(|| {
                std::env::var_os("TMUX")?;
                let o = std::process::Command::new("tmux").args(["display", "-p", "#S"]).output().ok()?;
                Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty())
            }).unwrap_or_else(|| "cli".into());
            let body = match sub.as_str() {
                "ask" => {
                    let text = pos.join(" ");
                    if text.trim().is_empty() { bail!("usage: bramble card ask QUESTION [-o OPTION]..."); }
                    title.get_or_insert_with(|| text.lines().next().unwrap_or("").chars().take(80).collect());
                    bramble_proto::CardBody::Question { text, options: opts, free }
                }
                "diff" => {
                    let d = pos.first().cloned().unwrap_or_else(|| ".".into());
                    let dir = std::fs::canonicalize(&d)?.to_string_lossy().into_owned();
                    title.get_or_insert_with(|| format!("look at this diff ({})", dir.rsplit('/').next().unwrap_or("")));
                    bramble_proto::CardBody::Diff { dir, note, files: vec![], options: opts }
                }
                // plan: items are "-i TEXT"; prefix "[x] " done, "[~] " in progress
                "plan" => {
                    let text = pos.join(" ");
                    if items.is_empty() { bail!("usage: bramble card plan [TEXT] -i ITEM [-i ITEM]..."); }
                    title.get_or_insert_with(|| if text.trim().is_empty() { "plan".into() } else { text.lines().next().unwrap_or("").chars().take(80).collect() });
                    let items = items
                        .into_iter()
                        .map(|t| {
                            let (state, t) = if let Some(r) = t.strip_prefix("[x] ") { ("completed", r) } else if let Some(r) = t.strip_prefix("[~] ") { ("in_progress", r) } else { ("pending", t.as_str()) };
                            bramble_proto::PlanItem { text: t.to_string(), state: state.into() }
                        })
                        .collect();
                    bramble_proto::CardBody::Plan { text, items }
                }
                _ => bail!("usage: bramble card ask QUESTION [-o OPT]... | card diff [DIR] [--note TEXT] | card plan [TEXT] -i ITEM..."),
            };
            let id = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos() as u64;
            let card = bramble_proto::AskCard { id, from, title: title.unwrap_or_default(), body, at: 0 };
            write_msg(&mut w, &ClientMsg::PostCard(card)).await?;
            let mut seen = false;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Card(c)) if c.id == id && !wait => { println!("card {id} posted"); return Ok(()); }
                    Some(ServerMsg::Card(c)) if c.id == id && !seen => { seen = true; eprintln!("card {id} is on every screen; waiting for the answer"); }
                    Some(ServerMsg::CardAnswered { id: got, answer, by }) if got == id => {
                        if answer.is_empty() { eprintln!("dismissed on {by}"); std::process::exit(2); }
                        eprintln!("answered on {by}");
                        println!("{answer}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => { eprintln!("lost the connection; card {id} is still open. wait again with: bramble card wait {id}"); std::process::exit(3) }
                    _ => {}
                }
            }
        }
        // card-wait is `card wait ID`, routed here so the posting code above stays simple
        "card-answer" => {
            // bramble card answer ID TEXT  (empty TEXT dismisses)
            let id: u64 = args.get(1).and_then(|s| s.parse().ok()).context("bramble card answer ID TEXT")?;
            write_msg(&mut w, &ClientMsg::CardAnswer { id, answer: args.get(2).cloned().unwrap_or_default() }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::CardAnswered { id: got, .. }) if got == id => { println!("card {id} answered"); return Ok(()); }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "card-wait" => {
            let id: u64 = args.get(1).and_then(|s| s.parse().ok()).context("usage: bramble card wait ID")?;
            let mut open = false;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Card(c)) if c.id == id => open = true,
                    // Rails comes right after the open cards in the welcome burst
                    Some(ServerMsg::Rails(_)) if !open => { eprintln!("card {id} is not open (answered or dismissed already)"); std::process::exit(4) }
                    Some(ServerMsg::CardAnswered { id: got, answer, by }) if got == id => {
                        if answer.is_empty() { eprintln!("dismissed on {by}"); std::process::exit(2); }
                        eprintln!("answered on {by}");
                        println!("{answer}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => { eprintln!("lost the connection; card {id} is still open. wait again with: bramble card wait {id}"); std::process::exit(3) }
                    _ => {}
                }
            }
        }
        // at                         list scheduled jobs
        // at rm ID                   drop one
        // at WHEN tell TMUX TEXT...
        // at WHEN run CMD...         (runs in the current directory)
        // at WHEN task REPO TITLE -- PROMPT... [--agy]
        // WHEN is anything `date -d` understands ("02:00", "tomorrow 7am", "+2 hours") or unix seconds.
        "at" => {
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let m = match a(1).as_str() {
                "" | "ls" => ClientMsg::ListSchedules,
                "done" => ClientMsg::ListDone,
                "rm" => ClientMsg::Unschedule { id: a(2).parse().context("at rm ID")? },
                when => {
                    let at: u64 = match when.parse() {
                        Ok(t) => t,
                        Err(_) => {
                            let o = std::process::Command::new("date").args(["-d", when, "+%s"]).output()?;
                            if !o.status.success() { bail!("can't read the time {when:?}"); }
                            let mut t: u64 = String::from_utf8_lossy(&o.stdout).trim().parse()?;
                            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs();
                            // a bare clock time already past today means tomorrow
                            if t < now && when.contains(':') && !when.contains(' ') { t += 86400; }
                            t
                        }
                    };
                    let rest: Vec<String> = args.iter().skip(3).cloned().collect();
                    let job = match a(2).as_str() {
                        "tell" => bramble_proto::Job::Tell { tmux: a(3), text: rest[1.min(rest.len())..].join(" ") },
                        "run" => bramble_proto::Job::Run { cwd: std::env::current_dir()?.to_string_lossy().into_owned(), cmd: rest.join(" ") },
                        "task" => {
                            let repo = std::fs::canonicalize(a(3)).map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|_| a(3));
                            let prompt: Vec<String> = args.iter().skip_while(|x| *x != "--").skip(1).filter(|x| *x != "--agy").cloned().collect();
                            let kind = if args.iter().any(|x| x == "--agy") { AgentKind::Agy } else { AgentKind::Claude };
                            bramble_proto::Job::Task { repo, title: a(4), prompt: prompt.join(" "), kind }
                        }
                        _ => bail!("usage: bramble at WHEN tell TMUX TEXT | run CMD | task REPO TITLE -- PROMPT"),
                    };
                    ClientMsg::Schedule { at, job }
                }
            };
            write_msg(&mut w, &m).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Schedules(v)) => {
                        if v.is_empty() { println!("nothing scheduled"); }
                        for s in v {
                            let when = std::process::Command::new("date").args(["-d", &format!("@{}", s.at), "+%a %H:%M"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
                            let what = match s.job {
                                bramble_proto::Job::Task { title, repo, .. } => format!("task \"{title}\" in {repo}"),
                                bramble_proto::Job::Tell { tmux, text } => format!("tell {tmux}: {}", text.chars().take(60).collect::<String>()),
                                bramble_proto::Job::Run { cwd, cmd } => format!("run `{cmd}` in {cwd}"),
                            };
                            println!("#{:<3} {when:<10} {what}  (by {})", s.id, s.by);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::JobsDone(v)) => {
                        if v.is_empty() { println!("no finished jobs"); }
                        for d in v.iter().take(20) {
                            println!("#{:<3} {} {}", d.id, if d.ok { "ok    " } else { "FAILED" }, d.what);
                            for l in d.tail.lines().rev().take(3).collect::<Vec<_>>().into_iter().rev() { println!("       {l}"); }
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // auto [on|off] [RUN|clear RUN]: server-side auto-allow of plain permission questions (v41)
        "auto" => {
            let (run, on) = match (args.get(1).map(|s| s.as_str()), args.get(2)) {
                (None, _) => (None, None),
                (Some("on"), r) => (r.map(|r| r.parse::<u32>()).transpose()?, Some(true)),
                (Some("off"), r) => (r.map(|r| r.parse::<u32>()).transpose()?, Some(false)),
                (Some("clear"), Some(r)) => (Some(r.parse::<u32>()?), None),
                _ => bail!("usage: bramble auto [on|off] [RUN] | bramble auto clear RUN"),
            };
            if args.len() > 1 {
                write_msg(&mut w, &ClientMsg::SetAuto { run, on: if run.is_none() { on.or(Some(false)) } else { on } }).await?;
            }
            // the server sends Auto on connect; after a SetAuto, skip that first one and wait for the update
            let mut skip = args.len() > 1;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Auto { .. }) if skip => skip = false,
                    Some(ServerMsg::Auto { all, runs }) => {
                        println!("auto-allow for all runs: {}", if all { "ON" } else { "off" });
                        for (id, v) in runs { println!("  run {id}: {}", if v { "on" } else { "off" }); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!(e),
                    Some(_) => {}
                    None => bail!("connection closed"),
                }
            }
        }
        // mode RUN default|acceptEdits|plan|bypassPermissions: Claude Code permission mode of a live run (v40)
        "mode" => {
            let run: u32 = args.get(1).and_then(|s| s.parse().ok()).context("usage: bramble mode RUN default|acceptEdits|plan|bypassPermissions")?;
            let mode = args.get(2).cloned().context("usage: bramble mode RUN default|acceptEdits|plan|bypassPermissions")?;
            write_msg(&mut w, &ClientMsg::SetMode { run, mode }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::ModeSet { run: id, mode, ok, msg }) if id == run => {
                        if ok { println!("run {run}: {mode}"); return Ok(()); }
                        bail!("run {run}: {msg}");
                    }
                    Some(ServerMsg::Error(e)) => bail!(e),
                    Some(_) => {}
                    None => bail!("connection closed"),
                }
            }
        }
        // digest [SINCE_UNIX] [--raw]: the morning card as text
        "digest" => {
            let since = args.get(1).and_then(|s| s.parse().ok()).unwrap_or(0);
            write_msg(&mut w, &ClientMsg::Digest { since }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Digest(d)) => {
                        if args.iter().any(|a| a == "--raw") { println!("{d:#?}"); return Ok(()); }
                        println!("{}", d.headline);
                        for t in &d.tasks { println!("  task #{} {:?} {} ({}) +{} -{}", t.id, t.state, t.title, t.repo, t.added, t.removed); }
                        for j in &d.done { println!("  job #{} {} {}", j.id, if j.ok { "ok" } else { "FAILED" }, j.what); }
                        for n in &d.needs_you { println!("  needs you: {n}"); }
                        for f in &d.dropped { println!("  dropped: {f}"); }
                        println!("  {} open cards, {} jobs pending", d.cards, d.pending);
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "mesh" => {
            // bramble mesh                       peers + recent mail
            // bramble mesh send PEER TEXT [--kind K] [--context C] [--task T]
            let flag = |n: &str| args.iter().position(|a| a == n).and_then(|i| args.get(i + 1)).cloned().unwrap_or_default();
            // bramble mesh invite | join CODE | leave PEER
            match args.get(1).map(|s| s.as_str()) {
                Some("invite") => write_msg(&mut w, &ClientMsg::MeshInvite).await?,
                Some("join") => write_msg(&mut w, &ClientMsg::MeshJoin { code: args.get(2).cloned().unwrap_or_default() }).await?,
                Some("leave") => write_msg(&mut w, &ClientMsg::MeshLeave { peer: args.get(2).cloned().unwrap_or_default() }).await?,
                _ => {}
            }
            if matches!(args.get(1).map(|s| s.as_str()), Some("invite" | "join" | "leave")) {
            } else if args.get(1).map(|s| s.as_str()) == Some("send") {
                let (Some(peer), Some(text)) = (args.get(2), args.get(3)) else { bail!("bramble mesh send PEER TEXT [--kind chat|handoff|status|result] [--context C] [--task T]") };
                write_msg(&mut w, &ClientMsg::MeshSend { peer: peer.clone(), text: text.clone(), kind: flag("--kind"), context: flag("--context"), task: flag("--task") }).await?;
            } else {
                write_msg(&mut w, &ClientMsg::Mesh).await?;
            }
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::MeshCode { code }) => { println!("{code}"); return Ok(()); }
                    Some(ServerMsg::Notify { title, body, .. }) if title == "mesh" => println!("{body}"),
                    Some(ServerMsg::Mesh(v)) => {
                        if !v.up { println!("mesh not set up here (no peers.json)"); return Ok(()); }
                        let peers: Vec<String> = v.peers.iter().map(|p| format!("{} ({})", p.name, p.ip)).collect();
                        println!("peers: {}", if peers.is_empty() { "none yet".into() } else { peers.join(", ") });
                        for m in v.recent.iter().take(15).rev() {
                            let who = if m.from == "you" { format!("you → {}", m.to) } else { m.from.clone() };
                            let extra = m.brief.as_ref().map(|b| format!(" [{b}]")).unwrap_or_default() + &m.link.as_ref().map(|l| format!(" {l}")).unwrap_or_default();
                            println!("  {}{} {} ({}): {}{}", if m.unread { "● " } else { "" }, who, m.kind, m.context, m.text.lines().next().unwrap_or(""), extra);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "vault" => {
            // bramble vault                      modules + key names (no values)
            // bramble vault get MODULE KEY | set MODULE KEY (value from stdin) | rm MODULE KEY
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let m = match a(1).as_str() {
                "get" => ClientMsg::VaultGet { module: a(2), key: a(3) },
                "set" => {
                    let mut v = String::new();
                    std::io::stdin().read_line(&mut v)?;
                    ClientMsg::VaultSet { module: a(2), key: a(3), value: v.trim_end_matches(['\n', '\r']).to_string() }
                }
                "rm" => ClientMsg::VaultDelete { module: a(2), key: a(3) },
                _ => ClientMsg::VaultList,
            };
            write_msg(&mut w, &m).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Vault(v)) => {
                        for m in v { println!("{:<10} {:<28} {}", m.group, m.name, m.keys.join(" ")); }
                        return Ok(());
                    }
                    Some(ServerMsg::VaultValue { value, .. }) => { println!("{value}"); return Ok(()); }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "snap" => {
            // bramble snap PORT|URL [-o FILE.png]   screenshot through the server's headless Chromium
            let Some(target) = args.get(1).cloned() else { bail!("bramble snap PORT|URL [-o FILE.png]") };
            let out = args.iter().position(|a| a == "-o").and_then(|i| args.get(i + 1)).cloned().unwrap_or_else(|| "snap.png".into());
            write_msg(&mut w, &ClientMsg::Snap { target }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::SnapPng { png, .. }) => {
                        std::fs::write(&out, &png)?;
                        println!("{out} ({} KB)", png.len() / 1024);
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "reap" => {
            // bramble reap          what the reaper would kill now (dry run)
            // bramble reap --now    kill it
            let now = args.get(1).map(|s| s == "--now").unwrap_or(false);
            write_msg(&mut w, &ClientMsg::Reap { dry_run: !now }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Reaped(v)) => {
                        if v.is_empty() { println!("nothing to clean"); }
                        for i in v { println!("{}{:<28} {:<10} idle {} min", if now { "killed " } else { "" }, i.name, i.why, i.idle_mins); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "project" => {
            // bramble project new NAME [--no-git]
            let name = args.get(2).cloned().unwrap_or_default();
            if args.get(1).map(|s| s.as_str()) != Some("new") || name.is_empty() { bail!("usage: bramble project new NAME [--no-git]"); }
            let git = !args.iter().any(|a| a == "--no-git");
            write_msg(&mut w, &ClientMsg::ProjectNew { name, git }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::ProjectDone { path }) => { println!("{path}"); return Ok(()); }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "push" => {
            let m = match args.get(1).map(|s| s.as_str()) {
                None => ClientMsg::GetPush,
                Some("test") => ClientMsg::TestPush,
                Some("off") => ClientMsg::SetPush(Default::default()),
                Some(ep) => ClientMsg::SetPush(bramble_proto::PushConfig {
                    endpoint: ep.into(),
                    p256dh: args.get(2).cloned().unwrap_or_default(),
                    auth: args.get(3).cloned().unwrap_or_default(),
                    quiet_from: args.get(5).and_then(|x| x.parse().ok()).unwrap_or(0),
                    quiet_to: args.get(6).and_then(|x| x.parse().ok()).unwrap_or(0),
                    ..Default::default()
                }),
            };
            write_msg(&mut w, &m).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Push(c)) => {
                        if c.endpoint.is_empty() { println!("push off") } else { println!("push → {}  kinds {:?}  quiet {}-{}", c.endpoint, c.kinds, c.quiet_from, c.quiet_to) }
                        return Ok(());
                    }
                    Some(ServerMsg::PushResult { ok, msg }) => {
                        println!("{} {msg}", if ok { "ok" } else { "FAILED" });
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // recordings | replay TMUX [SECS_AGO [SPEED]] | since [SECS_AGO]  (v29)
        "recordings" | "replay" | "since" => {
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs() as i64;
            let ago = |i: usize, d: i64| args.get(i).and_then(|x| x.parse::<i64>().ok()).unwrap_or(d);
            let m = match args[0].as_str() {
                "recordings" => ClientMsg::ListRecordings,
                "since" => ClientMsg::Since { ts: now - ago(1, 3600) },
                _ => ClientMsg::Replay {
                    tmux: args.get(1).cloned().unwrap_or_default(),
                    from: now - ago(2, 300),
                    to: 0,
                    speed: args.get(3).and_then(|x| x.parse().ok()).unwrap_or(0.0),
                },
            };
            write_msg(&mut w, &m).await?;
            let mut out = std::io::stdout();
            // BRAMBLE_REPLAY_STATS=1: count frames instead of printing them
            let stats = std::env::var_os("BRAMBLE_REPLAY_STATS").is_some();
            let (mut nframes, mut bytes, mut last_t, mut mono) = (0u32, 0usize, 0u32, true);
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Recordings(v)) => {
                        for x in v { println!("{}	{}s	{}KB	{}x{}", x.tmux, x.end - x.start, x.bytes / 1024, x.cols, x.rows); }
                        return Ok(());
                    }
                    Some(ServerMsg::Since { items, .. }) => {
                        for i in items {
                            println!("{}	{:?}	{} turns	{} files	${:.2}	{}", i.tmux, i.state, i.turns, i.files, i.usd, i.last_prompt);
                            for l in i.last_lines.lines() { println!("    {l}"); }
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::ReplayFrame { data, t_ms, .. }) => {
                        use std::io::Write;
                        if stats {
                            nframes += 1;
                            mono &= t_ms >= last_t;
                            last_t = t_ms;
                            bytes += data.len();
                        } else {
                            out.write_all(&data)?;
                            out.flush()?;
                        }
                    }
                    Some(ServerMsg::ReplayStart { cols, rows, .. }) if stats => println!("start {cols}x{rows}"),
                    Some(ServerMsg::ReplayResize { t_ms, cols, rows, .. }) if stats => println!("resize at {t_ms}ms -> {cols}x{rows}"),
                    Some(ServerMsg::ReplayEnd { .. }) => {
                        if stats {
                            println!("{nframes} frames, {bytes} bytes, last t_ms {last_t}, t_ms increasing: {mono}");
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // checkpoints TMUX | rewind ID [code|chat|both]  (v28)
        "checkpoints" | "rewind" => {
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let m = if a(0) == "checkpoints" {
                ClientMsg::ListCheckpoints { tmux: a(1) }
            } else {
                let what = a(2);
                ClientMsg::RestoreCheckpoint {
                    id: a(1).parse()?,
                    code: what.is_empty() || what == "code" || what == "both",
                    chat: what == "chat" || what == "both",
                }
            };
            write_msg(&mut w, &m).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Checkpoints { list, .. }) => {
                        for c in list {
                            println!("#{}\t{}\t{} files\tchat={}\t{}\t{}", c.id, c.ts, c.files, c.chat, &c.snap[..c.snap.len().min(9)], c.prompt.replace('\n', " "));
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::CheckpointDone { ok, msg }) => {
                        println!("{msg}");
                        if !ok { bail!("failed"); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // view NAME  attach a tmux session as a size-ignored viewer (v23)
        "view" => {
            let name = args.get(1).context("view NAME")?.clone();
            write_msg(&mut w, &ClientMsg::AttachTmuxView { name, ignore_size: true }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Spawned { session }) => { println!("{session}"); return Ok(()); }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // sys procs|units|journal UNIT [N]|dir PATH|cat PATH|signal PID TERM|KILL|STOP|CONT [force]|unit NAME start|stop|restart
        "sys" => {
            use bramble_proto::{Sig, UnitOp, UnitScope};
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let scope = if std::env::var("BRAMBLE_SYSTEM").is_ok() { UnitScope::System } else { UnitScope::User };
            let req = match a(1).as_str() {
                "procs" => ClientMsg::Watch { procs: true, units: false },
                "units" => ClientMsg::Watch { procs: false, units: true },
                "journal" => ClientMsg::GetJournal { unit: a(2), scope, lines: a(3).parse().unwrap_or(20) },
                "dir" => ClientMsg::ListDir { path: a(2) },
                "cat" => ClientMsg::ReadFile { path: a(2), max: 4096 },
                "signal" => ClientMsg::Signal {
                    pid: a(2).parse()?,
                    signal: match a(3).as_str() {
                        "KILL" => Sig::Kill,
                        "STOP" => Sig::Stop,
                        "CONT" => Sig::Cont,
                        "INT" => Sig::Int,
                        "HUP" => Sig::Hup,
                        _ => Sig::Term,
                    },
                    force: a(4) == "force",
                },
                "unit" => ClientMsg::UnitAction {
                    unit: a(2),
                    scope,
                    action: match a(3).as_str() {
                        "stop" => UnitOp::Stop,
                        "restart" => UnitOp::Restart,
                        _ => UnitOp::Start,
                    },
                },
                _ => bail!("sys procs|units|journal UNIT [N]|dir PATH|cat PATH|signal PID SIG [force]|unit NAME start|stop|restart"),
            };
            write_msg(&mut w, &req).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Procs(v)) => {
                        // second sample has cpu rates
                        if v.iter().all(|p| p.cpu == 0.0) {
                            continue;
                        }
                        for p in v.iter().take(15) {
                            let flag = if p.locked { "L" } else if p.protected { "P" } else { " " };
                            println!("{:>7} {flag} {:<8} {:>5.1}% {:>7}M {}  {}", p.pid, p.user, p.cpu * 100.0, p.mem >> 20, p.state, p.command.chars().take(70).collect::<String>());
                        }
                        println!("({} procs)", v.len());
                        return Ok(());
                    }
                    Some(ServerMsg::Units(v)) => {
                        for u in v.iter().filter(|u| u.active != "inactive") {
                            println!("{:?} {} {:<40} {}/{}  {}", u.scope, if u.controllable { "rw" } else { "ro" }, u.name, u.active, u.sub, u.description);
                        }
                        println!("({} units)", v.len());
                        return Ok(());
                    }
                    Some(ServerMsg::Journal { lines, .. }) => {
                        lines.iter().for_each(|l| println!("{l}"));
                        return Ok(());
                    }
                    Some(ServerMsg::Dir { path, entries }) => {
                        println!("{path}");
                        for e in entries {
                            println!("  {:?} {:o} {:>10} {}", e.kind, e.mode, e.size, e.name);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::File { path, data, size, truncated, .. }) => {
                        println!("{path} ({size} bytes{})", if truncated { ", truncated" } else { "" });
                        print!("{}", String::from_utf8_lossy(&data));
                        return Ok(());
                    }
                    Some(m @ (ServerMsg::Done { .. } | ServerMsg::Wrote { .. })) => {
                        println!("{m:?}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // tmux             list the VM's tmux sessions (v6)
        // team NAME CWD LEAD W1 W2...   seat: KIND[:MODEL][@DIR], KIND = claude | agy | shell
        //                                e.g. claude:opus  agy  claude:sonnet@~/work/.wt/x/a
        // state KEY [DATA|-] [shared]   get / put (- deletes) a workspace blob (v19)
        // watch FILE...   print FileChanged events (v21 live reload)
        // ptasks ROOT        project tasks (v22)   blame REPO PATH (v22)
        "ptasks" | "blame" => {
            let m = if args[0] == "ptasks" {
                ClientMsg::ProjectTasks { root: args.get(1).cloned().unwrap_or_default() }
            } else {
                ClientMsg::Blame { repo: args.get(1).cloned().unwrap_or_default(), path: args.get(2).cloned().unwrap_or_default() }
            };
            write_msg(&mut w, &m).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::ProjectTasks { root, items }) => {
                        println!("{root}");
                        for t in items {
                            println!("  [{}] {:<24} {}", t.source, t.label, t.command);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Blame { lines, .. }) => {
                        for (i, l) in lines.iter().enumerate() {
                            println!("{:>4} {} {:<14} {}", i + 1, l.commit, l.author.chars().take(14).collect::<String>(), l.summary);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "watch" => {
            write_msg(&mut w, &ClientMsg::WatchFiles { paths: args[1..].to_vec() }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::FileChanged { path, mtime, size, deleted }) => {
                        if deleted { println!("deleted {path}") } else { println!("changed {path} {size}B {mtime}") }
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "state" => {
            let key = args.get(1).cloned().unwrap_or_default();
            let shared = args.iter().any(|a| a == "shared");
            match args.get(2).filter(|a| *a != "shared") {
                Some(d) => {
                    let data = if d == "-" { String::new() } else { d.clone() };
                    write_msg(&mut w, &ClientMsg::PutState { key, data, shared }).await?;
                }
                None => write_msg(&mut w, &ClientMsg::GetState { key, shared }).await?,
            }
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::State { data, from, .. }) => {
                        match data {
                            Some(d) => println!("({})\n{d}", if from.is_empty() { "?" } else { &from }),
                            None => println!("(nothing stored)"),
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "team" => {
            let seat = |s: &str| {
                let (s, dir) = s.split_once('@').unwrap_or((s, ""));
                let (kind, model) = s.split_once(':').unwrap_or((s, ""));
                let kind = match kind { "claude" => Some(AgentKind::Claude), "agy" => Some(AgentKind::Agy), _ => None };
                Member { kind, model: model.into(), cwd: dir.into() }
            };
            let lead = seat(args.get(3).map(String::as_str).unwrap_or("claude"));
            let workers = args.iter().skip(4).map(|s| seat(s)).collect();
            write_msg(&mut w, &ClientMsg::NewTeam2 { name: args.get(1).cloned().unwrap_or_default(), cwd: args.get(2).cloned().unwrap_or_default(), lead, workers }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Team { lead, workers }) => {
                        println!("{lead} {}", workers.join(" "));
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // new-tmux NAME CWD [CMD...]   create a persistent tmux session and attach it
        "new-tmux" => {
            let cmd: Vec<String> = args.iter().skip(3).cloned().collect();
            write_msg(&mut w, &ClientMsg::NewTmux { name: args.get(1).cloned().unwrap_or_default(), cwd: args.get(2).cloned().unwrap_or_default(), cmd }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Spawned { session }) => {
                        println!("{session}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // exec CWD CMD     run a one-shot command, stream output (v9)
        "exec" => {
            write_msg(&mut w, &ClientMsg::Exec { id: 1, cwd: args.get(1).cloned().unwrap_or_default(), cmd: args.get(2).cloned().unwrap_or_default(), timeout_s: args.get(3).and_then(|t| t.parse().ok()).unwrap_or(0) }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::ExecOut { data, stderr, .. }) => {
                        if stderr { eprint!("{}", String::from_utf8_lossy(&data)) } else { print!("{}", String::from_utf8_lossy(&data)) }
                    }
                    Some(ServerMsg::ExecDone { code, timed_out, .. }) => {
                        println!("[exit {code:?}{}]", if timed_out { " timed out" } else { "" });
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // du PATH [DEPTH]  disk usage (v9)
        "du" => {
            write_msg(&mut w, &ClientMsg::DiskUsage { path: args.get(1).cloned().unwrap_or_default(), depth: args.get(2).and_then(|d| d.parse().ok()).unwrap_or(1) }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::DiskUsage { path, entries, errors }) => {
                        println!("{path} (errors {errors})");
                        for (p, b) in entries.iter().take(15) { println!("{:>10}  {p}", b / 1024); }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // timers           systemd user timers + crontab (v9)
        "timers" => {
            write_msg(&mut w, &ClientMsg::GetTimers).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Timers { timers, crontab }) => {
                        for t in timers { println!("{:<40} enabled={} active={} next={} last={}", t.unit, t.enabled, t.active, t.next, t.last); }
                        for l in crontab { println!("cron: {l}"); }
                        return Ok(());
                    }
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // net              one network sample after warm-up (v9)
        "net" => {
            write_msg(&mut w, &ClientMsg::WatchNet { on: true }).await?;
            let mut n = 0;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Net(x)) => {
                        n += 1;
                        if n == 2 {
                            println!("rx {} B/s  tx {} B/s  conns {}", x.rx_bps, x.tx_bps, x.conns.len());
                            for c in x.conns.iter().take(5) { println!("  {} {} {} -> {} {:?} {}", c.proto, c.state, c.local, c.remote, c.pid, c.process); }
                            return Ok(());
                        }
                    }
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // lsp ROOT SERVER  start a language server, send initialize, print the reply (v10)
        "lsp" => {
            let root = args.get(1).cloned().unwrap_or_default();
            write_msg(&mut w, &ClientMsg::LspStart { id: 1, root: root.clone(), server: args.get(2).cloned().unwrap_or_default() }).await?;
            let body = format!(r#"{{"jsonrpc":"2.0","id":1,"method":"initialize","params":{{"processId":null,"rootUri":"file://{root}","capabilities":{{}}}}}}"#);
            let data = format!("Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
            write_msg(&mut w, &ClientMsg::LspIn { id: 1, data }).await?;
            let mut got = String::new();
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::LspOut { data, .. }) => {
                        got.push_str(&String::from_utf8_lossy(&data));
                        if let Some(i) = got.find("\"capabilities\"") {
                            let tail = &got[i..];
                            println!("{}", &tail[..tail.char_indices().nth(300).map_or(tail.len(), |(j, _)| j)]);
                            return Ok(());
                        }
                    }
                    Some(ServerMsg::LspExit { code, stderr_tail, .. }) => bail!("exited {code:?}: {stderr_tail}"),
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // pipe ROOT SERVER  raw stdio through the bridge (LSP / dap:* / acp:*): drive it from a script
        "pipe" => {
            let root = args.get(1).cloned().unwrap_or_default();
            write_msg(&mut w, &ClientMsg::LspStart { id: 1, root, server: args.get(2).cloned().unwrap_or_default() }).await?;
            let (in_tx, mut in_rx) = tokio::sync::mpsc::channel::<Vec<u8>>(64);
            tokio::spawn(async move {
                use tokio::io::AsyncReadExt;
                let mut stdin = tokio::io::stdin();
                let mut buf = vec![0u8; 65536];
                while let Ok(n) = stdin.read(&mut buf).await {
                    if n == 0 || in_tx.send(buf[..n].to_vec()).await.is_err() {
                        break;
                    }
                }
            });
            let mut rd = reader(r);
            let mut out = tokio::io::stdout();
            loop {
                tokio::select! {
                    d = in_rx.recv() => match d {
                        Some(data) => write_msg(&mut w, &ClientMsg::LspIn { id: 1, data }).await?,
                        None => { write_msg(&mut w, &ClientMsg::LspStop { id: 1 }).await?; return Ok(()); }
                    },
                    m = rd.recv() => match m.transpose()?.flatten() {
                        Some(ServerMsg::LspOut { data, .. }) => {
                            use tokio::io::AsyncWriteExt;
                            out.write_all(&data).await?;
                            out.flush().await?;
                        }
                        Some(ServerMsg::LspExit { code, stderr_tail, .. }) => {
                            eprintln!("exited {code:?}: {}", stderr_tail.trim());
                            return Ok(());
                        }
                        Some(ServerMsg::Error(e)) => bail!("{e}"),
                        None => bail!("disconnected"),
                        _ => {}
                    },
                }
            }
        }
        // prs REPO | prs REPO N | prs REPO N comment|approve|changes|line PATH:LINE|checkout|close|merge METHOD [TEXT]
        "prs" => {
            use bramble_proto::PrAction;
            let repo = args.get(1).cloned().unwrap_or_else(|| ".".into());
            let repo = std::fs::canonicalize(&repo).map(|p| p.display().to_string()).unwrap_or(repo);
            let num: Option<u32> = args.get(2).and_then(|n| n.parse().ok());
            let text = |i: usize| args.get(i..).map(|a| a.join(" ")).unwrap_or_default();
            let msg = match (num, args.get(3).map(String::as_str)) {
                (None, _) => ClientMsg::Prs { repo },
                (Some(number), None) => ClientMsg::PrGet { repo, number },
                (Some(number), Some(verb)) => {
                    let action = match verb {
                        "comment" => PrAction::Comment { body: text(4) },
                        "approve" => PrAction::Approve { body: text(4) },
                        "changes" => PrAction::RequestChanges { body: text(4) },
                        "line" => {
                            let at = args.get(4).cloned().unwrap_or_default();
                            let (path, line) = at.rsplit_once(':').context("line PATH:LINE TEXT")?;
                            PrAction::LineComment { path: path.into(), line: line.parse()?, body: text(5) }
                        }
                        "checkout" => PrAction::Checkout,
                        "close" => PrAction::Close,
                        "merge" => PrAction::Merge { method: args.get(4).cloned().unwrap_or_else(|| "squash".into()) },
                        v => bail!("unknown action {v}"),
                    };
                    ClientMsg::PrAct { repo, number, action }
                }
            };
            write_msg(&mut w, &msg).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Prs { items, .. }) => {
                        for p in items {
                            println!("#{:<5} {:<9} {:<18} {:<8} +{}/-{} {}{}", p.number, p.checks, p.review, p.author, p.additions, p.deletions, if p.draft { "[draft] " } else { "" }, p.title);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::PrDetail { pr, body, diff, diff_truncated, checks, comments, .. }) => {
                        println!("#{} {} ({} -> {}) by {} | {} | {} | +{}/-{}", pr.number, pr.title, pr.head, pr.base, pr.author, pr.mergeable, pr.checks, pr.additions, pr.deletions);
                        println!("body: {}", body.lines().next().unwrap_or(""));
                        println!("diff: {} lines{}", diff.lines().count(), if diff_truncated { " (truncated)" } else { "" });
                        for c in checks {
                            println!("check {:<8} {}", c.state, c.name);
                        }
                        for c in comments {
                            let at = c.path.map(|p| format!(" {}:{}", p, c.line.unwrap_or(0))).unwrap_or_default();
                            println!("comment {}{} {} {}", c.author, at, c.state, c.body.lines().next().unwrap_or(""));
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::PrDone { ok, msg, .. }) => {
                        if !ok {
                            bail!("{msg}");
                        }
                        println!("ok {msg}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // tmux NAME        attach a tmux session as a bramble session, print its id
        "tmux" if args.len() > 1 => {
            write_msg(&mut w, &ClientMsg::AttachTmux { name: args[1].clone() }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Spawned { session }) => {
                        println!("{session}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // tkill NAME | rename NAME TO     tmux session (v20)
        "tkill" | "rename" => {
            let name = args.get(1).cloned().unwrap_or_default();
            if args[0] == "tkill" {
                write_msg(&mut w, &ClientMsg::KillTmux { name }).await?;
            } else {
                write_msg(&mut w, &ClientMsg::RenameTmux { name, to: args.get(2).cloned().unwrap_or_default() }).await?;
            }
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::TmuxDone { ok, msg, .. }) => {
                        if !ok { bail!("{msg}") }
                        println!("ok {msg}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // wt [REPO] | wt add REPO NAME [BASE] | wt rm REPO PATH [force] | wt watch   (v20)
        "wt" => {
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let watch = a(1) == "watch";
            match a(1).as_str() {
                "add" => write_msg(&mut w, &ClientMsg::WorktreeAdd { repo: a(2), name: a(3), base: a(4) }).await?,
                "rm" => write_msg(&mut w, &ClientMsg::WorktreeRemove { repo: a(2), path: a(3), force: a(4) == "force" }).await?,
                "watch" => write_msg(&mut w, &ClientMsg::Worktrees { repo: String::new() }).await?,
                _ => write_msg(&mut w, &ClientMsg::Worktrees { repo: a(1) }).await?,
            }
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Worktrees { repos, .. }) => {
                        for rt in repos {
                            println!("{}", rt.root);
                            for t in rt.worktrees {
                                println!("  {}{} [{}] {}", if t.main { "*" } else { " " }, t.path, t.branch, &t.head[..t.head.len().min(8)]);
                            }
                        }
                        if !watch { return Ok(()); }
                        println!("--");
                    }
                    Some(ServerMsg::WorktreeDone { ok, path, msg, .. }) => {
                        if !ok { bail!("{msg}") }
                        println!("ok {path} {msg}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "tmux" => loop {
            match read_msg(&mut r).await? {
                Some(ServerMsg::Tmux(v)) => {
                    for t in v {
                        let a = t.agent.map(|k| format!("{k:?}")).unwrap_or_default();
                        println!("{:<50} {:<7} {:<9?} att={} {:<8} {}", t.name, a, t.status, t.attached, t.command, t.cwd);
                    }
                    return Ok(());
                }
                None => bail!("disconnected"),
                _ => {}
            }
        },
        // git REPO [diff PATH|stage PATH|unstage PATH|commit MSG]   |   search ROOT QUERY [content]
        "git" | "search" => {
            use bramble_proto::GitOp;
            let a = |i: usize| args.get(i).cloned().unwrap_or_default();
            let req = if cmd == "search" {
                ClientMsg::Search { root: a(1), query: a(2), content: a(3) == "content", max: 20 }
            } else {
                match a(2).as_str() {
                    "diff" => ClientMsg::GitDiff { repo: a(1), path: a(3), staged: false },
                    "stage" => ClientMsg::GitAct { repo: a(1), op: GitOp::Stage(vec![a(3)]) },
                    "unstage" => ClientMsg::GitAct { repo: a(1), op: GitOp::Unstage(vec![a(3)]) },
                    "commit" => ClientMsg::GitAct { repo: a(1), op: GitOp::Commit { message: a(3) } },
                    _ => ClientMsg::GitStatus { repo: a(1) },
                }
            };
            write_msg(&mut w, &req).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Done { what }) => println!("done: {what}"),
                    Some(ServerMsg::Git(g)) => {
                        println!("{} on {} ({} ↑{} ↓{})", g.repo, g.branch, g.upstream, g.ahead, g.behind);
                        for f in g.files {
                            println!("  {}{} +{:<4} -{:<4} {}", f.staged, f.unstaged, f.added, f.removed, f.path);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::GitDiff { diff, .. }) => {
                        match diff {
                            Some(d) => {
                                println!("{} +{} -{}", d.path, d.added, d.removed);
                                for h in d.hunks {
                                    println!("{}", h.header);
                                    for (k, l) in h.lines {
                                        println!("{k}{l}");
                                    }
                                }
                            }
                            None => println!("(no diff)"),
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::SearchResults { root, hits, truncated, .. }) => {
                        println!("{root}{}", if truncated { " (more…)" } else { "" });
                        for h in hits {
                            match h.line {
                                Some(n) => println!("  {}:{n}: {}", h.path, h.text),
                                None => println!("  {}", h.path),
                            }
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "world" => {
            // machine, repos, ports, layout as sent to a new device
            let mut seen = 0;
            while seen < 4 {
                match read_msg(&mut r).await? {
                    Some(m @ (ServerMsg::Machine(_) | ServerMsg::Repos(_) | ServerMsg::Ports(_) | ServerMsg::Layout(_))) => {
                        println!("{m:#?}");
                        seen += 1;
                    }
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
            Ok(())
        }
        // agent claude|agy CWD PROMPT    stream one turn; BRAMBLE_ANSWER=N answers asks
        "agent" => {
            let kind = match args.get(1).map(|s| s.as_str()) {
                Some("agy") => AgentKind::Agy,
                _ => AgentKind::Claude,
            };
            let cwd = args.get(2).cloned().context("need CWD")?;
            let prompt = args.get(3).cloned().context("need PROMPT")?;
            let model = std::env::var("BRAMBLE_MODEL").ok();
            write_msg(&mut w, &ClientMsg::StartRun { kind, cwd, prompt, task: None, model }).await?;
            follow(None, &mut r, &mut w).await
        }
        // prompt NAME TEXT | read NAME [LINES] | team-log TEAM   (v12)
        // Inside tmux, `from` is this session, so agents can message each other.
        "prompt" | "read" | "team-log" => {
            let name = args.get(1).context("need NAME")?.clone();
            let msg = match cmd.as_str() {
                "prompt" => {
                    let text = args[2..].join(" ");
                    let from = std::env::var_os("TMUX").and_then(|_| {
                        let o = std::process::Command::new("tmux").args(["display", "-p", "#S"]).output().ok()?;
                        Some(String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|s| !s.is_empty())
                    });
                    ClientMsg::TmuxPrompt { name, text, from }
                }
                "read" => ClientMsg::TmuxRead {
                    name,
                    lines: args.get(2).and_then(|n| n.parse().ok()).unwrap_or(60),
                    ansi: false,
                },
                _ => ClientMsg::TeamLog { team: name },
            };
            write_msg(&mut w, &msg).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::TeamMsg(m)) if cmd == "prompt" => {
                        println!("{} -> {}: {}", m.from, m.to, if m.delivered { "delivered" } else { "queued until it is idle" });
                        return Ok(());
                    }
                    Some(ServerMsg::TmuxHistory { text, .. }) => {
                        println!("{text}");
                        return Ok(());
                    }
                    Some(ServerMsg::TeamLog { msgs, .. }) => {
                        for m in msgs {
                            let first = m.text.lines().next().unwrap_or("");
                            println!("{} {} -> {}{} {}", m.at, m.from, m.to, if m.delivered { "" } else { " (queued)" }, first);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // artifacts [DAYS]   (v14): newest viewable files, with their URLs
        "artifacts" => {
            let days = args.get(1).map(|d| d.parse()).transpose()?.unwrap_or(14);
            write_msg(&mut w, &ClientMsg::Artifacts { days, max: 40 }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Artifacts { base, items }) => {
                        for a in items {
                            println!("{:<9} {:<18} {}{}", a.kind, a.project, base, a.rel);
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // v15 apps: get VMPATH LOCAL | put LOCAL VMPATH | clip [TEXT] | http METHOD URL [BODY]
        //           db DB SQL | tail SOURCE [N] | jupyter [PATH]
        "get" => {
            let (src, dst) = (args.get(1).context("get VMPATH LOCAL")?.clone(), args.get(2).context("get VMPATH LOCAL")?.clone());
            let mut out = std::fs::File::create(&dst)?;
            let mut offset = 0u64;
            let t0 = std::time::Instant::now();
            loop {
                write_msg(&mut w, &ClientMsg::ReadChunk { path: src.clone(), offset, len: 4 << 20 }).await?;
                loop {
                    match read_msg(&mut r).await? {
                        Some(ServerMsg::Chunk { data, eof, size, .. }) => {
                            use std::io::Write;
                            out.write_all(&data)?;
                            offset += data.len() as u64;
                            if eof {
                                eprintln!("got {size} bytes in {:?}", t0.elapsed());
                                return Ok(());
                            }
                            break;
                        }
                        Some(ServerMsg::Error(e)) => bail!("{e}"),
                        Some(ServerMsg::ChunkErr { error, .. }) => bail!("{error}"),
                        None => bail!("disconnected"),
                        _ => {}
                    }
                }
            }
        }
        "put" => {
            let (src, dst) = (args.get(1).context("put LOCAL VMPATH")?.clone(), args.get(2).context("put LOCAL VMPATH")?.clone());
            let data = std::fs::read(&src)?;
            let pieces: Vec<&[u8]> = if data.is_empty() { vec![&data[..]] } else { data.chunks(1 << 20).collect() };
            let n = pieces.len();
            let mut offset = 0u64;
            for (i, c) in pieces.into_iter().enumerate() {
                write_msg(&mut w, &ClientMsg::WriteChunk { path: dst.clone(), offset, data: c.to_vec(), last: i + 1 == n }).await?;
                offset += c.len() as u64;
            }
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Wrote { path, .. }) => {
                        println!("wrote {path} ({offset} bytes)");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    Some(ServerMsg::ChunkErr { error, .. }) => bail!("{error}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "clip" => {
            match args.get(1) {
                Some(t) => write_msg(&mut w, &ClientMsg::ClipSet { text: t.clone() }).await?,
                None => write_msg(&mut w, &ClientMsg::ClipGet).await?,
            }
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Clip { text, from }) => {
                        if !from.is_empty() { eprintln!("(from {from})"); }
                        println!("{text}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "http" => {
            let method = args.get(1).cloned().unwrap_or("GET".into());
            let url = args.get(2).context("http METHOD URL [BODY]")?.clone();
            let body = args.get(3).cloned().unwrap_or_default().into_bytes();
            let headers = if body.is_empty() { vec![] } else { vec![("content-type".into(), "application/json".into())] };
            write_msg(&mut w, &ClientMsg::Http { id: 1, method, url, headers, body, timeout_ms: 15000 }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::HttpResp { status, headers, body, ms, error, truncated, .. }) => {
                        if let Some(e) = error { bail!("{e}"); }
                        println!("{status} in {ms}ms, {} headers, {} bytes{}", headers.len(), body.len(), if truncated { " (truncated)" } else { "" });
                        println!("{}", String::from_utf8_lossy(&body[..body.len().min(400)]));
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "db" => {
            let db = args.get(1).context("db DB SQL")?.clone();
            let sql = args.get(2).context("db DB SQL")?.clone();
            write_msg(&mut w, &ClientMsg::DbQuery { id: 1, db, sql, max_rows: 100 }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::DbResult { columns, rows, affected, ms, error, truncated, .. }) => {
                        if let Some(e) = error { bail!("{e}"); }
                        if !columns.is_empty() { println!("{}", columns.join(" | ")); }
                        for row in &rows {
                            println!("{}", row.iter().map(|v| v.clone().unwrap_or("NULL".into())).collect::<Vec<_>>().join(" | "));
                        }
                        println!("({} rows, {affected} affected, {ms}ms{})", rows.len(), if truncated { ", truncated" } else { "" });
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "tail" => {
            let source = args.get(1).context("tail SOURCE [N]")?.clone();
            let lines = args.get(2).map(|n| n.parse()).transpose()?.unwrap_or(20);
            write_msg(&mut w, &ClientMsg::Tail { id: 1, source, lines }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::TailLines { lines, .. }) => {
                        for l in lines { println!("{l}"); }
                    }
                    Some(ServerMsg::TailEnd { error, .. }) => bail!("tail ended: {}", error.unwrap_or_default()),
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "jupyter" => {
            write_msg(&mut w, &ClientMsg::Jupyter { path: args.get(1).cloned().unwrap_or_default() }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Jupyter { port, url }) => {
                        println!("port {port}\n{url}");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // accounts | switch RUN [ACCOUNT] | handoff RUN claude|agy [NOTE]   (v11)
        "accounts" | "switch" | "handoff" => {
            let run = || -> Result<u32> { Ok(args.get(1).context("need RUN")?.parse()?) };
            let msg = match cmd.as_str() {
                "accounts" => ClientMsg::GetAccounts,
                "switch" => ClientMsg::SwitchAccount { run: run()?, account: args.get(2).cloned() },
                _ => ClientMsg::Handoff {
                    run: run()?,
                    to: if args.get(2).map(|s| s.as_str()) == Some("agy") { AgentKind::Agy } else { AgentKind::Claude },
                    note: args.get(3).cloned().unwrap_or_default(),
                },
            };
            write_msg(&mut w, &msg).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Accounts(v)) => {
                        println!("{}", v.join("\n"));
                        return Ok(());
                    }
                    Some(ServerMsg::RunMoved { from, to, reason }) => {
                        println!("run {from} -> run {to} ({reason})");
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!("{e}"),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        "runs" | "tasks" => loop {
            match read_msg(&mut r).await? {
                Some(ServerMsg::Runs(v)) if cmd == "runs" => {
                    for x in v {
                        println!("{:>3} {:?} {:?} {:?} ${:.3} {} — {}", x.id, x.kind, x.role, x.status, x.cost_usd, x.cwd, x.title);
                    }
                    return Ok(());
                }
                Some(ServerMsg::Tasks(v)) if cmd == "tasks" => {
                    for t in v {
                        println!("{:>3} {:?} +{} -{} {}f {} [{}] — {}", t.id, t.state, t.added, t.removed, t.files, t.branch, t.worktree, t.title);
                    }
                    return Ok(());
                }
                None => bail!("disconnected"),
                _ => {}
            }
        },
        // task REPO TITLE PROMPT   worktree + claude lead, follows the first turn
        "task" => {
            let repo = args.get(1).cloned().context("need REPO")?;
            let title = args.get(2).cloned().context("need TITLE")?;
            let prompt = args.get(3).cloned().context("need PROMPT")?;
            write_msg(&mut w, &ClientMsg::NewTask { repo, title, prompt, kind: AgentKind::Claude }).await?;
            follow(None, &mut r, &mut w).await
        }
        "diff" => {
            write_msg(&mut w, &ClientMsg::GetDiff { task: id_arg()? }).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::TaskDiff { files, .. }) => {
                        for f in files {
                            println!("── {} (+{} -{})", f.path, f.added, f.removed);
                            for h in f.hunks {
                                println!("{}", h.header);
                                for (t, l) in h.lines {
                                    println!("{t}{l}");
                                }
                            }
                        }
                        return Ok(());
                    }
                    Some(ServerMsg::Error(e)) => bail!(e),
                    None => bail!("disconnected"),
                    _ => {}
                }
            }
        }
        // act TASK commit|pr|merge|discard
        "act" => {
            let action = match args.get(2).map(|s| s.as_str()) {
                Some("commit") => TaskAction::Commit,
                Some("pr") => TaskAction::PullRequest,
                Some("merge") => TaskAction::Merge,
                Some("discard") => TaskAction::Discard,
                _ => bail!("act TASK commit|pr|merge|discard"),
            };
            let task = id_arg()?;
            write_msg(&mut w, &ClientMsg::TaskAction { task, action }).await?;
            write_msg(&mut w, &ClientMsg::Ping(7)).await?;
            loop {
                match read_msg(&mut r).await? {
                    Some(ServerMsg::Error(e)) => bail!(e),
                    Some(ServerMsg::Pong(_)) | None => return Ok(()),
                    _ => {}
                }
            }
        }
        other => bail!("unknown command {other} (ls | new | peek | attach | kill | world | agent | runs | tasks | task | diff | act)"),
    }
}

/// Print a run's blocks until its turn ends.
async fn follow(mut run: Option<u32>, r: &mut Rd, w: &mut Wr) -> Result<()> {
    let answer: Option<u8> = std::env::var("BRAMBLE_ANSWER")
        .ok()
        .and_then(|s| s.parse().ok());
    let mut printed: std::collections::HashMap<u32, String> = Default::default();
    loop {
        match read_msg(r).await? {
            Some(ServerMsg::RunStarted { run: id }) => {
                run = Some(id);
                eprintln!("[run {id}]");
            }
            Some(ServerMsg::Block {
                run: id,
                index,
                block,
            }) if run.map_or(true, |r| r == id) => {
                let line = match &block {
                    Block::User { text } => format!("» {text}"),
                    Block::Text { text } => format!("◆ {text}"),
                    Block::Thinking { text } => {
                        format!("… {}", text.chars().take(120).collect::<String>())
                    }
                    Block::Tool {
                        title,
                        detail,
                        state,
                        output,
                        diff,
                        ..
                    } => {
                        let d = diff
                            .as_ref()
                            .map(|d| format!(" (+{} -{})", d.added, d.removed))
                            .unwrap_or_default();
                        let o: String = output
                            .lines()
                            .next()
                            .unwrap_or("")
                            .chars()
                            .take(100)
                            .collect();
                        format!("⚙ {title}{d} [{state:?}] {detail} → {o}")
                    }
                    Block::Ask {
                        title,
                        detail,
                        options,
                        answered,
                    } => format!("? {title} {detail} {options:?} answered={answered:?}"),
                    Block::Plan { items } => format!(
                        "☐ plan: {}",
                        items
                            .iter()
                            .map(|i| format!("[{}] {}", i.state, i.text))
                            .collect::<Vec<_>>()
                            .join("; ")
                    ),
                    Block::Notice { text, error } => format!("! {text} (error={error})"),
                    Block::TurnEnd {
                        cost_usd,
                        duration_ms,
                    } => format!("— turn end ${cost_usd:.4} {duration_ms}ms"),
                };
                if printed.get(&index) != Some(&line) {
                    println!("[{index}] {line}");
                    printed.insert(index, line);
                }
                if let (Block::Ask { answered: None, .. }, Some(opt)) = (&block, answer) {
                    write_msg(
                        w,
                        &ClientMsg::Answer {
                            run: id,
                            block: index,
                            option: opt,
                        },
                    )
                    .await?;
                }
                if matches!(block, Block::TurnEnd { .. }) {
                    return Ok(());
                }
            }
            Some(ServerMsg::Error(e)) => bail!(e),
            None => bail!("disconnected"),
            _ => {}
        }
    }
}

async fn attach(id: u32, r: Rd, mut w: Wr) -> Result<()> {
    let (cols, rows) = terminal::size()?;
    write_msg(
        &mut w,
        &ClientMsg::Resize {
            session: id,
            cols,
            rows,
        },
    )
    .await?;
    write_msg(&mut w, &ClientMsg::Subscribe { session: id }).await?;

    terminal::enable_raw_mode()?;
    let mut out = std::io::stdout();
    execute!(out, terminal::EnterAlternateScreen)?;

    let (in_tx, mut in_rx) = mpsc::unbounded_channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut stdin = std::io::stdin();
        let mut buf = [0u8; 4096];
        while let Ok(n) = stdin.read(&mut buf) {
            if n == 0 || in_tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    let mut rd = reader(r);
    let mut winch = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::window_change())?;

    let res: Result<()> = async {
        loop {
            tokio::select! {
                m = rd.recv() => match m.transpose()?.flatten() {
                    Some(ServerMsg::Frame(f)) if f.session == id => {
                        if f.full { queue!(out, terminal::Clear(terminal::ClearType::All))?; }
                        for (y, row) in &f.changed { draw_row(&mut out, *y, row)?; }
                        queue!(out, cursor::MoveTo(f.cursor.col, f.cursor.row))?;
                        if f.cursor.visible { queue!(out, cursor::Show)?; } else { queue!(out, cursor::Hide)?; }
                        out.flush()?;
                    }
                    Some(ServerMsg::Exited { session, .. }) if session == id => return Ok(()),
                    Some(ServerMsg::Error(e)) => bail!(e),
                    None => bail!("disconnected"),
                    _ => {}
                },
                Some(data) = in_rx.recv() => {
                    if data.contains(&0x1d) { return Ok(()); } // ctrl+]
                    write_msg(&mut w, &ClientMsg::Input { session: id, data }).await?;
                }
                _ = winch.recv() => {
                    let (cols, rows) = terminal::size()?;
                    write_msg(&mut w, &ClientMsg::Resize { session: id, cols, rows }).await?;
                }
            }
        }
    }
    .await;
    let _ = execute!(
        out,
        SetAttribute(Attribute::Reset),
        cursor::Show,
        terminal::LeaveAlternateScreen
    );
    let _ = terminal::disable_raw_mode();
    res
}

fn ccolor(c: Color) -> cs::Color {
    match c {
        Color::Default => cs::Color::Reset,
        Color::Indexed(i) => cs::Color::AnsiValue(i),
        Color::Rgb(r, g, b) => cs::Color::Rgb { r, g, b },
    }
}

fn draw_row(out: &mut impl Write, y: u16, row: &Row) -> Result<()> {
    queue!(
        out,
        cursor::MoveTo(0, y),
        SetAttribute(Attribute::Reset),
        terminal::Clear(terminal::ClearType::CurrentLine)
    )?;
    for run in &row.runs {
        let s = run.style;
        queue!(
            out,
            SetAttribute(Attribute::Reset),
            SetForegroundColor(ccolor(s.fg)),
            SetBackgroundColor(ccolor(s.bg))
        )?;
        for (bit, a) in [
            (Style::BOLD, Attribute::Bold),
            (Style::ITALIC, Attribute::Italic),
            (Style::UNDERLINE, Attribute::Underlined),
            (Style::INVERSE, Attribute::Reverse),
            (Style::DIM, Attribute::Dim),
            (Style::STRIKE, Attribute::CrossedOut),
        ] {
            if s.flags & bit != 0 {
                queue!(out, SetAttribute(a))?;
            }
        }
        queue!(out, Print(&run.text))?;
    }
    queue!(out, SetAttribute(Attribute::Reset))?;
    Ok(())
}

async fn forward(args: &[String]) -> Result<()> {
    let vm: u16 = args.first().context("usage: bramble forward VMPORT [LOCALPORT]")?.parse()?;
    let local: u16 = match args.get(1) {
        Some(p) => p.parse()?,
        None => vm,
    };
    let server: iroh::EndpointId = std::env::var("BRAMBLE_QUIC")
        .context("forward needs BRAMBLE_QUIC=<server id>")?
        .parse()
        .context("BRAMBLE_QUIC")?;
    let ep = iroh::Endpoint::builder(iroh::endpoint::presets::N0)
        .secret_key(device_key()?)
        .bind()
        .await?;
    let conn = ep.connect(server, bramble_proto::ALPN_FWD).await.context("quic connect")?;
    let l = tokio::net::TcpListener::bind(("127.0.0.1", local)).await.with_context(|| format!("bind 127.0.0.1:{local}"))?;
    eprintln!("forwarding http://127.0.0.1:{local} -> VM 127.0.0.1:{vm}");
    loop {
        let (tcp, _) = l.accept().await?;
        let conn = conn.clone();
        tokio::spawn(async move {
            let Ok((mut send, mut recv)) = conn.open_bi().await else { return };
            use tokio::io::AsyncWriteExt;
            if send.write_all(&vm.to_be_bytes()).await.is_err() {
                return;
            }
            let (mut tr, mut tw) = tcp.into_split();
            let up = async {
                let _ = tokio::io::copy(&mut tr, &mut send).await;
                let _ = send.finish();
            };
            let down = async {
                let _ = tokio::io::copy(&mut recv, &mut tw).await;
                let _ = tw.shutdown().await;
            };
            tokio::join!(up, down);
        });
    }
}

/// Reads in their own task: read_msg is not cancel-safe, so racing it in a select!
/// against stdin or a signal could drop half a frame and desync the stream.
fn reader(mut r: Rd) -> mpsc::UnboundedReceiver<Result<Option<ServerMsg>>> {
    let (tx, rx) = mpsc::unbounded_channel();
    tokio::spawn(async move {
        loop {
            let m = read_msg::<_, ServerMsg>(&mut r).await;
            let stop = !matches!(m, Ok(Some(_)));
            if tx.send(m).is_err() || stop {
                break;
            }
        }
    });
    rx
}
