#!/bin/sh
# Builds dist/Ledge.app, dist/ledge_v<version>.zip and the installer dist/Ledge.dmg.  ./bundle.sh debug  makes a test build.
set -eu
cd "$(dirname "$0")"
V=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
P=${1:-release}
# Keep local folder names out of the binary.
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"
if [ "$P" = debug ]; then cargo build; APP=dist/debug/Ledge.app; else cargo build --release; APP=dist/Ledge.app; fi
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp icon.icns "$APP/Contents/Resources/"
cp "${CARGO_TARGET_DIR:-target}/$P/ledge" "$APP/Contents/MacOS/ledge"
cat > "$APP/Contents/Info.plist" <<X
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleName</key><string>Ledge</string>
<key>CFBundleIdentifier</key><string>local.ledge.dock</string>
<key>CFBundleExecutable</key><string>ledge</string>
<key>CFBundleIconFile</key><string>icon</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>CFBundleShortVersionString</key><string>$V</string>
<key>CFBundleVersion</key><string>$V</string>
<key>LSMinimumSystemVersion</key><string>14.0</string>
<key>LSUIElement</key><true/>
<key>NSHighResolutionCapable</key><true/>
<key>NSCalendarsFullAccessUsageDescription</key><string>Ledge shows your next events in the dock.</string>
<key>NSLocalNetworkUsageDescription</key><string>Ledge talks to Home Assistant in your home, if you connect it.</string>
<key>NSAppleEventsUsageDescription</key><string>Ledge uses System Events to switch dark mode.</string>
</dict></plist>
X
codesign --force --sign - "$APP"
if [ "$P" != debug ]; then (cd dist && rm -f ledge_v*.zip Ledge.dmg && ditto -c -k --keepParent Ledge.app "ledge_v$V.zip"); ./installer.sh "$PWD/dist/Ledge.app" "$PWD/dist/Ledge.dmg"; fi
echo "built $APP"
