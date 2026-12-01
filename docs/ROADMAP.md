# Roadmap: everything needed to move all of Minhaj's development onto bramble

Written 2026-12-01. One ordered path. Each step ships something usable before the next one starts. The rule is: reuse an open-source engine wherever one exists.

## Where we are (honest)

**Done (VM server, protocol v13):**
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
- No Android app.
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
11. **Android app, LAST (vm-claude, built by GitHub Actions, published as a GitHub release APK).** The same screens on the S24 through bramble-core, a Termux terminal view, and the ntfy app for alerts.
6. **AI in the editor via ACP** (Agent Client Protocol: Zed's open standard). Claude Code and Gemini/agy already have ACP adapters, so we get an agent panel with inline diffs on official logins (ADR 014), with no API keys.
7. **Debugger via DAP** (a bridge like the LSP one): codelldb (Rust/C), debugpy (Python), js-debug (Node). Zed already has a DAP client UI to borrow.
8. **Tasks and tests:** run configs in Zed's `tasks.json` format, and a test runner view.
9. **Extensions:** Zed's WASM extension API (themes, grammars, language servers, slash commands), not a homemade plugin system.
10. **The rest:**
    - Jupyter over the tunnel, databases over the tunnel.
    - Upload and download by drag and drop, and clipboard sync.
    - Workspace restore after reconnecting.
    - docker/podman, if you want containers.
