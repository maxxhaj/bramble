//! Check messages a client sent (one JSON per line) against the server's ClientMsg.
//! `cargo run -p bramble-core --example validate -- sent.jsonl` — prints each line
//! the server would reject, exits 1 if any.
use bramble_proto::ClientMsg;
use std::collections::BTreeMap;

fn main() {
    let path = std::env::args().nth(1).expect("usage: validate SENT.jsonl");
    let text = std::fs::read_to_string(&path).expect("read");
    let mut bad: BTreeMap<String, String> = BTreeMap::new();
    let mut ok = 0;
    for l in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<ClientMsg>(l) {
            Ok(_) => ok += 1,
            Err(e) => {
                let kind = l.trim_start_matches(['{', '"']).split(['"', ':']).next().unwrap_or("").to_string();
                bad.entry(kind).or_insert_with(|| format!("{e}\n    {}", &l[..l.len().min(200)]));
            }
        }
    }
    println!("{ok} ok, {} kinds rejected", bad.len());
    for (k, e) in &bad { println!("REJECTED {k}: {e}"); }
    std::process::exit(if bad.is_empty() { 0 } else { 1 });
}
