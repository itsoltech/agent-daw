#!/usr/bin/env bash
# bash packaging/macos/package.sh 0.1.0 dist
# Only enable AGENT_DAW_SIGN=1 on an isolated macOS runner. Keep signing
# credentials out of traces and the environment of every child process.
set +ax
set -euo pipefail
export -n MACOS_CERTIFICATE_P12_BASE64 MACOS_CERTIFICATE_PASSWORD \
    APPLE_API_KEY_P8_BASE64 APPLE_API_KEY_ID APPLE_API_ISSUER_ID
# shellcheck source=packaging/common.sh
source "$(dirname "$0")/../common.sh"

case ${AGENT_DAW_SIGN-0} in
    0) ;;
    1)
        # shellcheck source=packaging/macos/sign.sh
        source "$root/packaging/macos/sign.sh"
        check_signing_inputs
        ;;
    *) echo "AGENT_DAW_SIGN must be 0 or 1" >&2; exit 2 ;;
esac

name="agent-daw-$version-macos-universal"
dmg="$work/$name.dmg"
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
stage_resources "$contents/Resources"
cp "$root/packaging/icons/cadenza.icns" "$contents/Resources/agent-daw.icns"

# Keep the hand-sized ICNS for older systems. Compile the Icon Composer
# document separately so actool cannot overwrite that fallback.
xcode_version=$(xcodebuild -version 2>/dev/null | awk '/^Xcode / {print int($2)}') || xcode_version=
if [[ ${xcode_version:-0} -ge 26 ]]; then
    mkdir "$work/icons"
    xcrun actool "$root/packaging/icons/AppIcon.icon" \
        --compile "$work/icons" --platform macosx --target-device mac \
        --minimum-deployment-target 11.0 --app-icon AppIcon \
        --output-partial-info-plist "$work/icons/partial.plist"
    test -s "$work/icons/Assets.car"
    cp "$work/icons/Assets.car" "$contents/Resources/"
    plutil -insert CFBundleIconName -string AppIcon "$contents/Info.plist"
else
    if [[ ${AGENT_DAW_REQUIRE_COMPOSER:-0} == 1 ]]; then
        echo "Release builds require Xcode 26 for Icon Composer." >&2
        exit 1
    fi
    echo "Xcode 26 unavailable, using the ICNS icon only." >&2
fi
plutil -lint "$contents/Info.plist"

ln -s /Applications "$volume/Applications"
cp "$root/LICENSE" "$volume/"
create_dmg() {
    local log="$work/hdiutil.log" kib
    local args=(create -volname "Agent DAW" -srcfolder "$volume" -format UDZO)
    if LC_ALL=C hdiutil "${args[@]}" "$dmg" 2>"$log"; then
        return 0
    fi
    cat "$log" >&2
    # hdiutil can underestimate the size of the image it creates from a folder.
    # Retry only this operation, keeping the already notarized app unchanged.
    grep -Fq 'No space left on device' "$log" || return 1
    kib=$(du -sk "$volume" | cut -f1)
    hdiutil "${args[@]}" -size "$((kib / 1024 + 128))m" "$work/retry.dmg"
    mv "$work/retry.dmg" "$dmg"
}

if [[ ${AGENT_DAW_SIGN-0} == 1 ]]; then
    sign_release "$app" "$dmg"
else
    # Local previews use ad hoc signatures without the hardened runtime.
    codesign --force --sign - "$contents/MacOS/agent-daw"
    codesign --force --sign - "$app"
    codesign --verify --deep --strict "$app"
    create_dmg
fi
# diskimages-helper can briefly hold the newly created image open.
for delay in 1 2 4 0; do
    if LC_ALL=C hdiutil verify "$dmg" 2>"$work/verify.log"; then
        break
    fi
    cat "$work/verify.log" >&2
    if [[ $delay == 0 ]] || ! grep -Fq 'Resource temporarily unavailable' "$work/verify.log"; then
        exit 1
    fi
    sleep "$delay"
done
mv -f "$dmg" "$out/"
