#!/bin/sh
# Install Bramble as a normal Mac app: /Applications/Bramble.app (Spotlight, Launchpad, Dock).
# Run again after pulling to update it. Quit Bramble first if it is open.
set -e
cd "$(dirname "$0")/.."
BUNDLE_NAME=Bramble BUNDLE_ID=dev.bramble.mac ./scripts/bundle.sh
DEST=/Applications/Bramble.app
if pgrep -f "$DEST/Contents/MacOS" >/dev/null; then
  echo "Bramble is open: quit it (cmd+Q) and run this again." >&2
  exit 1
fi
rm -rf "$DEST"
cp -R target/Brambler.app "$DEST"
echo "installed $DEST"
