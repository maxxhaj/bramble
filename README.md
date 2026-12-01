# bramble v2

All-Rust remote OS for agents and code.

- **brambled** runs on the VM. It owns every terminal and agent, and keeps them alive when you disconnect.
- **brambler** is the laptop app (GPUI, GPU-drawn). It draws the state the server sends and forwards your keys.
- **bramble** is a small CLI: `ls`, `new NAME [-- cmd]`, `peek ID`, `attach ID` (press ctrl+] to detach), `kill ID`.

## Run brambler on the Mac

```sh
# once: Rust + the code
curl https://sh.rustup.rs -sSf | sh
git clone https://github.com/mdminhaj-2106/bramble ~/code/bramble

# build the app bundle and launch it (first build takes a few minutes)
cd ~/code/bramble && git pull && ./scripts/bundle.sh && open target/Brambler.app
```

Launch it with `open`, not by running the binary: a bare binary started from a script is never a foreground app, so macOS does not repaint its window.

brambler connects with `ssh bramble ~/.local/bin/brambled bridge`, so it works wherever `ssh bramble` works (campus :443 included). If the network drops, it reconnects by itself and your sessions keep running.

One window: vitals on top, a table of work, terminals, repos and listening ports on the left, and whatever you select on the right (an agent transcript or a real terminal).

Keys: ↑↓ select · ↵ send · ⌘T new shell · ⌘↑↓ switch · ⌘C / ⌘V copy and paste · 1–9 answer an agent's question · ⌘. interrupt · ⌘= / ⌘- font size. In a terminal every key, Esc included, goes to the shell.

Check screens without a server: `BRAMBLER_DEMO=1` (clearly labelled sample data), `BRAMBLER_VIEW=run:1` or `term:1` to open one directly, `BRAMBLER_LOG=1` to print events to stderr.

## Server

`systemctl --user status brambled` (unit file: `systemd/brambled.service`).

## License

GPL-3.0-or-later (see LICENSE). bramble adapts code from GPL projects such as Zed, so the whole repo is GPL. Third-party code keeps its own notices.

## Credits

Wolf mark and icons are bramble's own, plus two emblems by Lorc ([game-icons.net](https://game-icons.net), CC BY 3.0); see `crates/brambler/assets/brand/ATTRIBUTION.md`. Monaspace Krypton Nerd Font (GitHub, OFL).
