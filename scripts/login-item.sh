#!/bin/sh
# Start Bramble at login (in the background) so the VM tunnels, the :8421 artifact forward and the pack
# watcher are up before you open a terminal. `login-item.sh on` or `off`.
P="$HOME/Library/LaunchAgents/dev.bramble.mac.plist"
case "$1" in
  on)
    mkdir -p "$HOME/Library/LaunchAgents"
    cat > "$P" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>Label</key><string>dev.bramble.mac.login</string>
<key>ProgramArguments</key><array><string>/usr/bin/open</string><string>-g</string><string>-a</string><string>/Applications/Bramble.app</string></array>
<key>RunAtLoad</key><true/>
</dict></plist>
PLIST
    echo "Bramble will open (behind your windows) at every login. Undo: $0 off" ;;
  off) rm -f "$P"; echo "login item removed" ;;
  *) echo "usage: $0 on|off" >&2; exit 1 ;;
esac
