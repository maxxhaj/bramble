#!/bin/bash
# Re-takes every Mac screenshot in docs/design/mac (demo data, no server needed).
# macOS only; the window must be on the current Space. Usage: docs/design/capture.sh
cd "$(dirname "$0")/../.." || exit 1
BIN=target/release/brambler
OUT=docs/design/mac
WL=$(mktemp -d)/wl.swift
cat > "$WL" <<'SW'
import CoreGraphics
import Foundation
let pid = Int32(CommandLine.arguments[1])!
let l = CGWindowListCopyWindowInfo([.optionOnScreenOnly], kCGNullWindowID) as! [[String: Any]]
for w in l where (w[kCGWindowOwnerPID as String] as! Int32) == pid {
  let b = w[kCGWindowBounds as String] as! [String: CGFloat]
  print(w[kCGWindowNumber as String]!, 0, 0, Int(b["Width"]!))
}
SW
shot() { # name args...
  local name=$1; shift
  $BIN --no-boot --demo --size=1280x800 "$@" >/dev/null 2>&1 &
  local p=$!
  sleep 5
  local w; w=$(swift "$WL" "$p" | awk '$4>500{print $1;exit}')
  [ -n "$w" ] && screencapture -x -o -l "$w" "$OUT/$name.png" && echo "ok $name" || echo "FAILED $name"
  kill "$p" 2>/dev/null; wait "$p" 2>/dev/null
}
shot home --home --spaces
shot files --mode=files
shot procs --mode=procs
shot services --mode=units
shot git --mode=git
shot prs --mode=prs
shot preview --mode=web
shot logs --mode=logs
shot api-db --mode=client
shot radial-start --home --radial=start
shot radial-go --home --radial=go
shot launcher --home --launch
shot pair --home --pair
