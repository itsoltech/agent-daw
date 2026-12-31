# shellcheck shell=bash
# Shared by the Linux and macOS package scripts. Keep compatible with macOS Bash 3.2.
if [[ $# != 2 || -z ${2:-} ]]; then
    echo "Usage: bash $0 VERSION DIST" >&2
    exit 2
fi

version=$1
if [[ ! $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]]; then
    echo "Expected a version such as 0.1.0 or 0.1.0-dev.1234567" >&2
    exit 2
fi

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
mkdir -p -- "$2"
out=$(cd -- "$2" && pwd)
work=$(mktemp -d "$out/.agent-daw.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

stage_resources() {
    local dest=$1
    mkdir -p "$dest/licenses" "$dest/samples"
    cp "$root"/{LICENSE,README.md,README-Cadenza.md} \
        "$root/crates/notes/models/LICENSE-basic-pitch" "$dest/"
    cp "$root/crates/notes/models/README.md" "$dest/licenses/README-basic-pitch.md"
    cp "$root/crates/app/assets/fonts/OFL-IBM-Plex.txt" "$dest/licenses/"
    cp "$root/crates/library/packs/core/pack.json" "$dest/licenses/core-pack.json"
    cp "$root"/assets/samples/{CREDITS.md,*.flac} "$dest/samples/"
}
