//! Home's working tools: run a command on the VM, forward a VM port to this
//! Mac and open it, and quick actions on a project.

use bramble_proto::{ClientMsg, GitOp};
use gpui_kit::*;

use crate::termview::Ask;
use crate::Brambler;

impl Brambler {
    /// Run `cmd` in the chosen project and stream its output into Home's console.
    pub(crate) fn run_command(&mut self, cmd: String) {
        self.stop_command();
        let cwd = self.repos.get(self.repo_pick).map(|r| r.path.clone()).unwrap_or_else(|| "~".into());
        self.next_exec += 1;
        let id = self.next_exec;
        self.execs.insert(id, (Ask::Run, Vec::new()));
        self.running = Some(id);
        self.run_out.clear();
        self.run_title = cmd.clone();
        self.send(ClientMsg::Exec { id, cwd, cmd, timeout_s: 120 });
    }

    pub(crate) fn stop_command(&mut self) {
        if let Some(id) = self.running.take() {
            self.send(ClientMsg::ExecKill { id });
        }
    }

    pub(crate) fn git_pull(&mut self, repo: usize) {
        if let Some(r) = self.repos.get(repo) {
            let (path, name) = (r.path.clone(), r.name.clone());
            self.send(ClientMsg::GitAct { repo: path, op: GitOp::Pull });
            self.say(false, format!("pulling {name} (fast-forward only)..."));
        }
    }

    /// Open (or close) a forward from this Mac to a port on the VM.
    pub(crate) fn toggle_tunnel(&mut self, port: u16, cx: &mut Context<Self>) {
        if self.tunnels.remove(&port).is_some() {
            if self.web.waiting == Some(port) {
                self.web.waiting = None;
            }
            self.say(false, format!("closed the tunnel to :{port}"));
            return;
        }
        let (local, guard, ready) = match crate::transport::forward(port) {
            Ok(x) => x,
            Err(e) => {
                self.web.waiting = None;
                self.say(true, format!("{e:#}"));
                return;
            }
        };
        self.tunnels.insert(port, (guard, local));
        self.say(false, format!("forwarding localhost:{local} to the VM's :{port}..."));
        cx.spawn(async move |this, cx| {
            let up = ready.await.unwrap_or_else(|_| Err("the forward stopped".into()));
            let _ = this.update(cx, |app, cx| {
                // closed or replaced while we waited: nothing to report
                if app.tunnels.get(&port).map(|t| t.1) != Some(local) {
                    return;
                }
                let preview = app.web.waiting == Some(port);
                if preview {
                    app.web.waiting = None;
                }
                let path = if preview { app.web.path.as_str() } else { "" };
                let url = format!("http://127.0.0.1:{local}/{path}");
                match up {
                    Ok(()) if preview => app.preview_url(url, cx),
                    Ok(()) => cx.open_url(&url),
                    Err(e) => {
                        app.tunnels.remove(&port);
                        app.say(true, format!("the tunnel to :{port} failed: {e}"));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Keep the VM's artifact server (:8421) on this Mac's 127.0.0.1:8421 for as long as the app runs, so artifact
    /// links work in Safari or any terminal. Quiet: retried every 15 s until the QUIC link is there.
    pub(crate) fn ensure_artifact_tunnel(&mut self, cx: &mut Context<Self>) {
        const PORT: u16 = 8421;
        if self.demo || self.conn != crate::Conn::Online || self.tunnels.contains_key(&PORT) || !crate::transport::link_up() {
            return;
        }
        if self.art_next.map_or(false, |t| t > std::time::Instant::now()) {
            return;
        }
        self.art_next = Some(std::time::Instant::now() + std::time::Duration::from_secs(15));
        let Ok((local, guard, ready)) = crate::transport::forward(PORT) else { return };
        self.tunnels.insert(PORT, (guard, local));
        cx.spawn(async move |this, cx| {
            let up = ready.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |app, cx| {
                if up.is_err() && app.tunnels.get(&PORT).map(|t| t.1) == Some(local) {
                    app.tunnels.remove(&PORT);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Run a project task in its own terminal pane (so its output stays and can be rerun).
    pub(crate) fn run_task(&mut self, label: String, command: String, cwd: String) {
        self.set_mode(crate::sys::Mode::Work);
        let name: String = format!("task-{}", crate::launch::slug(&label));
        self.attach_q.push_back(name.clone());
        self.say(false, format!("running {label}..."));
        self.send(ClientMsg::NewTmux { name, cwd, cmd: vec!["bash".into(), "-lc".into(), format!("{command}; echo; echo '[done: press enter to close]'; read")] });
    }
}

/// `zed ssh://bramble/home/herd/work/x`: Zed's own remote development, language servers and all on the VM.
pub fn zed_url(host: &str, path: &str) -> String {
    let p = if path.starts_with("~/") { path.replacen("~", "/home/herd", 1) } else { path.to_string() };
    format!("ssh://{host}{}{p}", if p.starts_with('/') { "" } else { "/" })
}

impl Brambler {
    pub(crate) fn open_in_zed(&mut self, path: &str) {
        let url = zed_url(&self.host, path);
        let bin = "/Applications/Zed.app/Contents/MacOS/cli";
        match std::process::Command::new(bin).arg(&url).spawn() {
            Ok(_) => self.say(false, format!("opening {path} in Zed...")),
            Err(e) => self.say(true, format!("Zed is not installed ({e}); get it from zed.dev")),
        }
    }
}

#[cfg(test)]
mod zed_tests {
    #[test]
    fn urls() {
        assert_eq!(super::zed_url("bramble", "/home/herd/work/x"), "ssh://bramble/home/herd/work/x");
        assert_eq!(super::zed_url("bramble", "~/work/x"), "ssh://bramble/home/herd/work/x");
    }
}

/// A path as a person says it: the last two folders. `/home/herd/work/.wt/RegenDyna/presentation` -> `RegenDyna/presentation`.
pub fn short_path(p: &str) -> String {
    let parts: Vec<&str> = p.trim_end_matches('/').split('/').filter(|c| !c.is_empty() && !c.starts_with('.') && *c != "~").collect();
    let parts: Vec<&str> = match parts.as_slice() {
        ["home" | "Users", _, rest @ ..] => rest.to_vec(),
        all => all.to_vec(),
    };
    match parts.len() {
        0 => "~".into(),
        1 | 2 => parts.join("/"),
        n => parts[n - 2..].join("/"),
    }
}

/// Text with every absolute path inside it shortened (notifications, toasts, agent questions).
pub fn tidy(s: &str) -> String {
    s.split_inclusive(char::is_whitespace)
        .map(|tok| {
            let word = tok.trim_end();
            let tail = &tok[word.len()..];
            let core = word.trim_end_matches(|c: char| ".,:;)\"'".contains(c));
            let punct = &word[core.len()..];
            let lead = core.trim_start_matches(|c: char| "(\"'".contains(c));
            let open = &core[..core.len() - lead.len()];
            if (lead.starts_with('/') || lead.starts_with("~/")) && lead[1..].contains('/') {
                format!("{open}{}{punct}{tail}", short_path(lead))
            } else {
                tok.to_string()
            }
        })
        .collect()
}

#[cfg(test)]
mod tidy_tests {
    use super::{short_path, tidy};

    #[test]
    fn paths_become_what_people_say() {
        assert_eq!(short_path("/home/herd/work/.wt/RegenDyna/presentation"), "RegenDyna/presentation");
        assert_eq!(short_path("~/work/herd-vm"), "work/herd-vm");
        assert_eq!(short_path("/home/herd/work"), "work");
        assert_eq!(tidy("Edit /home/herd/work/herd-vm/src/main.rs? (y/n)"), "Edit src/main.rs? (y/n)");
        assert_eq!(tidy("no paths here, a/b is fine"), "no paths here, a/b is fine");
    }
}

/// A macOS notification (Notification Center), fire and forget.
pub fn notify_mac(title: &str, body: &str) {
    let (title, body) = (tidy(title), tidy(body));
    let (title, body) = (title.as_str(), body.as_str());
    let esc = |s: &str| s.replace('\\', "").replace('"', "'");
    let script = format!("display notification \"{}\" with title \"Bramble\" subtitle \"{}\" sound name \"Pop\"", esc(body), esc(title));
    let _ = std::process::Command::new("osascript").args(["-e", &script]).spawn();
}
