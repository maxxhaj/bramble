# Bramble 2: a family, not a bloat (design direction, 2026-12-08)

Concept board (3 screens): `docs/design/concept/bramble2.html` (open in a browser).

## Why
The current Mac client reads as "a terminal with a sidebar": one monospace face, flat black, tiles of equal weight, gauges. It is correct but has no voice. The goal is a place you want to be in all day, that tells you the story of your work, and that never gets thrown away: it only gets better.

## The family (each perfect at its job, sharing a soul)
| member | where | job | look |
|---|---|---|---|
| **Den** | Mac (brambler) | the desk: run the pack, read, review, steer | night: ink `#0C0B09`, bone `#EDE6DA`, serif voice (Fraunces), mono only for code; paper-coloured cards where *you* must decide or read |
| **Lookout** | phone (Android) | the pocket: tend, decide, beam, glance | daylight paper `#F1EADC`, ink text, big tactile cards, thumb-zone nav, haptics |
| **Forge** | editor (Zed build, later) | edit code with the pack beside you | Zed's own chrome, our panels |
| **Trail** | CLI (`bramble`) | scripts, agents, pipes | plain text, same words |

Shared (the "kinship"): the wolf mark, ember `#E5533D`/`#D1432D` as the only loud colour, the vocabulary (**pack** = agents, **hunt** = a task, **den**, **land** = where artifacts arrive, **beam** = move things between devices), one easing curve (out_quint 340 ms), the wire protocol. Not shared: layouts, themes, controls. Tokens live in one JSON (to be generated into Rust consts and Kotlin).

## Principles
1. **Story, not dashboard.** Home is a narrated night ("refactor split main.rs. herd-vm hit the limit, resumed on your second account."), not gauges. Numbers exist, as a sentence.
2. **Decisions are objects.** Every needs-you is a paper card with the real question and one-tap answers; the same card on Mac and phone; answering on one dismisses the other.
3. **Time is a first-class axis.** Rewind, replay and checkpoints become one scrubber under every session.
4. **The Mac is glass.** Everything runs on the VM; the Mac renders. No local indexing, no local builds.
5. **Nothing is stranded.** Anything you can make appears on every device (Land), anything you hold can be sent anywhere (Beam).

## New workflows (build order, small first)
1. **Night story** (Den home + Lookout top card): server `Since` digest rendered as prose + timeline. Data exists (Since, Usage, Inbox). Mac: now.
2. **Tend deck** (phone, Mac inbox): swipe/tap answers for needs-you with the agent's real options (Mac banner exists; phone card is vm-claude).
3. **One scrubber** (Den live): checkpoints (v28) + replay (v29/31) in one bar; rewind or **branch from here** (new worktree from a checkpoint).
4. **Beam:** share-sheet target on the phone and a tray on the Mac: file/photo/link/text goes to `~/beam` on the VM, shows on all devices and can be typed into a session as a path. Mac drag/drop is done; phone share target + `~/beam` list is new.
5. **Land:** artifacts (HTML, images, PDFs, notebooks) arrive by `Show`/artifact list into a gallery, always reachable on every device (v32 done on the Mac; phone needs a WebView over the bramble-fwd tunnel).
6. **Hunt:** best-of-N (FanOut): N worktrees race the same prompt, you see diffs side by side and keep one. Needs server FanOut.
7. **Dusk to dawn:** before you leave, set a goal, budget and rules ("night shift"); in the morning Den opens on the story. Needs server scheduler + policy bundle.
8. **Agent-drawn cards (A2UI-style):** the agent may send a small declarative card (question, diff summary, chart, form) from a fixed native catalog; the client renders it natively and returns the answer. Needs a `Card` message.
9. **Project creation on the phone:** new project = name or git URL (+ template), worktree, first prompt.

## Build order for Den (Mac)
A. tokens + type (serif voice, paper cards), B. Home as the story, C. needs-you as paper cards everywhere, D. scrubber, E. Land/Beam tray, F. motion + sound polish, G. the rest of the screens re-skinned.
