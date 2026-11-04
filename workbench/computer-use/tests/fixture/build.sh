#!/bin/sh
set -eu
root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
if [ "$(uname -s)" != Darwin ]; then
  echo 'Input fixture requires macOS 14 or newer.' >&2
  exit 1
fi
bundle="$root/bin/NEXUS Input Fixture.app"
mkdir -p "$bundle/Contents/MacOS"
xcrun swiftc -swift-version 5 -parse-as-library -O \
  -target "$(uname -m)-apple-macosx14.0" -framework AppKit \
  "$root/InputFixture.swift" -o "$bundle/Contents/MacOS/nexus-input-fixture"
cat > "$bundle/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>NEXUS Input Fixture</string>
<key>CFBundleDisplayName</key><string>NEXUS Input Fixture</string>
<key>CFBundleIdentifier</key><string>com.nexus.workbench.input-fixture</string>
<key>CFBundleExecutable</key><string>nexus-input-fixture</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>1.0.0</string>
<key>CFBundleVersion</key><string>1</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
codesign --force --sign - --identifier com.nexus.workbench.input-fixture "$bundle" >&2
xcrun swiftc -swift-version 5 -O -framework AppKit -framework ApplicationServices \
  "$root/InteractionObserver.swift" -o "$root/bin/interaction-observer"
xcrun swiftc -swift-version 5 -O -framework AppKit -framework ApplicationServices \
  "$root/VirtualPointerProbe.swift" -o "$root/bin/virtual-pointer-probe"
printf '%s\n' "$bundle"
