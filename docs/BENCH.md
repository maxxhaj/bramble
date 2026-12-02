# Bench

Keystroke echo through bramble, measured the way the phone sees it: bramble-core
(QUIC) → brambled → tmux → `cat` → Frame back.

```
tmux new-session -d -s echo-bench -x 80 -y 24 cat
cargo build --release -p bramble-core --example echo
target/release/examples/echo KEYDIR SERVER_ID "" echo-bench 300
```

300 keystrokes, 40 ms apart. Echo = Input sent → first Frame back. Ping = Ping → Pong (wire + hub only).

| date | build | path | echo p50 | p90 | p99 | max | ping p50 |
|---|---|---|---|---|---|---|---|
| 2026-12-03 | 5e90669 (fixed 16 ms frame sleep) | loopback on bramble | 17.93 | 18.37 | 20.70 | 27.69 | 0.38 |
| 2026-12-03 | b5a0662 (leading-edge frames, 1 ms gather) | loopback on bramble | **2.80** | 2.90 | 4.21 | 9.43 | 0.02 |

Over the network, add the path RTT: the Mac reaches bramble directly over UDP 60010 at about 60 ms.
Output floods are still capped at one frame per 16 ms for each client and session.
