//! Stay connected like the phone and print every link up/down with timings.
//! soak KEYDIR SERVER_ID SECS
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let secs: u64 = a.get(2).and_then(|s| s.parse().ok()).unwrap_or(40);
    println!("device {}", bramble_core::device_id(&a[0])?);
    let t0 = std::time::Instant::now();
    bramble_core::connect(&a[0], &a[1], "", "soak")?;
    let mut attached = false;
    let mut kinds = std::collections::BTreeMap::<String, u32>::new();
    while t0.elapsed().as_secs() < secs {
        let Some(e) = bramble_core::poll(500) else { continue };
        let k: String = e.trim_start_matches(['{', '"']).chars().take_while(|c| c.is_alphanumeric()).collect();
        if k == "Conn" || k == "Welcome" || k == "Error" || k == "Bye" {
            println!("{:>6}ms {}", t0.elapsed().as_millis(), e.chars().take(160).collect::<String>());
        }
        if k == "Welcome" {
            for m in [r#"{"WatchAccounts":true}"#, r#"{"Worktrees":{"repo":""}}"#, r#"{"GetState":{"key":"ws.last","shared":true}}"#,
                      r#"{"GitStatus":{"repo":"/home/herd/work/bramble"}}"#, r#"{"Watch":{"procs":true,"units":true}}"#,
                      r#"{"WatchNet":{"on":true}}"#, r#"{"ProjectTasks":{"root":"/home/herd/work/bramble"}}"#,
                      r#"{"Prs":{"repo":"/home/herd/work/bramble"}}"#, r#"{"Artifacts":null}"#, r#""Artifacts""#] {
                if let Err(e) = bramble_core::send(m) { println!("send {m}: {e:#}"); }
            }
        }
        if k == "Tmux" && !attached {
            attached = true;
            if let Some(n) = e.split("\"name\":\"").nth(1).and_then(|x| x.split('"').next()) {
                println!("attach {n}");
                bramble_core::send(&format!(r#"{{"AttachTmux":{{"name":"{n}"}}}}"#)).ok();
            }
        }
        if k == "Health" { bramble_core::send(r#"{"Ping":1}"#).ok(); }
        *kinds.entry(k).or_default() += 1;
    }
    println!("{kinds:?}");
    Ok(())
}
