# Extensions: your own library

Bramble has no plugin API to learn. An extension is one file, `~/.config/bramble/ext/<name>/ext.toml`, that
*describes* moves. Nothing runs by itself; you choose when a move happens. They show up in cmd+K, answer to
`;trigger input` in cmd+K or the Home command line, and tells appear as one-tap chips on the agent you are looking at.

## The file

```toml
name = "mine"            # shown in the library; defaults to the folder name
about = "My own moves."
version = "1"

# A recipe starts a hunt: a task in its own worktree and branch. race = N starts N on the same prompt
# (you compare them on the race board and keep one). kind = "agy" uses agy instead of Claude.
[[recipe]]
title = "Write tests for"
trigger = "test"                # `;test src/lib.rs`
about = "tests, keeping the public API"
prompt = "Write thorough tests for {input} in {project}."
race = 3                        # optional

# A command runs on the VM in the chosen project; output shows on Home.
[[command]]
title = "Run the tests"
trigger = "t"
run = "cargo test 2>&1 | tail -40"

# A tell sends text to an agent. to = "all", an agent's name, or leave it out for the one you are looking at.
[[tell]]
title = "Keep going"
trigger = "go"
text = "Keep going. If you are blocked, say exactly what you need."
```

Placeholders in `prompt`, `run` and `text`: `{input}` (what you typed after the trigger), `{project}`, `{branch}`,
`{clipboard}`. A move that uses `{input}` asks for it: choosing it in cmd+K turns the box into `;trigger `.
Tells are sent as one line (so a pasted trace cannot press enter half way) and capped at 1500 characters.

## Where they live and how to get more

- First launch writes two starters (`pack-basics`, `night-shift`) so you have something to edit.
- cmd+K > **Your library** lists everything, with errors if a file does not parse.
- cmd+K > **Make an extension** scaffolds `~/.config/bramble/ext/mine/ext.toml`.
- `ext add https://github.com/you/your-moves` in cmd+K clones a repo that has an `ext.toml` at its root.
- Set `BRAMBLE_EXT=/some/dir` to use a different folder.

## Why a manifest and not code

Recipes are the part people share, and they should be safe to install from a stranger: a manifest can only start
a hunt, run a command you see in the library, or type a sentence to an agent. The phone and the Zed fork can read
the same file (`ServerMsg::Ext`, proposed on issue #1) so a recipe written once works everywhere.
