#!/usr/bin/env bash
# Build, install and restart brambled without killing anyone's work.
# Refuses if anything in brambled's cgroup would die that isn't a broker
# (tmux attach client, LSP/ACP/DAP bridge). --force overrides; --dry-run only lists.
set -euo pipefail
cd "$(dirname "$0")/.."
force=0; dry=0
for a in "$@"; do case $a in --force) force=1 ;; --dry-run) dry=1 ;; *) echo "usage: $0 [--force] [--dry-run]"; exit 2 ;; esac; done
export PATH=$HOME/.cargo/bin:$PATH

cg=$(systemctl --user show brambled -p ControlGroup --value)
main=$(systemctl --user show brambled -p MainPID --value)
broker='^((\S*/)?tmux attach|(\S*/)?node .*(langserver|language-server|typescript|claude-agent-acp|tsserver)|gopls|clangd|rust-analyzer|.*rust-analyzer|agy acp|gemini --acp|gdb -q -i dap|.*debugpy.adapter|.*billion-context)'
victims=()
if [ -n "$cg" ] && [ -f "/sys/fs/cgroup$cg/cgroup.procs" ]; then
  while read -r pid; do
    [ "$pid" = "$main" ] && continue
    args=$(tr '\0' ' ' < /proc/"$pid"/cmdline 2>/dev/null || true)
    [ -z "$args" ] && continue
    # children of a broker (tsserver workers, etc.) count as the broker
    if [[ $args =~ $broker ]]; then continue; fi
    pp=$(awk '{print $4}' /proc/"$pid"/stat 2>/dev/null || echo 0)
    pargs=$(tr '\0' ' ' < /proc/"$pp"/cmdline 2>/dev/null || true)
    if [[ $pargs =~ $broker ]]; then continue; fi
    victims+=("$pid $args")
  done < "/sys/fs/cgroup$cg/cgroup.procs"
fi
if [ ${#victims[@]} -gt 0 ]; then
  echo "restarting brambled would kill these (not in tmux, not a broker):"
  printf '  %s\n' "${victims[@]}"
  if [ $force -eq 0 ]; then echo "refusing; rerun with --force if that's fine"; exit 1; fi
fi
[ $dry -eq 1 ] && { echo "dry run: ok to restart"; exit 0; }
cargo build --release -p brambled -p bramble-cli
install -m755 "${CARGO_TARGET_DIR:-target}"/release/brambled "${CARGO_TARGET_DIR:-target}"/release/bramble ~/.local/bin/
ln -sf "$PWD/systemd/brambled.service" ~/.config/systemd/user/brambled.service
systemctl --user daemon-reload
systemctl --user restart brambled
sleep 1
systemctl --user is-active brambled
