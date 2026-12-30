#!/usr/bin/env bash
# Extract only the two formats used by critical.py. Never install a package.
set -euo pipefail

if [[ $(uname -sm) != "Linux x86_64" ]]; then
    echo "These pinned builds require Linux x86_64." >&2
    exit 1
fi

root=$(cd -- "$(dirname -- "$0")/../.." && pwd)
mkdir -p "$root/.plugins"/{downloads,clap,vst3}
cd "$root/.plugins"
work=$(mktemp -d "$PWD/extract.XXXXXXXX")
trap 'rm -rf -- "$work"' EXIT

download() {
    local url=$1 digest=$2 file="downloads/${1##*/}"
    if [[ ! -f $file ]]; then
        curl --fail --location --proto '=https' --retry 3 --output "$work/download" "$url"
        echo "$digest  $work/download" | sha256sum --check
        mv "$work/download" "$file"
    else
        echo "$digest  $file" | sha256sum --check
    fi
}

surge=surge-xt-linux-x64-1.4.2.deb
lsp=lsp-plugins-1.2.38-Linux-x86_64
download "https://github.com/surge-synthesizer/surge/releases/download/v1.4.2/$surge" \
    88443cfc665f05f76c8be08a3f1c529c092819a4f2478dd7a27bbc65fc2c2ea1
download "https://github.com/lsp-plugins/lsp-plugins/releases/download/1.2.38/$lsp.7z" \
    ec42b59eae3fb5c8794c4fcc4ffbc3470e61cfa438f1988b71ace350ff1c0f1d

if [[ ! -f 'clap/Surge XT.clap' || ! -d SurgeXTData ]]; then
    dpkg-deb --fsys-tarfile "downloads/$surge" | tar -x -C "$work" \
        './usr/lib/clap/Surge XT.clap' './usr/share/surge-xt'
    # Surge XT looks for a portable factory data directory in its parents.
    mv -nT "$work/usr/share/surge-xt" SurgeXTData
    mv -nT "$work/usr/lib/clap/Surge XT.clap" 'clap/Surge XT.clap'
fi

if [[ ! -d vst3/lsp-plugins.vst3 ]]; then
    if ! unpack=$(command -v 7zz || command -v 7z); then
        # Local fallback for minimal Ubuntu images without a .7z extractor.
        deb=7zip_23.01+dfsg-11_amd64.deb
        download "https://archive.ubuntu.com/ubuntu/pool/universe/7/7zip/$deb" \
            0f79450d81e64326a862a8645ae1613890e486115101e51e41ca07d929388d87
        dpkg-deb -x "downloads/$deb" "$work/tool"
        unpack="$work/tool/usr/lib/7zip/7z"
    fi
    "$unpack" x "-o$work" "downloads/$lsp.7z" "$lsp/VST3"
    mv -nT "$work/$lsp/VST3/lsp-plugins.vst3" vst3/lsp-plugins.vst3
fi

# Check again on repeat invocations, including files already on disk.
sha256sum --check <<'DIGESTS'
96652912301c38a9472344b7e4a535560bcf7b828e4451ce5824c24523b2a396  clap/Surge XT.clap
183a60517ecbc1a7353a8bc2187b0c022099b65e2fbc7b51df43386bfdfe82f5  vst3/lsp-plugins.vst3/Contents/x86_64-linux/lsp-plugins.so
25321ec84e40f8bde4ba41da18fff65a5acae90f0b382be5c6c3c6ff57e5a2f3  vst3/lsp-plugins.vst3/Contents/x86_64-linux/liblsp-r3d-glx-lib.so
943808fd8a17d61f568127d7a2348b96e5538c9f1ba18ca231c5ea0fba6239e7  vst3/lsp-plugins.vst3/Contents/Resources/moduleinfo.json
DIGESTS

for plugin in 'clap/Surge XT.clap' vst3/lsp-plugins.vst3/Contents/x86_64-linux/lsp-plugins.so; do
    libraries=$(LC_ALL=C ldd "$plugin")
    if grep 'not found' <<< "$libraries" >&2; then
        echo "Missing runtime libraries for $plugin" >&2
        exit 1
    fi
done
