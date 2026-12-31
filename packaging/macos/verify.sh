#!/usr/bin/env bash
# MACOS_TEAM_ID must come from the release configuration, never the artifact.
# bash packaging/macos/verify.sh "/Volumes/Agent DAW/Agent DAW.app" dist/*.dmg
set -euo pipefail

fail() {
    echo "$1" >&2
    exit 1
}

check_team_id() {
    [[ ${MACOS_TEAM_ID:-} =~ ^[A-Z0-9]{10}$ ]] || fail "Invalid or missing MACOS_TEAM_ID"
}

verify_signature() {
    local path=$1 requirement
    shift
    # Require the Apple Developer ID intermediate, Developer ID Application
    # leaf and our team on every slice. A matching display name is insufficient.
    requirement='anchor apple generic and certificate 1[field.1.2.840.113635.100.6.2.6] exists'
    requirement+=' and certificate leaf[field.1.2.840.113635.100.6.1.13] exists'
    requirement+=" and certificate leaf[subject.OU] = \"$MACOS_TEAM_ID\""
    codesign --verify --strict --all-architectures -R="$requirement" "$@" "$path"
}

verify_metadata() {
    local path=$1 details
    shift
    details=$(codesign --display --verbose=4 "$@" "$path" 2>&1) || fail "Cannot inspect $path"
    grep -Fxq "TeamIdentifier=$MACOS_TEAM_ID" <<< "$details" || fail "Wrong team on $path"
    grep -Eq '^Timestamp=.+' <<< "$details" || fail "Missing secure timestamp on $path"
    # Only Mach-O executables have runtime flags, one set per architecture.
    if [[ $# -gt 0 ]]; then
        grep -Eq '^CodeDirectory .*flags=.*[(,]runtime[,)]' <<< "$details" ||
            fail "Missing hardened runtime on $path ($2)"
    fi
}

verify_app() {
    local bundle=$1 cli="$1/Contents/MacOS/agent-daw" path arch expected actual
    lipo "$cli" -verify_arch arm64 x86_64
    lipo "$bundle/Contents/MacOS/agent-daw-gui" -verify_arch arm64 x86_64
    verify_signature "$cli"
    verify_signature "$bundle" --deep
    # plutil -r sorts the JSON keys so order and plist formatting don't matter.
    expected=$(plutil -convert json -r -o - "$(dirname "${BASH_SOURCE[0]}")/entitlements.plist")
    for path in "$cli" "$bundle"; do
        for arch in arm64 x86_64; do
            verify_metadata "$path" --architecture "$arch"
            actual=$(codesign --display --architecture "$arch" --entitlements - --xml "$path" 2>/dev/null |
                plutil -convert json -r -o - -)
            [[ $actual == "$expected" ]] || fail "Unexpected entitlements on $path ($arch)"
        done
    done
}

verify_dmg() {
    verify_signature "$1"
    verify_metadata "$1"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    [[ $# == 2 ]] || fail "Usage: bash $0 MOUNTED_APP DMG"
    check_team_id
    verify_app "$1"
    verify_dmg "$2"
    xcrun stapler validate "$1"
    xcrun stapler validate "$2"
    spctl --assess --type execute --verbose=4 "$1"
    spctl --assess --type open --context context:primary-signature --verbose=4 "$2"
fi
