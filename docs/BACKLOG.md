# Backlog (from Minhaj, 2026-12-01)

Noted for later; current work continues first.

## Security + speed, in parallel with everything
- Every system secured and optimised. Audit brambled's surface (unix socket 0600, QUIC paired devices only, $HOME path guards, Exec/Signal limits) and profile the hot paths (frame diffing, tmux poll, procs sampler).

## Agents / agentic coding: inherit herdr + Orca features
- **Account switch mid-session when limits run out.** herd-account already holds several Claude accounts. When a run hits its usage limit, resume the same conversation on another account (official logins only, ADR 014).
- **Handoffs to other agents, other vendors too** (Claude ↔ agy/Gemini ↔ Codex …): carry the task, diff and summary across.
- **Lead/worker (master/worker) communication:** herdr-style orchestration, message passing, status, and escalation (herd-team v2 / herd-escalate).
- **Collect the rest of the herdr/Orca feature list** and port it: worktree per task, review-and-merge flow, notifications, presets, and so on.
