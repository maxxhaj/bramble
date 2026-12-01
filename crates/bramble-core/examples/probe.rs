//! Exercise bramble-core like the Android app does.
//! probe KEYDIR SERVER_ID [TOKEN]
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (dir, server) = (&a[0], &a[1]);
    let token = a.get(2).cloned().unwrap_or_default();
    println!("device {}", bramble_core::device_id(dir)?);
    bramble_core::connect(dir, server, &token, "probe")?;
    let mut sent = false;
    let t0 = std::time::Instant::now();
    while t0.elapsed().as_secs() < 30 {
        let Some(e) = bramble_core::poll(1000) else { continue };
        let head: String = e.chars().take(110).collect();
        println!("event {head}");
        if e.starts_with("{\"Conn\"") && e.contains("\"up\":true") && !sent {
            sent = true;
            bramble_core::send(r#"{"ListSessions":null}"#).or_else(|_| bramble_core::send(r#""ListSessions""#))?;
            let p = bramble_core::forward(18995)?;
            println!("forward local {p}");
            let body = std::process::Command::new("curl").args(["-s", "-m", "10", &format!("http://127.0.0.1:{p}/")]).output()?;
            println!("curl: {}", String::from_utf8_lossy(&body.stdout).trim());
        }
        if sent && e.starts_with("{\"Sessions\"") {
            return Ok(());
        }
    }
    anyhow::bail!("timed out")
}
