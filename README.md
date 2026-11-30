# bramble v2

All-Rust remote OS for agents and code.

- **brambled** runs on the VM. It owns every terminal and agent, and keeps them alive when you disconnect.
- **brambler** is the laptop app (GPUI, GPU-drawn). It draws the state the server sends and forwards your keys.
- **bramble** is a small CLI: `ls`, `new NAME [-- cmd]`, `peek ID`, `attach ID` (press ctrl+] to detach), `kill ID`.

## Run brambler on the Mac

```sh
# once: Rust + the code (cloned straight from the VM over ssh, no GitHub needed)
curl https://sh.rustup.rs -sSf | sh
git clone bramble:work/bramble ~/code/bramble

# build + run (the first build takes a few minutes)
cd ~/code/bramble && git pull && cargo run --release -p brambler -- bramble
```

brambler connects with `ssh bramble ~/.local/bin/brambled bridge`, so it works wherever `ssh bramble` works (campus :443 included). If the network drops, it reconnects by itself and your sessions keep running.

Keys: ⌘T new shell · ⌘1–9 switch session · ⌘V paste · ⌘= / ⌘- font size.

## Server

`systemctl --user status brambled` (unit file: `systemd/brambled.service`).
