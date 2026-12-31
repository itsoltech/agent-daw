#!/usr/bin/env python3
"""Build a Linux x86-64 application and matching source archive, including dependencies."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile
import tomllib

ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
TARGET = "x86_64-unknown-linux-gnu"


def copy_project(destination, paths):
    # Keep tracked symlinks as links, without reading files outside the checkout.
    entries = subprocess.check_output(["git", "ls-files", "--stage", "-z", "--", *paths])
    links = []
    root = Path.cwd()
    for raw in filter(None, entries.split(b"\0")):
        info, name = raw.split(b"\t", 1)
        mode, _, stage = info.split()
        path = Path(os.fsdecode(name))
        if path.match("docs/*-research-*.md"):
            continue
        if stage != b"0" or path.parent.resolve() != root / path.parent:
            raise ValueError(f"Unsafe or unmerged project path: {path}")
        target = destination / path
        target.parent.mkdir(parents=True, exist_ok=True)
        if mode == b"120000" and path.is_symlink():
            link = path.readlink()
            if link.is_absolute():
                raise ValueError(f"Absolute project symlink: {path}")
            target.symlink_to(link)
            links.append(target)
        elif mode in (b"100644", b"100755") and not path.is_symlink() and path.is_file():
            shutil.copy2(path, target)
        else:
            raise ValueError(f"Unsupported project entry: {path}")
    # A relative link must also work in the exported tree, with untracked files absent.
    for target in links:
        target.resolve(strict=True).relative_to(destination.resolve())


def application_files(app, source):
    copy_project(app, ["LICENSE*", "NOTICE*", "AUTHORS*", "CREDITS*", "README*.md",
                       ":(glob)docs/*", "examples", "assets/samples"])
    # The engine looks for samples/CREDITS.md beside the installed executable.
    (app / "assets/samples").rename(app / "samples")
    (app / "assets").rmdir()
    for path in ("crates/app/assets/fonts/OFL-IBM-Plex.txt",
                 "crates/notes/models/LICENSE-basic-pitch", "crates/notes/models/README.md",
                 "crates/library/packs/core/pack.json"):
        target = app / "licenses" / Path(path).relative_to("crates")
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source / path, target)


def dependencies(app, source):
    # Metadata also needs workspace test dependencies absent from a release build.
    metadata = json.loads(subprocess.check_output([
        "cargo", "metadata", "--locked", "--format-version", "1",
        "--features", "desktop,stretch,mp3", "--filter-platform", TARGET]))
    lock = tomllib.loads((source / "Cargo.lock").read_text())
    workspace = tomllib.loads((source / "Cargo.toml").read_text())["workspace"]["package"]
    hashes = {(p["name"], p["version"]): p["checksum"] for p in lock["package"] if "checksum" in p}
    vendor = source / "dependencies"
    vendor.mkdir()
    notices = app / "licenses"
    notices.mkdir(exist_ok=True)
    lines = ["Package\tVersion\tLicense\tRepository\tSource"]
    for p in metadata["packages"]:
        name, version, origin = p["name"], p["version"], p["source"]
        folder = Path(p["manifest_path"]).parent
        repository = p["repository"] or ""
        license_id = p["license"] or p["license_file"] or ""
        if origin is None:
            local = folder.relative_to(metadata["workspace_root"])
            if not (source / local / "Cargo.toml").is_file():
                raise ValueError(f"Missing workspace source for {name}")
            if name.startswith("cadenza-") and not repository:
                repository = workspace.get("repository", "")
            lines.append("\t".join((name, version, license_id, repository, str(local))))
            continue
        if not origin.startswith("registry+"):
            raise ValueError(f"Unknown source for {name}")
        crate = folder.parents[2] / "cache" / folder.parent.name / f"{name}-{version}.crate"
        if hashlib.sha256(crate.read_bytes()).hexdigest() != hashes[name, version]:
            raise ValueError(f"Cargo.lock checksum mismatch for {crate.name}")
        shutil.copyfile(crate, vendor / crate.name)
        lines.append("\t".join((name, version, license_id, repository, f"dependencies/{crate.name}")))
        files = list(folder.iterdir())
        if name == "mp3lame-sys":
            files.extend(folder.glob("lame-*/*"))
        for f in files:
            if f.is_file() and not f.is_symlink() and f.name.upper().startswith(
                    ("LICENSE", "LICENCE", "NOTICE", "COPYING", "COPYRIGHT")):
                dest = notices / f"{name}-{version}" / f.parent.relative_to(folder)
                dest.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(f, dest / f.name)
    (app / "DEPENDENCIES.tsv").write_text("\n".join(lines) + "\n", encoding="utf-8")
    shutil.copyfile(app / "DEPENDENCIES.tsv", source / "DEPENDENCIES.tsv")


def bundle(root, filename):
    output = root.parent / filename
    with tarfile.open(output, "w:gz", compresslevel=5) as archive:
        archive.add(root, arcname=root.name)
    output.replace(DIST / filename)
    print(filename, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--demo", required=True, type=Path,
                        help="Folder produced by examples/night_ferry.py")
    demo = parser.parse_args().demo.resolve()
    os.chdir(ROOT)
    if (platform.system(), platform.machine()) != ("Linux", "x86_64"):
        parser.error("Linux x86_64 required")
    subprocess.run(["./scripts/cargo-linux", "build", "-p", "agent-daw", "--bins",
                    "--release", "--features", "desktop,stretch,mp3",
                    "--locked", "--target-dir", "target"], check=True)
    DIST.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=DIST) as tmp:
        app, source = Path(tmp) / "Agent-DAW", Path(tmp) / "Agent-DAW-source"
        copy_project(source, ["."])
        application_files(app, source)
        binary = app / "agent-daw"
        shutil.copy2("target/release/agent-daw", binary)
        shutil.copy2("target/release/agent-daw-gui", app / "agent-daw-gui")
        (app / "Demo").mkdir()
        for filename in ["Night Ferry.cdz", "Drums.wav"]:
            path = demo / filename
            if not path.is_file() or path.is_symlink():
                raise ValueError(f"Invalid demo input: {filename}")
            shutil.copy2(path, app / "Demo" / filename)
        (app / "Demo.sh").write_text('#!/bin/sh\ncd "$(dirname "$0")" || exit 1\n'
                                     'exec ./agent-daw gui "Demo/Night Ferry.cdz"\n')
        (app / "Demo.sh").chmod(0o755)
        env = dict(os.environ, AGENT_DAW_HOME=str(Path(tmp) / "state"))
        subprocess.run([binary, "project", "open", "Demo/Night Ferry.cdz"], cwd=app, env=env, check=True)
        subprocess.run([binary, "project", "validate", "--strict"], cwd=app, env=env, check=True)
        dependencies(app, source)
        bundle(app, "Agent-DAW-linux-x86_64.tar.gz")
        bundle(source, "Agent-DAW-source.tar.gz")


if __name__ == "__main__":
    main()
