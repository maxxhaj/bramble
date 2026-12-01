#!/usr/bin/env bash
# A brambled restart must not kill anyone's work. Starts a throwaway brambled
# (own socket, own runs dir, no QUIC) as a user unit, makes a Spawn shell, a
# NewTmux session and a StartRun agent, stops the unit (SIGTERM, like
# `systemctl restart`), starts a new one, and checks all three are alive and
# visible again with their output. Uses ~/.local/bin/brambled unless BRAMBLED=...
set -uo pipefail
BD=${BRAMBLED:-$HOME/.local/bin/brambled}
CLI=${BRAMBLE:-$HOME/.local/bin/bramble}
T=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/bramble-rt.XXXX")
export BRAMBLE_SOCKET=$T/s.sock
RUNS=$T/runs; WD=$T/wd; mkdir -p "$RUNS" "$WD"
tag=rt$$
fail=0
ok()  { echo "PASS $*"; }
bad() { echo "FAIL $*"; fail=1; }

up() {
  systemd-run --user --quiet --collect --unit "bramble-$tag-$1" \
    -E BRAMBLE_NO_QUIC=1 -E BRAMBLE_SOCKET="$BRAMBLE_SOCKET" -E BRAMBLE_RUNS_DIR="$RUNS" \
    -E PATH="$PATH" -E HOME="$HOME" -p WorkingDirectory="$HOME" "$BD" serve
  for _ in $(seq 50); do [ -S "$BRAMBLE_SOCKET" ] && "$CLI" ls >/dev/null 2>&1 && return 0; sleep 0.2; done
  echo "server $1 didn't come up"; exit 1
}
cleanup() {
  tmux kill-session -t "=$tag-shell" 2>/dev/null; tmux kill-session -t "=$tag-tmux" 2>/dev/null
  for m in "$RUNS"/*/meta.json; do [ -f "$m" ] && kill "$(python3 -c 'import json,sys;print(json.load(open(sys.argv[1]))["pid"] or 0)' "$m")" 2>/dev/null; done
  systemctl --user stop "bramble-$tag-a" "bramble-$tag-b" 2>/dev/null
  rm -rf "$T"
}
trap cleanup EXIT

up a
"$CLI" new "$tag-shell" -- bash -c 'echo marker-shell-ok; exec sleep 600' >/dev/null || bad "Spawn"
"$CLI" new-tmux "$tag-tmux" "$WD" bash -c 'echo marker-tmux-ok; exec sleep 600' >/dev/null || bad "NewTmux"
timeout 90 "$CLI" agent claude "$WD" "Reply with exactly the word: pineapple" > "$T/agent.out" 2>&1
grep -q pineapple "$T/agent.out" && ok "agent answered before restart" || bad "agent never answered: $(tail -3 "$T/agent.out")"
run_pid=$(python3 -c 'import json,glob;m=[json.load(open(f)) for f in glob.glob("'"$RUNS"'/*/meta.json")];print(m[0]["pid"] if m else 0)')
[ "$run_pid" -gt 0 ] || bad "no run pid"
shell_pid=$(tmux list-panes -t "=$tag-shell:" -F '#{pane_pid}' 2>/dev/null | head -1)

# the restart: SIGTERM (like systemctl restart), then a fresh server
systemctl --user stop "bramble-$tag-a"
up b

tmux has-session -t "=$tag-shell" 2>/dev/null && ok "Spawn shell survived" || bad "Spawn shell died"
tmux has-session -t "=$tag-tmux" 2>/dev/null && ok "NewTmux survived" || bad "NewTmux died"
[ -n "$shell_pid" ] && kill -0 "$shell_pid" 2>/dev/null && ok "shell process same pid $shell_pid" || bad "shell process gone"
tmux capture-pane -p -t "=$tag-shell:" | grep -q marker-shell-ok && ok "shell scrollback kept" || bad "shell scrollback lost"
kill -0 "$run_pid" 2>/dev/null && ok "agent process alive (pid $run_pid)" || bad "agent process died"
listed=0
for _ in 1 2 3 4 5; do
  l=$("$CLI" tmux 2>/dev/null || true)
  if grep -q "$tag-shell" <<<"$l" && grep -q "$tag-tmux" <<<"$l"; then listed=1; break; fi
  sleep 1
done
[ $listed = 1 ] && ok "both listed by new server" || bad "new server doesn't list them"
"$CLI" runs | grep -q "$WD" && ok "run listed by new server" || bad "run not listed by new server"
"$CLI" runs | grep "$WD" | grep -qv Exited && ok "run still running after restart" || bad "run not running"
[ $fail -eq 0 ] && echo "restart-survives: all pass" || echo "restart-survives: FAILURES"
exit $fail
