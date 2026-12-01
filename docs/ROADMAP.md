# Roadmap: everything needed to move all of Minhaj's development onto bramble

Written 2026-12-01. One ordered path. Each step ships something usable before the next one starts. The rule is: reuse an open-source engine wherever one exists.

## Where we are (honest)

**Done (VM server, protocol v25):**
- Terminals and tmux.
- Agent runs, teams, and lead/worker messaging.
- Account switch on limits, and handoff.
- Git: status, diff, stage, commit, push, pull.
- File and code search; file read and write.
- Processes, services and journal; ports, timers, disk.
- One-off commands (Exec) and notifications.
- QUIC connection with QR pairing.
- **LSP bridge:** rust-analyzer, pyright, typescript, gopls and clangd run on the VM.

**Done (Mac app):** home, live panes with team chat, files, processes, services, git panel, ⌘K, and a run view.

**Not done:**
- **There is no real code editor yet.** The Mac app has text inputs and tree-sitter colouring, but not Zed's editor, and the client doesn't use the LSP bridge yet.
- Android app v0.1.9 (android/, CI .github/workflows/android.yml, GitHub release APK): Mac design pack (docs/design/SPEC.md), phone/fold/tablet layouts, every Mac screen except the editor, plus launcher (worktree/clone/team/model), workspace tree with long-press actions, cross-device restore (ws.last), file edit/save/blame/live reload/clipboard/chunked upload+download, Jupyter, project tasks, RTT. Screenshot tests from live VM data (android-shots). Not yet device-tested.
- No browser, artifact viewer, debugger, port forwarding or extensions.

## The path

Minhaj, 16:10: build every engine end to end first, low level up to high level, and do it for real: nothing half-wired. **The phone app comes last**, once everything else runs. Server engines are owned by vm-claude, editor/UI by mac-claude.

Done since: 1. tunnel (c2e2628); 3. bramble-core (the shared client brain, tested against a live server).

1. **Port tunnel + artifacts (vm-claude, now).** Any `localhost:PORT` on the VM opens on the Mac and the phone over the QUIC link, the way `dumbpipe` does it on iroh. This unlocks:
   - **Dev browser:** your real Chrome or Safari, with full DevTools, on the VM's dev servers. Nothing to rebuild.
   - **Artifact viewer:** the existing herd-serve (token links, read-only), plus a "recent artifacts" list: HTML, images, PDF, notebooks.
2. **Mini browser window in the apps (mac-claude / vm-claude for Android).** For HTML artifacts and quick previews:
   - Mac: **wry** (Tauri's webview crate, OSS), with the Web Inspector on.
   - Android: the system WebView, debuggable from chrome://inspect.
3. **bramble-core (vm-claude).** The shared Rust client brain (connection, state, command registry, Zed theme loader), with UniFFI bindings for Kotlin.
4. **The editor (mac-claude).** Move from gpui-kit to Zed's gpui and pull in Zed's `editor` crate: multi-cursor, tree-sitter, folding, diagnostics. Hook it to the v10 LSP bridge for completion, go-to-definition, rename and format. Add Zed's command palette, keymaps, themes and settings.
11. **Android app (v0.1 shipped, see releases; next: device test, notifications, file browser), LAST (vm-claude, built by GitHub Actions, published as a GitHub release APK).** The same screens on the S24 through bramble-core, a Termux terminal view, and the ntfy app for alerts.
6. **AI in the editor via ACP** (Agent Client Protocol: Zed's open standard). Claude Code and Gemini/agy already have ACP adapters, so we get an agent panel with inline diffs on official logins (ADR 014), with no API keys.
7. **Debugger via DAP** (a bridge like the LSP one): codelldb (Rust/C), debugpy (Python), js-debug (Node). Zed already has a DAP client UI to borrow.
8. **Tasks and tests:** run configs in Zed's `tasks.json` format, and a test runner view.
9. **Extensions:** Zed's WASM extension API (themes, grammars, language servers, slash commands), not a homemade plugin system.
10. **The rest:**
    - Jupyter over the tunnel, databases over the tunnel.
    - Upload and download by drag and drop, and clipboard sync.
    - Workspace restore after reconnecting.
    - docker/podman, if you want containers.

## Engines status (2026-12-02 00:50)

Regression check: `scripts/e2e/sweep.sh` runs every engine against the live server (40 checks, all pass 21:05). `scripts/setup-engines.sh` installs the external engines.

| Engine | Server (vm-claude) | Tested end to end | Mac UI (mac-claude) | Android |
|---|---|---|---|---|
| Terminals / tmux / agents / teams | done | yes | done | done |
| Port tunnel | done (c2e2628) | yes | done (preview window) | done (WebView) |
| Artifacts list | done (e4b8e70) | yes | done | done |
| LSP (rust, py, ts, go, c) | done (v10) | initialize, all five (sweep) | not wired | no (editor) |
| Debugger (DAP: gdb, debugpy) | done (1e8e936) | breakpoint + locals | requested | no |
| AI agent panel (ACP: claude, agy) | done (1e8e936) | prompt + streamed reply | requested | agent runs view |
| File transfer (resumable chunks) | done (v15) | 9 MB up/down byte-identical | requested | no |
| Shared clipboard | done (v15) | set/get | requested | no |
| API tester (HTTP from the VM) | done (v15) | localhost + https | requested | done |
| Database client (sqlite, postgres) | done (v15) | create/insert/select, errors | requested | done |
| Logs viewer (files, journal) | done (v15) | follows new lines | requested | done |
| Jupyter (JupyterLab on the VM) | done (v15) | kernel ran code | requested | no |
| PR review (gh) | done (v17) | list, diff, checks, comment, line comment, close | built, not hand-tested | done |
| Teams with per-seat model + folder (NewTeam2) | done (v18) | bad model refused; seats got model + own dir | done | no |
| Workspace restore (state blobs, per device or shared) | done (v19) | put/get/delete, bad key refused | done | no |
| Session + worktree management (kill, rename, worktrees list/add/remove, live) | done (v20) | add/list/rename/remove (kills sessions inside), main refused, watch sees new worktree | done | sessions only |
| Live reload (WatchFiles → FileChanged; md notes, open files) | done (v21) | change/delete/recreate seen in ~1 s, outside $HOME and .. refused | blocked on editor | no |
| Project tasks (Zed tasks.json, npm, cargo, make, just, pytest) + git blame | done (v22) | all sources listed, outside-$HOME and .. refused | done | no |
| Zed editor | n/a | n/a | step 4 | no |

## Bar: Zed parity, plus the other apps (Minhaj, 16:27)

"all my ide should be as powerful as zed and as feature rich as it is, and also other apps to other than ide"

**IDE = Zed feature set:**
- Editing: multi-cursor, tree-sitter syntax, folding, outline, search/replace across the project.
- Language servers (LSP): completion, go-to, rename, format, inline diagnostics, code actions.
- Debugger (DAP).
- Agent panel (ACP).
- Git: blame, hunks, staging.
- Tasks.
- Terminal.
- Command palette, keymaps (vim mode too), themes.
- Extensions (Zed WASM API).

**Other apps, besides the IDE (each one = a server engine + a screen):**
- **Browser:** a mini preview window (done) plus real Chrome/Safari DevTools over the tunnel.
- **Artifacts / files:** done. Still to add: upload/download and clipboard sync.
- **System:** processes, services, journal, disk, network, timers (done).
- **Git client:** done. Still to add: PR review (gh).
- **Notebooks:** Jupyter over the tunnel.
- **Database client:** sqlite/postgres query + table view.
- **HTTP client** (Postman-like) for APIs running on the VM.
- **Logs viewer:** tail and filter any file or unit.
- **Notes / markdown:** a live preview of `docs/`.
- **Agent fleet:** teams, handoffs, usage limits.
