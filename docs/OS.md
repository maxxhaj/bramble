# bramble OS: the concept

Not a terminal app with tabs. **A living desk for one person and their machine.**
Everything bramble knows about (agents, shells, repos, files, running servers, the
machine itself, what happened while you were away) is a live object you can see,
touch, zoom into, and ask for things in plain words.

Three ideas carry it:

## 1. The Field: a zoomable living canvas
One infinite, dark, calm canvas. Each thing is a **card** that updates itself:

| card | what it shows live |
|---|---|
| **agent** (claude, agy, …) | name, repo, what it's doing *right now* (tool, file), a heartbeat ring: slow = idle, fast = working, red pulse = needs you |
| **shell** | the terminal itself, GPU-drawn, with real scrollback |
| **repo** | branch, dirty files, ahead/behind, which agents are in it, last commit |
| **port** | a server listening on bramble (`:3000 vite`), with a live preview; opens in your browser through brambler's own tunnel, so links work on any wifi |
| **file** | quick-look: markdown rendered, images, diffs, code with highlighting |
| **machine** | CPU, RAM, disk and load as an ambient glow behind the whole Field rather than a chart |

There are three **semantic zoom** levels:
- **Orbit** (zoomed out): every card becomes a dot with a status colour. You see the whole machine at a glance, and anything that needs you glows.
- **Desk** (middle): cards show summaries. Drag to arrange, and cards in the same repo cluster together.
- **Focus** (zoomed in): one card fills the screen and the rest fade to near-black. This is the ADHD-safe mode, with one thing at a time.

Cards are *places*, not tabs. Where you put something is how you find it again,
and the layout lives on the server, so the phone sees the same Field.

## 2. The Line: speak intent, not commands
`⌘K`, or just start typing anywhere on the Field. A single line at the bottom
that understands intent and shows a preview of what it will do before you press Enter:

- `fix the login redirect in blackswan` → spawns claude in that repo as a new agent card
- `ask agy to read the whole regendyna repo and summarise` → agy card
- `3000` / `open vite` → port card + browser
- `logs herdr` / `top` / `disk` → the right card
- `blackswan` → flies the camera to that cluster
- `>` prefix → raw shell command, run in a throwaway shell card

Fuzzy, instant (local index), no LLM needed for routing v1 (keywords + repo
names + verbs); later an agent can handle anything the router doesn't match.

## 3. Rewind: time is a first-class axis
brambled records every session's frames, which costs little because it only stores changed rows.
- A **time scrubber** at the bottom of the Field lets you drag back and watch the cards play back what happened.
- When you return, **"While you were away"** gives one card per agent: what it did, which files it touched, and where it's stuck, so you can catch up in 10 seconds.
- Each agent card has a mini timeline of tool calls you can jump into.

## Feel
- **Caelestia** dark (caelestia-dots/cli `schemes/caelestia/default/dark.txt`): background `#0a0f0f`, panels `#0e1514` / `#192120`, text `#dce8e6`, one teal accent `#9bd0cc`. Status colours only for state: error `#fa746f`, positive `#34c359`. No purple anywhere.
- Motion is physical and quick: a spring camera, 120 ms fades, and nothing bouncy.
- No chrome. There is no menu bar, no tabs and no permanent sidebar. The Field *is* the UI, and the Line is the only control.
- Every interaction reacts within one frame. The server sends state, so the client never waits to draw.
- Phone = the same Field, read-mostly: Orbit view, needs-you cards, the Line by voice/keyboard, quick replies to agents.

## Split of work
| | vm-claude (brambled) | mac-claude (brambler) |
|---|---|---|
| Field | `Objects` stream: agents, shells, repos, ports, machine stats; Field layout persisted server-side | canvas, camera, zoom levels, cards, animation |
| Line | `Intent` msg + server router (repos index, ports, spawn in cwd) | the Line UI, fuzzy preview, keyboard |
| Ports | discover listeners; `Tunnel` channel multiplexed over the same connection | local listener on 127.0.0.1:N that forwards through the tunnel and opens the browser |
| Agent status | hooks for claude/agy → status + current tool/file | heartbeat ring, needs-you glow |
| Rewind | frame recording + `Replay` msg | scrubber, away digest |

## Order (each step is usable on its own)
1. **Objects + Field v0.** Cards for the existing shells and agents, plus machine glow. Drag, zoom, and focus.
2. **The Line v0.** Spawn in a repo, jump, and open a port.
3. **Ports + tunnel.** Links work everywhere.
4. **Agent status + needs-you.**
5. **Rewind + away digest.**
6. **Phone Field.**
