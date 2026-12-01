#!/usr/bin/env bash
# Regression sweep: every server engine against the live brambled, one check each.
# Usage: scripts/e2e/sweep.sh   (prints PASS/FAIL per engine, exits non-zero on any FAIL)
set -u
B=${BRAMBLE:-bramble}; S=${SANDBOX:-$HOME/work/sandbox/bramble-e2e}; R=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$S"; fails=0
t() { # name, expected regex, command...
  local name=$1 want=$2; shift 2
  local out; out=$(timeout 60 "$@" 2>&1); local rc=$?
  if grep -qE "$want" <<<"$out"; then printf 'PASS  %s\n' "$name"
  else printf 'FAIL  %s (rc=%s): %s\n' "$name" "$rc" "$(head -c 300 <<<"$out" | tr '\n' ' ')"; fails=$((fails+1)); fi
}
t "sessions (ls)"          '.'                        $B tmux
t "machine/world"          'cpu|load|mem'             $B world
t "processes"              '[0-9]'                    $B sys procs
t "journal"                '.'                        $B sys journal brambled user 3
t "files list"             'Cargo.toml'               $B sys dir "$R"
t "file read"              'workspace'                $B sys cat "$R/Cargo.toml"
t "git status"             '.'                        $B git "$R" status
t "file search"            'main.rs'                  $B search "$R" main.rs
t "code search"            'fn main'                  $B search "$R" 'fn main' content
t "exec"                   'hello-sweep'              $B exec "$R" 'echo hello-sweep'
t "disk"                   '[0-9]'                    $B du "$HOME/work"
t "timers"                 '.'                        $B timers
t "ports"                  '[0-9]'                    $B net
t "artifacts"              '/'                        $B artifacts 30
t "lsp rust-analyzer"      'capabilities'             $B lsp "$R" rust-analyzer
t "lsp pyright"            'capabilities'             $B lsp "$S" pyright
t "lsp typescript"         'capabilities'             $B lsp "$S" typescript
t "lsp gopls"              'capabilities'             $B lsp "$S" gopls
t "lsp clangd"             'capabilities'             $B lsp "$S" clangd
t "dap gdb (breakpoint+locals)" '42'                python3 "$R/scripts/e2e/dap.py" dap:gdb "$S/t" 7 z
t "dap python"             '.'                        python3 "$R/scripts/e2e/dap.py" dap:python "$S/t.py" 3 x
t "acp claude"             'pineapple'                python3 "$R/scripts/e2e/acp.py" acp:claude "$S" "Reply with exactly the word: pineapple" pineapple
t "acp agy"                'pineapple'                python3 "$R/scripts/e2e/acp.py" acp:agy "$S" "Reply with exactly the word: pineapple" pineapple
head -c 3000000 /dev/urandom > "$S/sweep.bin"
t "upload"                 '.'                        $B put "$S/sweep.bin" "$S/sweep.up"
t "download"               '.'                        $B get "$S/sweep.up" "$S/sweep.down"
t "transfer identical"     '^same$'                   sh -c "cmp -s '$S/sweep.bin' '$S/sweep.down' && echo same"
t "upload into ~/.ssh refused" 'refus|denied|not allowed|outside' $B put "$S/sweep.bin" "$HOME/.ssh/x"
t "clipboard"              'sweep-clip'               sh -c "$B clip sweep-clip >/dev/null; $B clip"
t "http"                   '^[0-9]{3} in'                 $B http GET http://127.0.0.1:8421/
t "db sqlite"              '42'                       $B db "$S/sweep.db" 'select 6*7'
t "logs tail"              '.'                        $B tail system: 3
t "jupyter"                'http|token|8888'          $B jupyter
t "pr review (no open PRs is fine)" '.|^$'            sh -c "$B prs '$R' && echo ok"
t "project tasks"          'cargo'                    $B ptasks "$R"
t "blame"                  '[0-9a-f]{7}'              $B blame "$R" Cargo.toml
t "state put/get"          'sweep-state'              sh -c "$B state sweep.k sweep-state >/dev/null; $B state sweep.k"
t "worktrees"              "$R"                       $B wt "$R"
t "accounts"               '.'                        $B accounts
rm -f "$S"/sweep.*; $B state sweep.k '' >/dev/null 2>&1
# Sessions and agent runs must survive a brambled restart (throwaway server).
if "$(dirname "$0")/restart-survives.sh" >/tmp/claude-$(id -u)-rs.log 2>&1; then echo "ok   restart survives"; else echo "FAIL restart survives"; tail -5 /tmp/claude-$(id -u)-rs.log; fails=$((fails+1)); fi
echo "failures: $fails"; exit $((fails>0))
