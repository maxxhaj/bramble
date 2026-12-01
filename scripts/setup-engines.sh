#!/usr/bin/env bash
# Installs the external engines brambled bridges to (aarch64 Ubuntu 24.04). Idempotent.
set -eu
sudo apt-get install -y -qq gdb clangd golang-go postgresql-16 >/dev/null
GOBIN=$HOME/.local/bin go install golang.org/x/tools/gopls@v0.16.2
npm i -g -s pyright typescript typescript-language-server @agentclientprotocol/claude-agent-acp@0.113.0
rustup component add rust-analyzer
v=$HOME/.local/share/bramble/venv
[ -x "$v/bin/python" ] || python3 -m venv "$v"
"$v/bin/pip" install -q debugpy==1.8.22 jupyterlab
echo "engines ready; verify with scripts/e2e/sweep.sh"
