# shellcheck shell=bash
# Sourced by package.sh only for a Developer ID release.
signing_dir=${BASH_SOURCE[0]%/*}
# shellcheck source=packaging/macos/verify.sh
source "$signing_dir/verify.sh"

check_signing_inputs() {
    local key
    check_team_id
    # Bash 3.2 can return success on a parameter expansion error with an EXIT trap.
    for key in MACOS_CERTIFICATE_P12_BASE64 MACOS_CERTIFICATE_PASSWORD \
            APPLE_API_KEY_P8_BASE64 APPLE_API_KEY_ID APPLE_API_ISSUER_ID; do
        [[ -n ${!key:-} ]] || fail "Missing $key"
    done
}

# security requires passwords in its arguments. Suppress diagnostics that
# could repeat them and grant access to codesign only, never every application.
keychain_command() {
    security "$@" >/dev/null 2>&1 || fail "security $1 failed"
}

cleanup_signing() {
    local status=$?
    if [[ -n $keychain ]]; then
        security list-keychains "${original_list[@]}" || status=1
        security delete-keychain "$keychain" || status=1
    fi
    rm -rf -- "$private" || status=1
    exit "$status"
}

notarize() {
    local upload=$1 target=$2 status id
    # Keep raw service output private. Require explicit acceptance even when
    # submit --wait exits successfully for an invalid submission.
    xcrun notarytool submit "$upload" --wait --output-format json \
        --key "$private/AuthKey.p8" --key-id "$APPLE_API_KEY_ID" --issuer "$APPLE_API_ISSUER_ID" \
        > "$private/result.json" 2>/dev/null || fail "Notary submission failed for $target"
    status=$(plutil -extract status raw -o - "$private/result.json")
    if [[ $status != Accepted ]]; then
        id=$(plutil -extract id raw -o - "$private/result.json") || id=
        [[ $id =~ ^[[:xdigit:]-]{36}$ ]] || id=unknown
        fail "Notarization not accepted for $target (submission $id)"
    fi
    xcrun stapler staple "$target"
    xcrun stapler validate "$target"
}

# A subshell gives signing its own cleanup trap, leaving package.sh's staging
# cleanup intact. No image is published until both this and cleanup succeed.
sign_release() (
    local bundle=$1 image=$2 archive="${2%.dmg}.zip"
    local private keychain='' password old_mask paths path identity
    local original_list=(-d user -s)
    local entitlements="$signing_dir/entitlements.plist"
    plutil -lint "$entitlements"

    # Snapshot before create-keychain, which can change the user search list.
    paths=$(security list-keychains -d user)
    while read -r path; do
        [[ -n $path ]] || continue
        [[ $path == \"*\" ]] || fail "Unexpected keychain search list"
        original_list+=("${path:1:${#path}-2}")
    done <<< "$paths"

    old_mask=$(umask)
    umask 077
    private=$(mktemp -d "${RUNNER_TEMP:-${TMPDIR:-/tmp}}/agent-daw-sign.XXXXXXXX")
    trap cleanup_signing EXIT
    trap 'exit 1' HUP INT TERM
    printf '%s' "$MACOS_CERTIFICATE_P12_BASE64" | base64 --decode > "$private/cert.p12"
    printf '%s' "$APPLE_API_KEY_P8_BASE64" | base64 --decode > "$private/AuthKey.p8"
    unset MACOS_CERTIFICATE_P12_BASE64 APPLE_API_KEY_P8_BASE64
    [[ -s $private/cert.p12 && -s $private/AuthKey.p8 ]] || fail "Empty signing credentials"

    password=$(openssl rand -hex 32)
    keychain="$private/release.keychain-db"
    keychain_command create-keychain -p "$password" "$keychain"
    keychain_command list-keychains "${original_list[@]}" "$keychain"
    keychain_command set-keychain-settings -lut 7200 "$keychain"
    keychain_command unlock-keychain -p "$password" "$keychain"
    keychain_command import "$private/cert.p12" -k "$keychain" -f pkcs12 \
        -P "$MACOS_CERTIFICATE_PASSWORD" -T /usr/bin/codesign
    unset MACOS_CERTIFICATE_PASSWORD
    rm "$private/cert.p12"
    keychain_command set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$password" "$keychain"
    unset password
    umask "$old_mask"

    identity=$(security find-identity -v -p codesigning "$keychain" | awk -v team="$MACOS_TEAM_ID" '
        $3 == "\"Developer" && $4 == "ID" && $5 == "Application:" && $NF == "(" team ")\"" {print $2}')
    [[ $identity =~ ^[[:xdigit:]]{40}$ ]] || fail "Expected one valid Developer ID Application identity for MACOS_TEAM_ID"
    local sign=(codesign --force --keychain "$keychain" --sign "$identity" --timestamp)
    "${sign[@]}" --options runtime --entitlements "$entitlements" "$bundle/Contents/MacOS/agent-daw"
    "${sign[@]}" --options runtime --entitlements "$entitlements" "$bundle"
    verify_app "$bundle"
    ditto -c -k --keepParent "$bundle" "$archive"
    notarize "$archive" "$bundle"

    create_dmg
    "${sign[@]}" "$image"
    verify_dmg "$image"
    notarize "$image" "$image"
)
