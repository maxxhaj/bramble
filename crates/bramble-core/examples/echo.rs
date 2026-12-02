//! Keystroke -> echo latency through bramble, like the phone sees it.
//! echo KEYDIR SERVER_ID TOKEN TMUX [N]
//!
//! Attaches to tmux session TMUX (run `cat` in it), types one character every
//! 40 ms and times Input -> the first Frame after it. Also times Ping -> Pong.
//! Prints p50/p90/p99/max in ms.
use std::time::{Duration, Instant};

fn pct(v: &mut [f64], label: &str) {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let p = |q: f64| v[((v.len() as f64 - 1.0) * q).round() as usize];
    println!("{label:6} n={:4}  p50 {:6.2}  p90 {:6.2}  p99 {:6.2}  max {:6.2} ms", v.len(), p(0.5), p(0.9), p(0.99), v[v.len() - 1]);
}

fn wait(pred: impl Fn(&str) -> bool, secs: u64) -> anyhow::Result<String> {
    let t0 = Instant::now();
    while t0.elapsed().as_secs() < secs {
        if let Some(e) = bramble_core::poll(200) {
            if pred(&e) {
                return Ok(e);
            }
        }
    }
    anyhow::bail!("timed out")
}

fn main() -> anyhow::Result<()> {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (dir, server, token, tmux) = (&a[0], &a[1], &a[2], &a[3]);
    let n: usize = a.get(4).and_then(|x| x.parse().ok()).unwrap_or(300);
    bramble_core::connect(dir, server, token, "bench")?;
    wait(|e| e.starts_with("{\"Conn\"") && e.contains("\"up\":true"), 30)?;
    bramble_core::send(&format!(r#"{{"AttachTmux":{{"name":"{tmux}"}}}}"#))?;
    let sp = wait(|e| e.starts_with("{\"Spawned\""), 10)?;
    let v: serde_json::Value = serde_json::from_str(&sp)?;
    let id = v["Spawned"]["session"].as_u64().unwrap_or(0);
    bramble_core::send(&format!(r#"{{"Resize":{{"session":{id},"cols":80,"rows":24}}}}"#)).ok();
    bramble_core::send(&format!(r#"{{"Subscribe":{{"session":{id}}}}}"#))?;
    std::thread::sleep(Duration::from_millis(800));
    while bramble_core::poll(50).is_some() {}

    let mut echo = vec![];
    for i in 0..n {
        let c = b'a' + (i % 26) as u8;
        let t = Instant::now();
        bramble_core::send(&format!(r#"{{"Input":{{"session":{id},"data":[{c}]}}}}"#))?;
        if wait(|e| e.starts_with("{\"Frame\""), 3).is_ok() {
            echo.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        std::thread::sleep(Duration::from_millis(40));
        while bramble_core::poll(0).is_some() {}
        if i % 60 == 59 {
            bramble_core::send(&format!(r#"{{"Input":{{"session":{id},"data":[21]}}}}"#)).ok(); // ^U keeps the line short
            std::thread::sleep(Duration::from_millis(100));
            while bramble_core::poll(10).is_some() {}
        }
    }
    let mut ping = vec![];
    for i in 0..n.min(200) {
        let t = Instant::now();
        bramble_core::send(&format!(r#"{{"Ping":{i}}}"#))?;
        if wait(|e| e.starts_with("{\"Pong\""), 3).is_ok() {
            ping.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    pct(&mut echo, "echo");
    pct(&mut ping, "ping");
    Ok(())
}
