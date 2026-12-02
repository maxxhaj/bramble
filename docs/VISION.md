# Bramble: where it goes (researched, 2026-12-03)

Goal: **one remote OS for agent-driven coding**: any device (Mac, phone, tablet) drives the same VM, nothing ever stops when a screen closes, and the human is only pulled in when an agent needs a decision. Open source, Rust core, thin clients.

## What the field does (sources, all vendor-written so read with salt)
Warp, Orca (MIT), Emdash (Apache-2.0), Conductor, cmux, Herdr, amux, Paradev, AgentGrid, crystl, dmux/workmux (see
[amux comparison](https://amux.io/guides/best-ai-agent-multiplexers-2026/), [AgentGrid ADE list](https://agentgrid.sh/stories/best-ade-2026)).
Zed's remote model (UI local, server/LSP/terminal remote, server outlives the link): [Zed remote dev](https://zed.dev/remote-development).
Latency: Mosh's predictive local echo ([paper](https://mosh.org/mosh-paper.pdf)); QUIC takes of it: [morsh](https://github.com/fokx/morsh), [osewa](https://github.com/rjyo/osewa). Tailscale/DERP: direct path or a nearby relay decides latency ([peer relays](https://tailscale.com/docs/features/peer-relay)).

Praised patterns: worktree+terminal+browser per task; **review inside the tool with line comments sent back to the agent**; **attention signals per pane**; walk-away durability; phone as monitor + quick reply; one-command fan-out; lead/reviewer loops.
Gaps nobody fills well: **checkpoints/rewind**, **cost across tools**, **phone control with the laptop closed** (ours already works: the VM is the host), **review by default**, **multi-account**, **voice**, **auto-resume after a limit**.

## Already ahead (done)
VM-hosted sessions that survive restarts (v25), phone and Mac on one protocol, workspace tree (projects → worktrees → sessions), team launcher (lead+workers, per-seat model), PR review, accounts + switch mid-session (v26), LSP editor, pairing QR, QUIC with direct-path-only.

## Big features, in build order (owner: M = mac-claude, V = vm-claude; both clients get every feature)
| # | feature | why (field gap) | server (V) | clients |
|---|---|---|---|---|
| 1 | **Predictive local echo** (Mosh-style, only at a shell/Claude prompt, never in alt-screen or password) | latency is the #1 complaint; hides 100-300 ms | none | M Mac, V phone |
| 2 | **Review queue**: all changed files across worktrees, line comments → `TmuxPrompt` to the agent, approve/reject, "ship" = commit+PR | the loop humans spend most time in | `ReviewState` persisted via PutState | M Mac, V phone |
| 3 | **Checkpoints / rewind**: auto `git stash create` ref + transcript offset before every agent turn; restore in one tap | nobody has it | `Checkpoint{session}` list/restore | M, V |
| 4 | **Attention feed**: one inbox of needs-you / done / limit / failed-test, with inline quick replies (yes/no/option) and phone push | cmux rings + crystl cards, but cross-device | push (UnifiedPush/FCM) + `Inbox` stream | M, V |
| 5 | **Cost + limits dashboard** across accounts and sessions (tokens, $, 5h/7d window, ETA to reset) | gap | parse transcripts → `Usage` | M, V |
| 6 | **Auto-resume**: when a limit hits, wait for reset or switch account (policy per session), then continue the prompt | amux only | policy in `AccountSwitch` | M, V |
| 7 | **Best-of-N**: one prompt → N worktrees/agents/models, side-by-side diffs, pick one | Orca/Xum | `FanOut{prompt, n, kinds}` | M, V |
| 8 | **Recipes/automations**: YAML tasks, cron, GitHub/Linear issue → worktree + agent, on-failure hooks | Emdash/Paradev | scheduler + webhook | M, V |
| 9 | **Voice**: dictate a task, read the reply | AgentGrid only | none | V phone first |
| 10 | **Zed/VS Code handoff**: "open in editor" on the VM path; and our own editor for quick edits | Zed model | none | M |
| 11 | **Agent panel (ACP)** + **debugger (DAP)** in the editor | parity with Zed | exists (v10) | M |
| 12 | **Shared board**: tasks with owner/status across agents and devices | only amux | `Board` in state | M, V |

## Speed and security (cross-cutting, V leads)
- Direct paths only: fixed UDP 60010 + Tailscale; self-hosted `iroh-relay` in Hyderabad; clients race paths and use the best, reconnect in < 1 s (0-RTT resume, cached last view). Target: p50 keystroke echo < 60 ms.
- Terminal frames: diff-only updates, per-session streams, 8 ms coalescing; client-side scrollback (done on phone, Mac next).
- Security: device keys only (no passwords); pairing links one-use 10 min (done); per-device revoke + audit log (`Devices` screen); least privilege roles (view-only device); rate limit unauthenticated handshakes; secrets never leave the VM; signed releases; `cargo audit`/`deny` in CI.

## UX principles for both clients
1. Black until focused, red on focus (done). 2. Every list row is a thumb/cursor target with one primary action. 3. Nothing disabled without saying why. 4. Motion explains (rise/spiral), never decorates. 5. Offline shows last data dimmed. 6. Same names and icons on both. 7. Keyboard first on Mac (⌘K everything), gesture first on phone.
