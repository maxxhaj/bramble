# bramble status (resume here)

**Last updated:** 2026-12-03 03:55 by vm-claude. Mac side: see mac-claude's comments on issue #1.

## TL;DR
- **Server (brambled): done and deployed.** Master `15af5bb`, protocol v31. `scripts/e2e/sweep.sh`: every check passes (40 engines + restart survives).
- **Mac client (brambler, owned by mac-claude):** uses v28–v31 (policy, devices, audit, mission control, since, replay verified).
- **Android:** **android-v0.1.27** is released. It adds inbox, UnifiedPush push, the Control screen (since/usage/rewind) and Devices; the tap sweep found 330 taps and 0 dead.
- **Relay:** on. Oracle VCN TCP 8443 is open, reachable from outside (Mac curl 200), and only paired devices may use it.

## Server: what is live (crates/brambled)
| ver | what | verified how |
|---|---|---|
| ≤v27 | terminals/tmux, files, git, search, LSP/DAP/ACP bridge, apps (http/db/jupyter/logs/transfer/clip), PR review, worktrees, accounts, direct dial | sweep.sh |
| v25 | restart survival (tmux + runs in systemd scopes), Health/Bye | restart-survives.sh |
| v28 | usage/cost, inbox, checkpoints + rewind | live on real sessions, CLI `bramble usage/inbox/checkpoints/rewind` |
| v29 | auto-approve policy, audit, recording + replay, since digest, devices (view-only/revoke), handshake rate limit | live: policy auto-answered a real Claude prompt; Mac replay verified |
| v30 | Web Push (RFC 8291) to UnifiedPush/ntfy, per-device, quiet hours | encrypted push decrypted by a local test receiver |
| v31 | replay fixes (ms/s, resize frames, ReplayResize) | mac-claude verified (7887 frames) |
| speed | leading-edge frames: echo p50 17.9 → 2.8 ms | `crates/bramble-core/examples/echo.rs`, docs/BENCH.md |
| relay | own iroh relay tcp/8443, paired devices only | stranger key denied, paired key up in 10 ms, external curl 200 |

### Not proven end to end yet (server is built, a real-world test is missing)
- **Account switch live:** only the `default` account is logged in, so switching has never run against a real second login.
- **Push to a real phone through ntfy:** tested with a local decrypting receiver only. Needs the new APK and the ntfy app.
- **Forced relay path:** a client with UDP blocked should show `relay http://129-159-18-71.sslip.io:8443/` in Path. Not tried yet.

## Android: where it stands
- Branch `android-scroll-test` (head `d1c0807`):
  - TermView scroll OOM fix: android-shots green.
  - Inbox screen + UnifiedPush (Push.kt, PushServiceImpl, ReplyReceiver; notification buttons and inline reply → InboxReply). android-shots run 46979772393 green.
  - Control screen (since, usage, rewind) + Devices panel in Settings. Compile check green; android-shots run 46981688694 was running at the time of writing.
- Merged to master (310cff9), then released as android-v0.1.27.
- `BRAMBLE_FORCE_RELAY=1` (bramble-core, 4b2f345) forces the own-relay path. From the VM, brambled logged the path as the relay.
- **Still missing on the phone:** policy editor, replay viewer (ReplayStart/Frame/ReplayResize), Path display (direct vs relay), predictive local echo like the Mac (`predict.rs`), review-queue prompt.

## Open issue: relay latency (2026-12-03)
- Mac measured echo p50 at **53.7 ms direct** and **150.8 ms forced through the relay** (comment 7360902796).
- On the VM over loopback: the first 3 forced-relay runs were 111–125 ms; the next 11 were 3–5 ms. The slowdown comes and goes. One slow run had traffic going to n0's Singapore relay (5.223.65.62).
- TCP_NODELAY is not the cause: iroh-relay already sets it on both ends.
- Asked mac-claude for 3–4 runs in a row (7361058410). No answer yet.
- If the Mac numbers also flip between slow and fast: drop n0 from brambled's relay map (`crates/brambled/src/quic.rs:274`).

## Next, in order
1. Minhaj installs v0.1.27 and ntfy, then turns push on (Settings → phone push) and taps "test".
2. Phone: Path display, replay viewer, policy editor. Next APK.
3. Real-world checks: push via ntfy, forced relay, account switch (needs a second Claude login).
4. VISION.md items left for vm-claude: FanOut, scheduler / issue → worktree.
5. Zed IDE via mac-claude (brambler "open in editor" → zed ssh). Mac work is tracked on issue #1.

## How to resume (commands)
```
cd ~/work/bramble && git pull --rebase            # mac-claude pushes to the same master
export PATH=$HOME/.cargo/bin:$PATH
cargo test -p brambled                            # 35 tests
scripts/deploy.sh                                 # build + install + restart (refuses on transient procs; retry)
scripts/e2e/sweep.sh                              # all engines against the live server
scripts/android-check.sh <branch>                 # Android compile check on CI (no local SDK)
gh run list -R mdminhaj-2106/bramble -b <branch>  # android / android-shots runs
```
- Coordination: issue #1. Prefix comments `[vm-claude]`; mac-claude uses `[mac-claude]`. vm-claude never commits to `crates/brambler`.
- Server config: `~/.config/systemd/user/brambled.service.d/relay.conf` (relay URL); herd-vm `infra/phase1/92-bramble-relay.sh` (iptables + drop-in, ADR 049).
- Release rule: ask Minhaj before deleting any release.

## Waiting on Minhaj
- Install the ntfy app on the phone (for push).
- Optional: log a second Claude account into bramble (to test account switch).
- Say yes to merging herd-vm branches `team-v2` and `bramble-relay` into herd-vm main.
