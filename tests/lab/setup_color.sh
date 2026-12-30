#!/usr/bin/env bash
# Linux x86_64. Download trusted upstream builds only into the ignored lab cache.
set -euo pipefail

[[ $(uname -sm) == 'Linux x86_64' ]] || { echo 'Requires Linux x86_64' >&2; exit 1; }
root=$(cd -- "$(dirname -- "$0")/../.." && pwd)
mkdir -p "$root/.plugins/lab/color/archive"
cd "$root/.plugins/lab/color"
work=$(mktemp -d "$PWD/extract.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

# These SHA-256 digests are from GitHub release asset metadata. DAWPlugin
# rotates, so keep the verified archive. Never load a newer build silently.
download() {
    local release=$1 name=$2 digest=$3
    local file="archive/$name"
    if [[ ! -f $file ]]; then
        curl --fail --show-error --silent --location --proto '=https' --retry 2 \
            "https://github.com/$release/$name" --output "$work/$name"
        echo "$digest  $work/$name" | sha256sum --check
        mv "$work/$name" "$file"
    else
        echo "$digest  $file" | sha256sum --check
    fi
}

master=master_me-1.3.1-linux-x86_64.tar.xz
zam=zam-plugins-4.5-linux-x86_64.tar.xz
air=AirwindowsConsolidated-2026-12-23-3117e4a-Linux.zip
download trummerschlunk/master_me/releases/download/1.3.1 "$master" \
    09f41b4607ea66fd1d2f69c6b2e92ad4a36cd748c9e6da9a39b7e802c143d6a2
download zamaudio/zam-plugins/releases/download/4.5 "$zam" \
    16b022cce2998d11d3dbcf15aa6fe176cd14576cad42250ae8cfc56d1b7add7a
download baconpaul/airwin2rack/releases/download/DAWPlugin "$air" \
    3e85a153864a1e519e1206eb12ba454e02acb66fa26769f4cf8e542bbd99e187

tar -xJf "archive/$master" -C "$work" master_me-1.3.1/master_me.{clap,vst3}
tar -xJf "archive/$zam" -C "$work" zam-plugins-4.5/{ZaMultiCompX2,ZaMaximX2}.{clap,vst3}
unzip -q "archive/$air" 'awcons-products/Airwindows Consolidated.clap' \
    'awcons-products/Airwindows Consolidated.vst3/*' -d "$work"
mkdir -p devices
for plugin in "$work"/*/*.{clap,vst3}; do
    target="devices/${plugin##*/}"
    if [[ -e $target ]]; then
        diff --brief --recursive "$plugin" "$target" || {
            echo "Refusing to overwrite modified plugin $target" >&2
            exit 1
        }
    else
        mv "$plugin" "$target"
    fi
done
