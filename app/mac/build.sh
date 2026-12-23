#!/bin/bash
# Builds dist/Deflickerfy.app and dist/Deflickerfy.dmg. usage: app/mac/build.sh [arm64] [x86_64]   (both when left out)
set -euo pipefail
cd "$(dirname "$0")/../.."
[ $# -gt 0 ] && kinds=("$@") || kinds=(arm64 x86_64)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)
export MACOSX_DEPLOYMENT_TARGET=13.0
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
app=dist/Deflickerfy.app
rm -rf "$app" dist/Deflickerfy.dmg; mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
for k in "${kinds[@]}"; do
  rust=$([ "$k" = arm64 ] && echo aarch64 || echo x86_64)-apple-darwin
  cargo build --release --locked -p deflickerfy-bridge --target "$rust"
  swiftc -O -swift-version 5 -parse-as-library -target "$k-apple-macos13.0" -import-objc-header app/bridge/bridge.h \
    app/mac/{Main,Screen,Video,Work}.swift "target/$rust/release/libdeflickerfy_bridge.a" \
    -framework Metal -framework QuartzCore -framework CoreGraphics -framework AppKit -framework AVFoundation -framework VideoToolbox -framework CoreImage \
    -o "$tmp/$k"
done
lipo -create $(printf "$tmp/%s " "${kinds[@]}") -output "$app/Contents/MacOS/Deflickerfy"
sed "s/VERSION/$version/" app/mac/Info.plist > "$app/Contents/Info.plist"
swift app/mac/icon.swift "$tmp/Icon.iconset"
iconutil -c icns "$tmp/Icon.iconset" -o "$app/Contents/Resources/Icon.icns"
cp LICENSE "$app/Contents/Resources/"
codesign --force --sign - "$app"   # no Apple certificate: people have to allow the app once in System Settings
mkdir "$tmp/disk"; cp -R "$app" "$tmp/disk/"; ln -s /Applications "$tmp/disk/Applications"
hdiutil create -quiet -volname Deflickerfy -srcfolder "$tmp/disk" -format UDZO dist/Deflickerfy.dmg
ls -lh dist/Deflickerfy.dmg
