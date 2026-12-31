#!/usr/bin/env bash
# bash packaging/linux/package.sh 0.1.0 dist
# APPIMAGETOOL enables AppImage output. APPIMAGE_RUNTIME can pin the runtime
# to a local file instead of letting appimagetool download one.
set -euo pipefail
# shellcheck source=packaging/common.sh
source "$(dirname "$0")/../common.sh"

name="agent-daw-$version-linux-x86_64"
payload="$work/$name"
stage_resources "$payload"
install -m 755 "$root"/target/release/{agent-daw,agent-daw-gui} "$payload/"
cp "$root/packaging/linux/cadenza.desktop" "$payload/agent-daw.desktop"
cp "$root/packaging/linux/cadenza.svg" "$payload/agent-daw.svg"
tar -C "$work" -czf "$work/$name.tar.gz" "$name"

if [[ -n ${APPIMAGETOOL:-} ]]; then
    # Reuse the tarball payload. The engine also checks ../share/cadenza/samples
    # relative to the executable inside a mounted AppImage.
    app="$work/AgentDAW.AppDir"
    mkdir -p "$app/usr/bin" "$app/usr/share/cadenza" "$app/usr/share/doc"
    mv "$payload"/{agent-daw,agent-daw-gui} "$app/usr/bin/"
    mv "$payload"/agent-daw.{desktop,svg} "$app/"
    mv "$payload/samples" "$app/usr/share/cadenza/"
    mv "$payload" "$app/usr/share/doc/agent-daw"
    cp "$root/packaging/icons/cadenza-256.png" "$app/agent-daw.png"
    install -m 755 "$root/packaging/linux/AppRun" "$app/AppRun"
    args=(--no-appstream)
    if [[ -n ${APPIMAGE_RUNTIME:-} ]]; then
        args+=(--runtime-file "$APPIMAGE_RUNTIME")
    fi
    ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$APPIMAGETOOL" "${args[@]}" \
        "$app" "$work/$name.AppImage"
    chmod 755 "$work/$name.AppImage"
    mv -f "$work/$name.AppImage" "$out/"
fi
mv -f "$work/$name.tar.gz" "$out/"
