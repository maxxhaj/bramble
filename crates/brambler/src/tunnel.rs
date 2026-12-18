//! Always-on artifact tunnel. launchd keeps `ssh -L 8421:127.0.0.1:8421 <host>` up whether or not the app is open,
//! so every 8421 link works in Safari or a terminal. The app installs it (default on) and removes it from More.

use std::path::PathBuf;
use std::process::Command;

pub const LABEL: &str = "dev.bramble.tunnel";
pub const PORT: u16 = 8421;

fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").unwrap_or_default())
}
fn plist_path() -> PathBuf {
    home().join("Library/LaunchAgents").join(format!("{LABEL}.plist"))
}
/// Present when you turned the tunnel off, so the app does not bring it back.
fn off_marker() -> PathBuf {
    home().join("Library/Application Support/Bramble/tunnel-off")
}

pub fn enabled() -> bool {
    !off_marker().exists()
}

fn plist(host: &str) -> String {
    let args = ["/usr/bin/ssh", "-N", "-o", "ServerAliveInterval=20", "-o", "ServerAliveCountMax=3", "-o", "ExitOnForwardFailure=yes", "-o", "BatchMode=yes", "-L", &format!("{PORT}:127.0.0.1:{PORT}"), host];
    let items: String = args.iter().map(|a| format!("    <string>{a}</string>\n")).collect();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n  <key>Label</key><string>{LABEL}</string>\n  <key>ProgramArguments</key>\n  <array>\n{items}  </array>\n  <key>RunAtLoad</key><true/>\n  <key>KeepAlive</key><true/>\n  <key>ThrottleInterval</key><integer>10</integer>\n</dict>\n</plist>\n"
    )
}

fn uid() -> String {
    Command::new("/usr/bin/id").arg("-u").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}
fn launchctl(args: &[&str]) -> bool {
    Command::new("/bin/launchctl").args(args).output().map_or(false, |o| o.status.success())
}
fn loaded() -> bool {
    launchctl(&["print", &format!("gui/{}/{LABEL}", uid())])
}

/// Write the agent and start it. Safe to call on every launch: it only reloads when something changed or it is not running.
pub fn install(host: &str) -> Result<(), String> {
    let want = plist(host);
    let p = plist_path();
    let same = std::fs::read_to_string(&p).map_or(false, |s| s == want);
    let _ = std::fs::remove_file(off_marker());
    if same && loaded() {
        return Ok(());
    }
    std::fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    std::fs::write(&p, want).map_err(|e| e.to_string())?;
    let domain = format!("gui/{}", uid());
    launchctl(&["bootout", &format!("{domain}/{LABEL}")]);
    if launchctl(&["bootstrap", &domain, &p.to_string_lossy()]) {
        Ok(())
    } else {
        Err("launchctl could not start the tunnel".into())
    }
}

pub fn remove() {
    launchctl(&["bootout", &format!("gui/{}/{LABEL}", uid())]);
    let _ = std::fs::remove_file(plist_path());
    let _ = std::fs::create_dir_all(off_marker().parent().unwrap());
    let _ = std::fs::write(off_marker(), "");
}

#[cfg(test)]
mod tests {
    #[test]
    fn plist_forwards_8421_and_stays_up() {
        let p = super::plist("bramble");
        assert!(p.contains("<string>8421:127.0.0.1:8421</string>"));
        assert!(p.contains("ExitOnForwardFailure=yes") && p.contains("<key>KeepAlive</key><true/>") && p.contains("<string>bramble</string>"));
    }
}
