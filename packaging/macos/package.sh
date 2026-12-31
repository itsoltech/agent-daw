#!/usr/bin/env bash
# bash packaging/macos/package.sh 0.1.0 dist
set -euo pipefail
# shellcheck source=packaging/common.sh
source "$(dirname "$0")/../common.sh"

name="agent-daw-$version-macos-universal"
volume="$work/volume"
app="$volume/Agent DAW.app"
contents="$app/Contents"
mkdir -p "$contents/MacOS"
for binary in agent-daw agent-daw-gui; do
    dest="$contents/MacOS/$binary"
    lipo -create -output "$dest" \
        "$root/target/aarch64-apple-darwin/release/$binary" \
        "$root/target/x86_64-apple-darwin/release/$binary"
    lipo "$dest" -verify_arch arm64 x86_64
    chmod 755 "$dest"
done

# Bundle version fields are numeric even for prerelease artifact names.
sed "s/@VERSION@/${version%%[-+]*}/g" "$root/packaging/macos/Info.plist" > "$contents/Info.plist"
plutil -lint "$contents/Info.plist"
stage_resources "$contents/Resources"
cp "$root/packaging/icons/cadenza.icns" "$contents/Resources/agent-daw.icns"

# Sign nested code first. The app is unsandboxed, without hardened runtime.
# Info.plist supplies the microphone usage description for the system prompt.
codesign --force --sign - "$contents/MacOS/agent-daw"
codesign --force --sign - "$app"
codesign --verify --deep --strict "$app"

ln -s /Applications "$volume/Applications"
cp "$root/LICENSE" "$volume/"
hdiutil create -volname "Agent DAW" -srcfolder "$volume" -format UDZO "$work/$name.dmg"
hdiutil verify "$work/$name.dmg"
mv -f "$work/$name.dmg" "$out/"
