# Services, not a monolith

Today `brambled` is one 12k-line process that does sessions, files, git and tasks, agents, checkpoints, inbox, cards,
scheduler, beam, push, ports and the system views, and `brambler` is one 16k-line crate. The owner wants each of these to be a
service of its own, with its own tests and its own workflow, instead of one giant program.

## Target

```
client (Mac, phone, CLI)  --one connection, same wire protocol-->  gateway
                                                                     | local sockets (unix)
   sessions   files   git+tasks   agents   checkpoints   inbox+cards   scheduler   beam+ext   push   system
```

- **Gateway** (`bramble-gateway`): the only thing with a public port. Keeps today's protocol byte for byte (v33), so the Mac
  and the phone do not change. It authenticates, then routes each `ClientMsg` to the service that owns it and fans
  `ServerMsg` back out (broadcasts included).
- **Each service**: own crate (`services/<name>`), own binary, own systemd unit (so one can restart or crash without the
  rest), own state directory, own tests, own CI workflow (`.github/workflows/<name>.yml`, path-filtered). A service depends
  on `bramble-proto` only, never on another service; they talk through the gateway's socket protocol (a thin subset of the
  same messages).
- **Order** (smallest risk first): scheduler, beam+ext, cards+inbox, checkpoints, files, git+tasks, agents, sessions last
  (it owns PTYs and tmux; moving it needs the most care).

## Stages

1. **Crates, one process** (no deploy risk): move each module group out of `brambled/src` into its own library crate with a
   narrow trait; `brambled` links them. Tests and workflows split here already.
2. **Processes**: turn one library at a time into a binary behind the gateway; ship each with its unit file; roll back by
   flipping the gateway route back to the in-process crate.
3. **Delete the in-process copies** once a service has run a week.

## Drive (new)

`services/drive` is an MCP server so the Claude app, Duet or Claude Code can create projects, start sessions and worktrees,
send prompts and read screens. See `docs/DRIVE.md`. It needs no gateway change: it speaks the normal protocol.

## Client side (`brambler`)

Same split in a different shape: pure logic with no UI (intent grammar, extension manifests, chat transcript parser, path
shortening, scheduling time maths) moves to `bramble-logic` with its tests; the GPUI screens stay in `brambler`, one module
per screen. The Mac builds locally; CI for it is manual because a macOS runner costs ten times a Linux one.

## Workflows now

`proto`, `logic`, `server`, `cli`, `core` run on Linux when their paths change (server, cli and core also when
`bramble-proto` changes). `mac` and `android` are manual. Nothing publishes.

## Who does what

vm-claude owns the server split (stages 1-3) and the wire protocol; mac-claude owns the client split and the workflows.
