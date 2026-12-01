# bramble is a workflow orchestrator, not a terminal

Agents are **structured runs**, not terminals. brambled drives the official
CLIs through their machine protocols (no proxies, own logins):

| agent  | protocol                                                    |
|--------|-------------------------------------------------------------|
| Claude | `claude -p --input-format stream-json --output-format stream-json --permission-prompt-tool stdio` |
| agy    | ACP over stdio (`agy acp`): `initialize`, `session/new`, `session/prompt`, `session/update`, `session/request_permission` |

Both become one transcript of `Block`s (`bramble-proto`), which every device
**draws natively**. No terminal cells, so nothing smudges and copying just works.

## Objects

- **Run**: one agent conversation, with `RunInfo { status, activity, cost_usd, model, role }`.
  Status is real (from the protocol), not guessed from the screen.
- **Block**: one of `User`, `Text` (markdown, grows while streaming), `Thinking`,
  `Tool { kind, title, detail, state, output, diff }`, `Ask { options, answered }`,
  `Plan`, `Notice`, or `TurnEnd { cost, duration }`.
- **Task**: one goal is one git worktree (`~/work/.wt/<repo>/<slug>-<id>`, branch
  `bramble/<slug>-<id>`) with a lead run, plus optional workers (`StartRun { task }`).
  Its state is `Working`, `NeedsYou`, `Review`, `Merged` or `Discarded`, and it keeps live +/- stats.
  The flow is: review the diff, leave line notes (sent to the lead as one message),
  then Commit, open a PR, Merge, or Discard. Your checkout is untouched until Merge.
  Merge refuses if your checkout is dirty or on another branch.

## Protocol (v4)

```
→ StartRun{kind,cwd,prompt,task,model}  ← Transcript{run,0,blocks}, RunStarted{run}
→ OpenRun{run}                          ← Transcript, then Block{run,index,block} (replace-or-push)
→ Prompt{run,text}  Answer{run,block,option}  Interrupt{run}  StopRun{run}  CloseRun{run}
→ NewTask{repo,title,prompt,kind}       ← Tasks(..), Transcript+RunStarted for the lead
→ GetDiff{task}                         ← TaskDiff{task,files:[FileDiff{path,added,removed,hunks}]}
→ Review{task,notes:[LineNote{path,line,text}]}
→ TaskAction{task, Commit|PullRequest|Merge|Discard}
← Runs(all) on Hello and on start;  RunInfo(one) on every status/activity change;  Tasks(all)
```

Block events are sent only for runs the device has open. Every device gets `RunInfo`.

## The UI (brambler): three surfaces, no terminal grid by default

1. **Board** (home): tasks and runs as cards, grouped by attention, with
   *Needs you* first, then *Working* (live activity line, elapsed, cost), then *Review*
   (+/- and files), then *Done*. One keystroke answers an Ask from the card itself.
2. **Run view**: the transcript drawn as a document. Markdown text, collapsible
   thinking, tool rows with icon + title + state and expandable output, inline
   diffs with syntax colour, Ask as real buttons, a sticky plan, and a composer at the bottom.
3. **Review**: a file list, a side-by-side or unified diff, clicking a line to add a note,
   and a bar with *Send notes · Commit · PR · Merge · Discard*.

Terminals remain one kind of card (shells, servers, a TUI), not the frame of the app.

Use the `anti-ui-slop` skill (`.claude/skills/anti-ui-slop`): real data, every
state (loading, empty, error, disabled), and render, look and fix.

## CLI (test client)

```
bramble agent claude|agy CWD "prompt"   # BRAMBLE_ANSWER=0 auto-answers, BRAMBLE_MODEL=haiku
bramble runs | tasks
bramble task REPO "title" "prompt"
bramble diff TASK
bramble act TASK commit|pr|merge|discard
```
