//! v10: language servers on the VM, stdio piped raw to the client, which
//! keeps the LSP client side (framing, JSON-RPC) itself.

use std::path::PathBuf;
use std::process::Stdio;

use anyhow::{bail, Context, Result};
use bramble_proto::ServerMsg;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

/// Only known servers, never an arbitrary command. The same raw stdio
/// bridge carries three protocols, picked by the name:
/// - LSP (language servers): `rust-analyzer`, `pyright`, ...
/// - DAP (debug adapters, Content-Length framed like LSP): `dap:gdb`
///   (C/C++/Rust, gdb's built-in DAP), `dap:python` (debugpy). lldb-dap
///   is left out: Ubuntu's lldb-18 hangs on `run` on this aarch64 VM.
/// - ACP (Agent Client Protocol, newline-delimited JSON-RPC, official
///   logins only): `acp:claude` (claude-agent-acp), `acp:agy` (Antigravity), `acp:gemini`
///   (needs its own Google login; agy is the logged-in one on bramble)
pub fn command(server: &str) -> Option<(String, Vec<String>)> {
    let home = std::env::var("HOME").unwrap_or_default();
    let (bin, args): (String, &[&str]) = match server {
        "rust-analyzer" => ("rust-analyzer".into(), &[]),
        "pyright" => ("pyright-langserver".into(), &["--stdio"]),
        "typescript" => ("typescript-language-server".into(), &["--stdio"]),
        "gopls" => ("gopls".into(), &[]),
        "clangd" => ("clangd".into(), &[]),
        "dap:gdb" => ("gdb".into(), &["-q", "-i", "dap"]),
        "dap:python" => (format!("{home}/.local/share/bramble/venv/bin/python"), &["-m", "debugpy.adapter"]),
        "acp:claude" => ("claude-agent-acp".into(), &[]),
        "acp:gemini" => ("gemini".into(), &["--acp"]),
        "acp:agy" => ("agy".into(), &["acp"]),
        _ => return None,
    };
    Some((bin, args.iter().map(|a| a.to_string()).collect()))
}

fn root(dir: &str) -> Result<PathBuf> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let p = match dir.strip_prefix("~/") {
        Some(r) => home.join(r),
        None => PathBuf::from(dir),
    };
    let p = std::fs::canonicalize(&p).with_context(|| format!("no such dir {dir}"))?;
    let h = std::fs::canonicalize(&home).unwrap_or(home);
    if !p.is_dir() || !p.starts_with(&h) {
        bail!("refused: {} is not a dir under $HOME", p.display());
    }
    Ok(p)
}

/// Spawn the server and return a sender for its stdin. Output goes to `tx`
/// as LspOut, then LspExit. Dropping the stdin sender (LspStop / client
/// gone) closes stdin and kills the child.
pub fn start(
    id: u32,
    dir: &str,
    server: &str,
    tx: mpsc::Sender<ServerMsg>,
) -> Result<mpsc::Sender<Vec<u8>>> {
    let (bin, args) =
        command(server).with_context(|| format!("unknown server {server:?}"))?;
    let root = root(dir)?;
    let mut child = tokio::process::Command::new(&bin)
        .args(&args)
        .current_dir(&root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| format!("start {bin}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let mut stderr = child.stderr.take().unwrap();
    let (in_tx, mut in_rx) = mpsc::channel::<Vec<u8>>(256);
    tokio::spawn(async move {
        let tail = tokio::spawn(async move {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            while let Ok(n) = stderr.read(&mut chunk).await {
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > 8192 {
                    buf.drain(..buf.len() - 4096);
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        });
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            tokio::select! {
                n = stdout.read(&mut chunk) => match n {
                    Ok(0) | Err(_) => break,
                    Ok(n) => if tx.send(ServerMsg::LspOut { id, data: chunk[..n].to_vec() }).await.is_err() { break },
                },
                d = in_rx.recv() => match d {
                    Some(d) => if stdin.write_all(&d).await.is_err() || stdin.flush().await.is_err() { break },
                    None => break,
                },
            }
        }
        drop(stdin);
        let _ = child.start_kill();
        let code = child.wait().await.ok().and_then(|s| s.code());
        let tail = tail.await.unwrap_or_default();
        let tail: String = tail
            .lines()
            .rev()
            .take(20)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join("\n");
        let _ = tx
            .send(ServerMsg::LspExit {
                id,
                code,
                stderr_tail: tail,
            })
            .await;
    });
    Ok(in_tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn refuses() {
        assert!(command("bash").is_none());
        assert!(root("/etc").is_err());
    }
}
