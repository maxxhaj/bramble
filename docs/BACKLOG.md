# Backlog (from Minhaj, 2026-12-01)

Noted for later; current work continues first.

## Security + speed, in parallel with everything
- Every system secured and optimised. Audit brambled's surface (unix socket 0600, QUIC paired devices only, $HOME path guards, Exec/Signal limits) and profile the hot paths (frame diffing, tmux poll, procs sampler).

## Agents / agentic coding: inherit herdr + Orca features
- **Account switch mid-session when limits run out.** herd-account already holds several Claude accounts. When a run hits its usage limit, resume the same conversation on another account (official logins only, ADR 014).
- **Handoffs to other agents, other vendors too** (Claude ↔ agy/Gemini ↔ Codex …): carry the task, diff and summary across.
- **Lead/worker (master/worker) communication:** herdr-style orchestration, message passing, status, and escalation (herd-team v2 / herd-escalate).
- **Collect the rest of the herdr/Orca feature list** and port it: worktree per task, review-and-merge flow, notifications, presets, and so on.

## Coding experience (Minhaj, 2026-12-01 15:20)
- Strategy: use existing open-source engines (GPL OK), not from-scratch builds: Zed's editor/gpui, alacritty_terminal, tree-sitter, LSP servers, iroh, gitoxide/git CLI, ripgrep.
- IDE: full editor (Zed engine), LSP everywhere, debugger (DAP), search/replace, git UI, and a **plugin system** (look at Zed's WASM extension API before inventing one).
- Build along one path, in order, without jumping between features. Order: comms (v12) → security/perf pass → IDE core on Zed → plugins.
