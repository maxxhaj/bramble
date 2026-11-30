# bramble v2: design

**Goal:** a GPU-drawn command centre for Minhaj's agents and projects on bramble. It must feel instant on the Mac, the Windows laptop and the Android phone, and survive campus wifi, mobile data and switches between them. Nothing is public; it costs nothing to run.

## Why v1 fails
The v1 stack is **ssh → tmux → herdr → agent**. Every layer parses keys and the mouse and redraws the screen, and the terminal emulator on the device redraws it again.

| Symptom | Cause in v1 | How v2 fixes it |
|---|---|---|
| Copy gives garbage | tmux grabs the mouse; the terminal copies tmux's frame | The client owns selection and copies the clean text from the cell model |
| Garbage after a disconnect | Mouse-reporting mode is left on in the terminal | There is no terminal emulator on the device |
| Laptop buttons vanish | herdr has one layout and size for every client | Layout is decided per device; the server only sends state |
| Links 404 / Tailscale-only | Per-project viewer, tailnet IP | Files are opened inside the app through the same connection |
| Drops on wifi ↔ data | TCP ssh dies when the IP changes | QUIC with connection migration, plus a resumable fallback |
| Scrolling stutters / garbles | Scrollback lives in tmux on the server | The client caches scrollback and scrolls natively at 120 Hz |

## Architecture
```
 Mac / Windows (GPUI)        Android (Makepad, later iOS)
        │  bramble-core (Rust): protocol, state, terminal grid, resume
        └────────────┬──────────────┘
          QUIC (iroh)│   or   ssh :443 → `brambled bridge` (stdio)
                     ▼
               brambled (on the VM)
   owns PTYs · alacritty_terminal per session · agent status · tasks · files
```

### Server: `brambled`
- Tokio daemon running as a systemd user service. It replaces tmux and herdr as the owner of the agent terminals, and herd's other tools keep working.
- Each **session** is a PTY (`portable-pty`) plus an `alacritty_terminal::Term`, with grid, scrollback and modes.
- **State sync works like mosh's SSP.** The server keeps the latest screen and a sequence number for each session, and the client acks what it has.
  - On every tick (at most 60 Hz, and only when something changed) the server sends the changed rows since the client's ack.
  - If the client is too far behind, it gets a fresh snapshot instead.
  - Typing is never queued behind old frames: the server always sends the newest state.
- Rows go out as runs of text with style ids, compressed with zstd. A typical change to a Claude Code screen is a few hundred bytes.
- **Scrollback is fetched in pages** when the client asks. The client caches it, so scrolling is local and instant.
- **Agent status** (working / idle / needs you) comes from Claude Code hooks and agy output, posted to brambled's local socket. It reuses the existing herd hooks.
- **Structured state** is sent as typed messages, not pixels: sessions, projects, tasks, alerts and file trees.

### PTY size with several devices
- A PTY has a single size, which caused v1's fights. In v2 the size follows the **device that last typed in that session**, and agents redraw on SIGWINCH.
- Every other device draws the same grid **scaled to fit**. That's cheap because the client draws its own pixels.
- The phone can also skip the grid and show the **agent feed**: status, last output and a reply box.

### Transport
1. **iroh 1.x (QUIC)**
   - Clients dial the server's public key, not an IP.
   - QUIC connection migration keeps the session alive across wifi ↔ data switches.
   - Hole-punching gives a direct path; otherwise it goes through a relay. The relay only sees encrypted packets.
   - Uses n0's free public relays for now. Self-host `iroh-relay` later if needed.
   - **Auth:** each device has an ed25519 key, and brambled accepts only the keys in `~/.config/bramble/devices.toml`. Pairing is done once, over ssh.
2. **Fallback: ssh on :443.**
   - The client opens ssh (the `russh` crate, existing key) and runs `brambled bridge`, which pipes the same protocol over stdio.
   - This is the path we already know gets through campus. Nothing new is exposed.
3. **Resume works the same on both paths.** The client reconnects with `Hello{device, acks}` and gets diffs from where it left off. Reconnect is automatic, with backoff capped at 2 s, and the UI shows "reconnecting" without losing the screen.

Cost: £0. No new public ports beyond the mosh UDP range, which is already open.

### Clients
- **bramble-core:** a shared crate for protocol, connection manager, state store and terminal grid model. It's plain Rust and works with any UI.
- **Desktop (Mac, Windows):** GPUI with gpui-component, plus a terminal view that draws the server's grid.
  - GPUI is what Zed uses: GPU text and 120 Hz.
  - It's mature on macOS and Windows.
- **Android:** Makepad.
  - It draws with its own GPU shaders and already ships on Android (Robrix).
  - GPUI's Android support is experimental. Zed labels it "someday", and the community ports are early, so it isn't ready.
  - bramble-core keeps the switch cheap if GPUI mobile matures.
- **Building:**
  - Mac apps are built on the Mac (`cargo run`).
  - Windows and Android are built in GitHub Actions on a private repo (free minutes), or on the VM with a community aarch64 NDK.

## UX principles (ADHD-friendly)
- **One glance:** the home screen shows what needs you, what's running, and nothing else.
- **Instant:** every key press shows something within one frame, using local echo for typing in the reply box.
- **No modes to remember:** a command palette (⌘K / swipe down) for everything, with shortcuts shown inline.
- **Per-device layouts:**
  - Laptop: a sidebar (collapsible) and a grid of agent panes.
  - Phone: cards; tap one for a full-screen agent, swipe to switch.
- Motion is subtle, with one accent colour and calm when nothing needs you.

## Milestones
| # | Deliverable | Status |
|---|---|---|
| M0 | Design doc, workspace, protocol types | in progress |
| M1 | brambled: PTY sessions, alacritty grid, diff/snapshot protocol, `bridge` stdio transport, a terminal test client | |
| M2 | iroh transport, device keys and pairing, automatic resume | |
| M3 | GPUI desktop client: sessions sidebar, live terminal view, palette | |
| M4 | Agent status from hooks, needs-you alerts, tasks | |
| M5 | Makepad Android client: cards, full-screen agent, reply box, notifications | |
| M6 | File viewer in-app, migrate agents off herdr, retire tmux/herdr | |

## Open questions
- Does campus wifi let UDP through at all? This decides whether iroh goes direct, through a relay, or uses the ssh fallback. The client will report which path it's on.
- Android push notifications when the app is closed: use a foreground service with the iroh connection, or ntfy (self-hosted, free).
