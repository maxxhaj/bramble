//! Home's working tools: run a command on the VM, forward a VM port to this
//! Mac and open it, and quick actions on a project.

use std::net::TcpListener;
use std::process::{Command, Stdio};

use bramble_proto::{ClientMsg, GitOp};
use gpui_kit::*;

use crate::termview::Ask;
use crate::Brambler;

/// ssh does the forwarding; the shell around it ends it when the app goes away.
/// Arguments are positional ($1 forward, $2 host, $3 app pid): nothing is
/// spliced into the script text.
const FORWARD: &str = r#"ssh -o ControlMaster=no -o ControlPath=none -o BatchMode=yes -o ExitOnForwardFailure=yes -N -L "$1" -- "$2" & s=$!
trap 'kill $s 2>/dev/null' EXIT
trap 'exit 0' TERM INT HUP
while kill -0 "$3" 2>/dev/null && kill -0 $s 2>/dev/null; do sleep 1; done"#;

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

    /// Open (or close) an ssh forward from this Mac to a port on the VM.
    pub(crate) fn toggle_tunnel(&mut self, port: u16, cx: &mut Context<Self>) {
        if let Some((mut child, _)) = self.tunnels.remove(&port) {
            // TERM lets the wrapper stop its ssh; then reap it off the UI thread
            let _ = Command::new("kill").arg(child.id().to_string()).status();
            std::thread::spawn(move || child.wait());
            self.say(false, format!("closed the tunnel to :{port}"));
            return;
        }
        // same port locally when free, else any free one
        let local = TcpListener::bind(("127.0.0.1", port))
            .or_else(|_| TcpListener::bind(("127.0.0.1", 0)))
            .and_then(|l| l.local_addr())
            .map(|a| a.port());
        let Ok(local) = local else {
            self.say(true, "no free local port".into());
            return;
        };
        let spawned = Command::new("/bin/sh")
            .args(["-c", FORWARD, "bramble-tunnel", &format!("{local}:127.0.0.1:{port}"), &self.host, &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        match spawned {
            Err(e) => self.say(true, format!("could not start ssh: {e}")),
            Ok(child) => {
                self.tunnels.insert(port, (child, local));
                self.say(false, format!("forwarding localhost:{local} to the VM's :{port}..."));
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(2500)).await;
                    let _ = this.update(cx, |app, cx| {
                        let alive = app.tunnels.get_mut(&port).map_or(false, |(c, _)| matches!(c.try_wait(), Ok(None)));
                        if alive {
                            cx.open_url(&format!("http://localhost:{local}"));
                        } else if app.tunnels.remove(&port).is_some() {
                            app.say(true, format!("the tunnel to :{port} failed (does `ssh {}` work without a prompt?)", app.host));
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }
}
