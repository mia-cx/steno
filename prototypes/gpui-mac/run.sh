#!/bin/bash
# Builds, signs and opens the prototype. NO_OPEN=1 only builds and signs.
set -euo pipefail
cd "$(dirname "$0")"
bash guard.sh cargo build --release
TARGET=/Volumes/Daedalus/steno-scratch/target/release
# The certificate's hash, because two certificates share one name. A fixed certificate keeps the permission across rebuilds.
IDENTITY=$(security find-identity -v -p codesigning | awk '/Apple Development/ { print $2; exit }')
bundle() { # name, binary, bundle ID, menu bar only
  local app="$1.app"
  /bin/rm -rf "$app"; mkdir -p "$app/Contents/MacOS"
  /bin/cp "$TARGET/$2" "$app/Contents/MacOS/$2"
  cat > "$app/Contents/Info.plist" <<P
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>$1</string><key>CFBundleExecutable</key><string>$2</string>
<key>CFBundleIdentifier</key><string>$3</string><key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>0.0.0</string><key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSHighResolutionCapable</key><true/><key>LSUIElement</key><$4/>
</dict></plist>
P
  codesign --force --sign "${IDENTITY:--}" "$app"
}
bundle "Steno Prototype" steno-prototype cx.mia.steno.prototype true
bundle "Steno Field Test" field-test cx.mia.steno.prototype.fieldtest false
codesign --verify --strict "Steno Prototype.app" "Steno Field Test.app"
[[ "${NO_OPEN:-0}" == 1 ]] && exit
pkill -x steno-prototype && sleep 1
open "Steno Prototype.app"
