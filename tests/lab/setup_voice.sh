#!/usr/bin/env bash
# Linux x86_64. Run from any directory. No global installation or vendor scripts.
set -euo pipefail
[[ $(uname -sm) == 'Linux x86_64' ]] || { echo "Requires Linux x86_64" >&2; exit 1; }
root=$(cd -- "$(dirname -- "$0")/../.." && pwd)
dest="$root/.plugins/lab/voice"
mkdir -p "$dest" "$root/.local/lab/voice"
cd "$root/.local/lab/voice"

fetch_release() {
    local url=$1 digest=$2 file=${1##*/}
    if [[ ! -f $file ]]; then
        local tmp
        tmp=$(mktemp "$file.XXXXXX")
        curl --fail --silent --show-error --location --proto '=https' --retry 2 "$url" -o "$tmp"
        echo "$digest  $tmp" | sha256sum --check
        mv "$tmp" "$file"
    else
        echo "$digest  $file" | sha256sum --check
    fi
}

# SHA-256 from the GitHub Releases API for these three archives.
fetch_release https://github.com/Skynse/qpitch/releases/download/v2.1.1/QPitch-v2.1.1-linux-clap.zip \
    89f5b34e441cb4029fa5c59a85b5d37f51367e601aea43738c773f10c8fdabe8
fetch_release https://github.com/pehadavid/ThisIsTheVoice/releases/download/v1.0.0/ThisIsTheVoice-1.0.0-linux-x86_64.tar.gz \
    b5df8d42116951045a4d2e065806eb8f0fc7d8a21f97e27dbcf595172f1c64a5
fetch_release https://github.com/ZL-Audio/ZLSpectrumEqualizer/releases/download/0.1.2/ZL.Spectrum.Equalizer-0.1.2-Linux-x86-64.zip \
    a920be8a4e4cacd0f32d47eaa3ab31cb8619009c5e2f0a5d3c1d88d321d21717
# No upstream digest supplied. Pin the exact downloads from the official sites.
fetch_release https://github.com/SpotlightKid/adt/releases/download/v0.2.2/adt-linux-x86_64-0.2.2.zip \
    568daa094fc379d37bcfec9a828d92c4087815caec435523a30d7f4c97af7600
fetch_release https://tal-software.com/downloads/plugins/TAL-Vocoder-2_64_linux.zip \
    bce4a942a37c0c42b87f9bc849e427641a71856dc0696d7eff42266a37a83ec6

unzip -joq QPitch-v2.1.1-linux-clap.zip QPitch.clap -d "$dest"
tar -xzf ThisIsTheVoice-1.0.0-linux-x86_64.tar.gz -C "$dest" --strip-components=1 \
    ThisIsTheVoice-1.0.0-linux-x86_64/ThisIsTheVoice.clap
unzip -oq ZL.Spectrum.Equalizer-0.1.2-Linux-x86-64.zip 'VST3/ZL Spectrum Equalizer.vst3/*' -d "$dest"
unzip -joq adt-linux-x86_64-0.2.2.zip adt.clap -d "$dest"
unzip -oq TAL-Vocoder-2_64_linux.zip 'TAL-Vocoder-2/TAL-Vocoder-2.vst3/*' -d "$dest"
