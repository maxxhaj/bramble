#!/bin/sh
# Install Bramble as a normal Mac app: /Applications/Bramble.app (Spotlight, Launchpad, Dock).
# Run again after pulling to update it. Quit Bramble first, or pass --restart to quit and reopen it.
set -e
cd "$(dirname "$0")/.."
BUNDLE_NAME=Bramble BUNDLE_ID=dev.bramble.mac ./scripts/bundle.sh
DEST=/Applications/Bramble.app
if pgrep -f "$DEST/Contents/MacOS" >/dev/null && [ "$1" != "--restart" ]; then
  echo "Bramble is open: quit it (cmd+Q) and run this again." >&2
  exit 1
fi
if [ "$1" = "--restart" ]; then
  pkill -f "$DEST/Contents/MacOS" || true # layout is saved every 2 s, so it comes back as it was
  sleep 1
fi
rm -rf "$DEST"
cp -R target/Brambler.app "$DEST"
# the build copy would show up in Spotlight as a second app
rm -rf target/Brambler.app
touch target/.metadata_never_index
echo "installed $DEST"
[ "$1" = "--restart" ] && open "$DEST"
