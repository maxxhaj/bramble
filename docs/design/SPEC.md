# Bramble design spec (what the Mac client does today; the phone should match)

Source of truth is the code in `crates/brambler/src/` (`view.rs` tokens, `fx.rs` easing, `radial.rs`, `spaces.rs`, `launch.rs`).
Screenshots are in `docs/design/mac/` (retake all with `docs/design/capture.sh`; they use demo data, so lists are mostly empty, and `prs.png` shows the *loading* state).

## 1. Tokens

| token | hex | use |
|---|---|---|
| BG | `070707` | window, terminal background |
| PANEL / PANEL_HI | `0e0e0e` / `181818` | cards, sidebar / hovered or selected card |
| LINE | `262626` | 1 px borders and dividers |
| FG | `e6e1dc` | primary text (bone) |
| MUTED / FAINT | `9a938e` / `5e5955` | secondary / tertiary text, inactive icons |
| STEEL | `b9b2ac` | unfocused icon and button text |
| BRONZE | `3d3834` | ornament border (top bar) |
| ACCENT | `c8443d` | **only** focus, selection, primary action |
| GREEN `8fb67a` | idle, live, ok |
| AMBER `d9a441` | working |
| RED `ff6b3d` | needs you, errors (flame, distinct from ACCENT) |
| SLATE `c98f5f` | memory gauge (copper) |

Rule: everything is black/grey; **red appears only on focus, hover or selection.** No blue, no purple.

Type: one face everywhere, **Monaspace Krypton NF** (bundled, OFL; Nerd Font glyphs included). Sizes: body 12–12.5, small 10–11, section label 10 uppercase, titles 15, big numbers 28+. Terminal cell: 8×16 px at 13 px.
Radius: cards 10–12, buttons 4–6, pills fully round. Borders 1 px `LINE`. Square pips (6 px) for status, keycap-style hints.
Spacing: page padding 14, gap 10, header row 26 (pane header), top bar 40.

## 2. Frame (every screen)

- **Top bar, 40 px**: traffic lights (Mac only), `bramble / <screen>`, then right side: `cpu`, `ram`, `load`, connection dot + host + `via quic|ssh`, **+ New** button. Bronze bottom border.
- **Right rail, 62 px**, fixed, never hides: `+` (gold/bronze ring) on top, then home, live, files, git, preview, client, procs, services; bottom: search, spaces. Active item has a 3 px ACCENT bar and tinted background. A needs-you count badge pulses on `live`.
- **Left workspace list, 300 px**, docked by default (toggle with the `spaces` rail item): projects → worktrees → sessions (see §4).
- Body is the area between them. Screens rise in (340 ms, out_quint, 12 px upward slide + fade).
- **Connection states** (top bar dot): green = connected, amber pulse = connecting, red = lost with the line "lost <host>, reconnecting. Your runs keep going there." Never block the UI while offline: show last data, dim it.

## 3. Screens: what is on them and what feeds them

(The ServerMsg column is from memory of the Mac code and is approximate: `crates/bramble-proto/src/lib.rs` is the authority on exact names. Tell me where it is wrong and I'll fix this table.)

| screen (rail item) | content | ServerMsgs |
|---|---|---|
| **home** (`home.png`) | 3 columns: needs-you/working/idle agent cards; big ring gauges for cpu, memory, then disk/net/uptime/ports; task box at the bottom (“describe a task, enter starts it”, model + project chips) | `Stats`, `Tmux`, `Processes`, `Ports` |
| **live** | tiled terminal panes (tmux attach), 26 px header each: pip, name, status word, queue badge, split / zoom / close; team side panel for lead+worker teams; empty state = picker grid of sessions | `Spawned`, `Screen*`, `Tmux`, `TmuxHistory` |
| **files** (`files.png`) | directory list, file preview, editor (syntax highlighted, line numbers, ⌘S save), upload/download strip | `Dir`, `File`, `WriteDone`, `ChunkAck`, `Chunk` |
| **git** (`git.png`) | status list, diff, commit box, tasks, “pull requests” button | `Git*` |
| **prs** (`prs.png`) | list with badges (draft, checks, review) → detail: head, comment box, approve / request changes / check out / merge (method) / close, coloured diff rows | `Prs`, `PrGet`, `PrDone` |
| **preview** (`preview.png`) | address bar (port or URL), embedded browser with inspector, artifacts list | `Artifacts`, QUIC forward `bramble-fwd/1` |
| **client** (`api-db.png`) | tabs API / DB; request editor + result, SQL editor + table | `Http`, `DbQuery` |
| **procs** (`procs.png`) | table: pid, cpu, mem, command; signal / kill with confirm | `Processes` |
| **services** (`services.png`) | systemd units, journal pane | `Units`, `Journal` |
| **logs** | follow journal / unit / file, regex filter, copy | `Tail` |
| **search** (⌘K / palette) | fuzzy list: screens, actions, files, sessions, project tasks (“run: label”) | `SearchResults`, `ProjectTasks` |
| **launcher** (`launcher.png`) | place (new project / existing / new worktree), who (solo / team + seats), model per seat | `Worktrees`, `WorktreeAdd`, `NewTmux`, `NewTeam2` |
| **radial** (`radial-*.png`) | ring at the cursor: start (Claude Code, agy, shell, team, search, workspaces) or go (home, live, files, git, preview, client, procs, services); numbers 1–8 pick | none |
| **pair phone** (`pair.png`) | QR + countdown + text link | `PairLink` |

Each screen needs the four states: **loading** (dim text “asking …”), **empty** (one line saying what to do), **error** (RED text + retry), **offline** (last data dimmed).

## 4. Workspace list

Project row (chevron, name, `±N` dirty/changed badge) → worktree rows (branch, `main` tag) → session rows (pip colour = status, name, status word). Hover-only icons: new session, rename, close. Close of a *working* session needs a second click (armed state, text turns RED). Trash a project / remove a worktree are also two-click. Filter box on top; `+` opens the launcher; refresh.

## 5. Motion

Easing: `out_quint(t)=1-(1-t)^5`; `out_back(t)=1+2.45(t-1)^3+1.45(t-1)^2` (small overshoot).
| thing | duration | easing |
|---|---|---|
| screen change | 340 ms | out_quint, rise 12 px + fade |
| ring menu: scrim | 200 ms | out_quint (0→50 % black) |
| ring menu: ring | 320 ms | out_quint scale |
| ring menu: core | 380 ms | out_back pop |
| ring menu: slot i | 300 + 45·i ms | out_back, spiral out from the core |
| launcher / palette | 300 / 280 ms | out_back rise |
| toast | 320 ms | out_back slide in |
| needs-you badge | 1.2 s loop | pulse opacity 0.5↔1 |
Each animation plays once per opening (re-keyed by a counter).

## 6. How I would fold it to a phone (my call; follow it unless it fights Compose)

- **compact < 600 dp:** one pane + **bottom bar** with 5 items: home, live, files, git, more. `more` opens the **radial menu as a bottom sheet** (same 8 + search + spaces + pair). The workspace list is a left drawer (swipe / hamburger). The top bar shrinks to name + connection dot + RTT; vitals move into `home`.
- **medium 600–840 dp:** keep the 62 dp **rail** (as on Mac) + one pane; drawer for the workspace list.
- **expanded ≥ 840 dp (fold/tablet):** rail + workspace list (300 dp) + pane; terminal tiles up to 2.
- **Tabs (bottom bar):** home, live (terminals), files, git. **Behind “more”/radial:** preview, client, procs, services, logs, PRs, search, pair, settings.
- Terminal: soft keyboard row (esc, tab, ctrl, arrows, | / ~ -); long-press selects; **attach with `AttachTmuxView{ignore_size:true}`** when the Mac has the session open, so the phone never reflows the Mac window.
- Phone-only: **Pair** screen scans the QR from the Mac (`bramble://pair?server=…&token=…`).
- Haptics on ring/slot selection; same motion table (durations are fine on phone).

## 7. Icons

Lucide names used by the Mac rail/radial: `layout-grid` (home), `square-terminal` (live), `folder-open` (files), `git-branch` (git, PRs), `globe` (preview), `braces` (client, API, DB), `cpu` (procs), `server-cog` (services, logs), `search`, `panel-left` (spaces), `bot` (Claude Code), `sparkles` (agy), `terminal` (shell), `users` (team), `copy`, `smartphone` (pair), `plus`.
The **wolf set** (rail icons for home, live, files, git, preview, client, procs, services, search, spaces, plus per-agent marks and the wolf watermark) is generated by `crates/brambler/assets/brand/make_icons.py` / `make_face.py`; SVG art for screens is `assets/brand/art-*.svg`. Own art, except wolf-howl and direwolf from game-icons.net / Lorc (CC BY 3.0, see `ATTRIBUTION.md`).
