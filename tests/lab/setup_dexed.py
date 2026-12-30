#!/usr/bin/env python3
"""Pobierz Dexed 1.1.1 CLAP dla Linuksa x86-64 do lokalnego katalogu projektu."""

from hashlib import sha256
from io import BytesIO
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

DEST = Path(__file__).resolve().parents[2] / ".plugins/lab/dexed"
URL = "https://github.com/asb2m10/dexed/releases/download/v1.1.1/Dexed-1.1.1-lnx.zip"
# https://github.com/asb2m10/dexed/releases/download/v1.1.1/artifact_sha256sum.txt
DIGEST = "54127bb66a88e5dff23001d2c4141b47da233f71290b02be070e3f7326cb7ba6"


def main():
    with urlopen(URL, timeout=60) as response:
        payload = response.read()
    if sha256(payload).hexdigest() != DIGEST:
        raise SystemExit("Dexed 1.1.1 archive SHA-256 mismatch")
    DEST.mkdir(parents=True, exist_ok=True)
    with ZipFile(BytesIO(payload)) as archive:
        for name in ("LICENSE", "Dexed.clap"):
            path = DEST / name
            data = archive.read(name)
            if path.exists():
                if path.read_bytes() != data:
                    raise SystemExit(f"Refusing to overwrite {path}")
            else:
                with path.open("xb") as file:
                    file.write(data)
            if path.suffix == ".clap":
                path.chmod(0o755)
            print(path)


if __name__ == "__main__":
    main()
