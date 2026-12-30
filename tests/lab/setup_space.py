#!/usr/bin/env python3
"""Extract only the two Linux x86_64 CLAP files used by the music examples."""
import hashlib
from pathlib import Path
import tempfile
import urllib.request
import zipfile

ROOT = Path(__file__).resolve().parents[2]
FOLDER = ROOT / ".local/ab/plugins"
PACKAGES = [
    ("https://tal-software.com/downloads/plugins/TAL-Reverb-4_64_linux.zip",
     "b08dabd091d75335011c9a8e0c836e77b3af8fc0b8884d4bcd1626fcb5155bba",
     "TAL-Reverb-4/TAL-Reverb-4.clap",
     "08ff923df8505d79d80611db33da047e5d9a22c2680ee3ec8522cb1dae7fe95b"),
    ("https://github.com/dusk-audio/dusk-audio-plugins/releases/download/"
     "tape-echo-2-v1.1.0/tape-echo-2-linux.zip",
     "1ca3942cbb717cb8c2152241d8d0a4d63ec6191b22f98513a75423afe3da9fc7",
     "tape-echo-2-linux/CLAP/tape-echo-2.clap",
     "5081f961d3e30de4354c68a238143d152dab79c57f7920992770f1fc388369d4"),
]


def setup():
    FOLDER.mkdir(exist_ok=True, parents=True)
    for url, checksum, member, expected in PACKAGES:
        target = FOLDER / Path(member).name
        if not target.exists():
            with tempfile.TemporaryFile() as archive, urllib.request.urlopen(url, timeout=60) as f:
                archive.write(f.read())
                archive.seek(0)
                if hashlib.sha256(archive.read()).hexdigest() != checksum:
                    raise ValueError(f"Unexpected download for {target.name}")
                with zipfile.ZipFile(archive) as z:
                    plugin = z.read(member)
                if hashlib.sha256(plugin).hexdigest() != expected:
                    raise ValueError(f"Unexpected content for {target.name}")
                with target.open("xb") as dest:
                    dest.write(plugin)
                target.chmod(0o755)
        if hashlib.sha256(target.read_bytes()).hexdigest() != expected:
            raise ValueError(f"Existing plug-in does not match: {target.name}")
        print(target.name, "OK")


if __name__ == "__main__":
    setup()
