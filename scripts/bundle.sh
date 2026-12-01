#!/bin/sh
# Build target/Brambler.app from the release binary (macOS). Launch with: open target/Brambler.app
set -e
cd "$(dirname "$0")/.."
cargo build --release -p brambler
APP=target/Brambler.app
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp target/release/brambler "$APP/Contents/MacOS/brambler"
cp crates/brambler/assets/icon/Bramble.icns "$APP/Contents/Resources/Bramble.icns"
cat > "$APP/Contents/Info.plist" <<PL
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleName</key><string>${BUNDLE_NAME:-Brambler}</string>
  <key>CFBundleDisplayName</key><string>${BUNDLE_NAME:-Brambler}</string>
  <key>CFBundleIdentifier</key><string>${BUNDLE_ID:-dev.bramble.brambler}</string>
  <key>CFBundleIconFile</key><string>Bramble</string>
  <key>CFBundleExecutable</key><string>brambler</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>LSMinimumSystemVersion</key><string>13.0</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSSupportsAutomaticGraphicsSwitching</key><true/>
</dict></plist>
PL
codesign --force --deep --sign - "$APP" >/dev/null 2>&1 || true
echo "built $APP"
