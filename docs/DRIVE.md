# bramble-drive: think in the Claude app, work in bramble

`services/drive` is an MCP server (stdio). The Claude app, Duet or Claude Code connects to it and can run bramble for you:
plan and talk there, while sessions, worktrees and agents are started and steered here.

Tools: `projects`, `sessions`, `new_project`, `new_session` (agent claude/agy/shell, optional prompt, optional worktree),
`send` (type a prompt into a session), `read` (its screen), `close_session`, `artifacts`.

## Connect (no public port: it rides your ssh to the VM)

```
cargo build --release -p bramble-drive
cp target/release/bramble-drive ~/.local/bin/
```

Claude Code:   `claude mcp add bramble -- ~/.local/bin/bramble-drive --ssh bramble`

Claude desktop (`claude_desktop_config.json`):

```json
{ "mcpServers": { "bramble": { "command": "/Users/YOU/.local/bin/bramble-drive", "args": ["--ssh", "bramble"] } } }
```

On the VM itself (agents driving other agents): `bramble-drive` with no flag uses brambled's local socket.

## Rules it keeps

- It sends only what a person at the Mac app could send. `send` is a prompt, tagged "from drive"; it is never an approval,
  and agents still stop and ask the human for anything risky.
- Names are letters, digits, `. _ -`. New projects get git and a first commit so worktrees work.
- Nothing is stored; each call reads the live state.
