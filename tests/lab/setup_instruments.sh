#!/usr/bin/env bash
# Linux x86_64. Unpack locally, without running any installer or package scripts.
set -euo pipefail
[[ $(uname -sm) == 'Linux x86_64' ]] || { echo "Requires Linux x86_64" >&2; exit 1; }
root=$(cd -- "$(dirname -- "$0")/../.." && pwd)
plugins="$root/.plugins/lab/instruments"
mkdir -p "$plugins" "$root/.local/lab/instruments"
cd "$root/.local/lab/instruments"

# A rotated nightly must fail closed. Reuse an existing verified download.
fetch() {
    local url=$1 digest=$2 file=${1##*/} tmp
    if [[ ! -f $file ]]; then
        tmp=$(mktemp "$file.XXXXXX")
        curl --fail --retry 2 --silent --show-error --location --proto '=https' \
            --max-filesize 100000000 "$url" -o "$tmp"
        echo "$digest  $tmp" | sha256sum --check
        mv "$tmp" "$file"
    else
        echo "$digest  $file" | sha256sum --check
    fi
}

# Upstream GitHub release asset SHA-256, 2026-12-29 and 2026-12-26.
scxt=shortcircuit-xt-linux-2026-12-26-c0bf018.zip
fetch https://github.com/sfztools/sfizz-plugins/releases/download/nightly/sfizz-nightly-linux.tar.gz \
    68fb249eeb2735164df4c7af5c52a42bed14cd7dfdeaac06c5af1967d0f0820c
fetch "https://github.com/surge-synthesizer/shortcircuit-xt/releases/download/Nightly/$scxt" \
    744e2d4eb7193683855159fe226c23f8cf6343130fe0b393df4a229217380e49
tar -xzf sfizz-nightly-linux.tar.gz -C "$plugins" sfizz-nightly-linux/{sfizz.clap,sfizz.vst3,LICENSE}
unzip -oq "$scxt" 'shortcircuit-products/Shortcircuit XT.*' 'shortcircuit-products/LICENSE' -d "$plugins"

# Official KXStudio builds (kx.studio/Repositories:Plugins). SHA-256 from the
# signed focal/main/binary-amd64/Packages index of the KXStudio plugins PPA,
# signing key 89195BA21C5CE3C72BAC1C0A0C955638F15F1FDC.
base=https://ppa.launchpadcontent.net/kxstudio-debian/plugins/ubuntu/pool/main/c/cardinal
fetch "$base/cardinal-data_26.02-1kxstudio1_all.deb" \
    9b930fb51489cefc16871f6c8c93e68a45eb0d29a679653b246f5d7b40d124ed
fetch "$base/cardinal-vst3_26.02-1kxstudio1_amd64.deb" \
    9eff86d3d1c9bbff3d4bc8f43d343506d94754b3b04197b07bf813d567009701
fetch "$base/cardinal-clap_26.02-1kxstudio1_amd64.deb" \
    dbd898f7ea4b9091cf5b09182b4eccbb3265c9899689f8c201fad864880710bf
for package in cardinal-data_26.02-1kxstudio1_all.deb cardinal-{clap,vst3}_26.02-1kxstudio1_amd64.deb; do
    dpkg-deb -x "$package" "$plugins/cardinal"
done
# Replicate DPF bundle resource layout locally. No files written to /usr.
cd "$plugins/cardinal/usr"
ln -sfn ../../../../share/cardinal lib/vst3/CardinalSynth.vst3/Contents/Resources
ln -sfn ../../../share/cardinal lib/clap/Cardinal.clap/resources
