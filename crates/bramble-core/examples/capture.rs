//! Record what the app would see from a live server, as JSON lines, for UI fixtures.
//! capture KEYDIR SERVER_ID TOKEN|"" SECONDS OUT.jsonl [EXTRA_MSG_JSON...]
use std::io::Write;
fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (dir, server, token) = (&a[0], &a[1], a[2].clone());
    let secs: u64 = a[3].parse()?;
    let mut out = std::fs::File::create(&a[4])?;
    bramble_core::connect(dir, server, &token, "capture")?;
    let t0 = std::time::Instant::now();
    let mut asked = false;
    while t0.elapsed().as_secs() < secs {
        let Some(e) = bramble_core::poll(500) else { continue };
        if e.starts_with("{\"Frame\"") { continue }
        writeln!(out, "{e}")?;
        if !asked && e.contains("\"up\":true") {
            asked = true;
            for m in [
                r#"{"Watch":{"procs":true,"units":true}}"#,
                r#"{"WatchNet":{"on":true}}"#,
                r#"{"Artifacts":{"days":14,"max":60}}"#,
                r#"{"Prs":{"repo":"work/bramble"}}"#,
                r#"{"GitStatus":{"repo":"work/bramble"}}"#,
            ].into_iter().map(String::from).chain(a[5..].iter().cloned()) {
                let m = m.as_str();
                if let Err(err) = bramble_core::send(m) { eprintln!("send {m}: {err}") }
            }
        }
    }
    Ok(())
}
