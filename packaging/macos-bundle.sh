#!/usr/bin/env bash
# Wraps the natter binary in a minimal macOS .app bundle with an icon.
# Usage: packaging/macos-bundle.sh <path-to-binary> <version>
set -euo pipefail

bin="$1"
version="$2"
app="natter.app"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "$bin" "$app/Contents/MacOS/natter"

iconset="$(mktemp -d)/natter.iconset"
mkdir -p "$iconset"
for size in 16 32 128 256 512; do
  sips -z "$size" "$size" assets/icon.png --out "$iconset/icon_${size}x${size}.png" >/dev/null
  double=$((size * 2))
  if [ "$double" -le 512 ]; then
    sips -z "$double" "$double" assets/icon.png --out "$iconset/icon_${size}x${size}@2x.png" >/dev/null
  fi
done
iconutil -c icns "$iconset" -o "$app/Contents/Resources/natter.icns"

sed "s/__VERSION__/$version/g" packaging/Info.plist > "$app/Contents/Info.plist"
