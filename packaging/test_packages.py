"""Run with python3 packaging/test_packages.py on Linux, optionally with pwsh.

Exercise the packagers in a temporary checkout. Stand-ins for platform tools
capture their inputs so the tests need neither a Rust build nor a network.
"""
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tarfile
import tempfile
import unittest
import zipfile

ROOT = Path(__file__).resolve().parents[1]
VERSION = "0.1.0-dev.1234567"
BINARIES = ("agent-daw", "agent-daw-gui")
DOCS = {"LICENSE", "LICENSE-basic-pitch", "README.md", "README-Cadenza.md",
        "licenses/OFL-IBM-Plex.txt", "licenses/README-basic-pitch.md", "licenses/core-pack.json"}
SAMPLES = {f"samples/{f.name}" for f in (ROOT / "assets/samples").glob("*.flac")}
SAMPLES.add("samples/CREDITS.md")


def executable(path, commands):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text("#!/bin/sh\nset -eu\n" + commands + "\n")
    path.chmod(0o755)
    return str(path)


class Packages(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="agent daw ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "release files"
        self.tools = self.root / "tools"
        self.capture = self.root / "capture"
        self.release = self.root / "target/release"
        self.env = dict(os.environ, PATH=f"{self.tools}:{os.environ['PATH']}",
                        CAPTURE=str(self.capture), APPIMAGETOOL="", APPIMAGE_RUNTIME="")
        shutil.copytree(ROOT / "packaging", self.root / "packaging")
        for item in ("LICENSE", "README.md", "README-Cadenza.md", "crates", "assets"):
            (self.root / item).symlink_to(ROOT / item)

    def package(self, platform, version=VERSION, check=True):
        return subprocess.run(["bash", f"packaging/{platform}/package.sh", version, self.out.name],
                              cwd=self.root, env=self.env, check=check, stderr=subprocess.PIPE)

    def test_linux_archives_and_launchers(self):
        for binary in (*BINARIES, "stale-helper"):
            executable(self.release / binary, r'printf "%s\n" "$(basename "$0")" "$@"')
        name = f"agent-daw-{VERSION}-linux-x86_64"
        self.package("linux")
        tar = self.out / f"{name}.tar.gz"
        self.assertEqual(list(self.out.iterdir()), [tar])
        with tarfile.open(tar) as archive:
            self.assertEqual({m.name for m in archive if m.isfile()}, {
                f"{name}/{path}" for path in (*BINARIES, *DOCS, *SAMPLES, "agent-daw.desktop", "agent-daw.svg")
            })
        self.env["APPIMAGETOOL"] = executable(self.tools / "appimagetool", """
test "$ARCH" = x86_64
cp -R "$2" "$CAPTURE"
touch "$3" """)
        self.package("linux")
        self.assertTrue(os.access(self.out / f"{name}.AppImage", os.X_OK))
        desktop = (self.capture / "agent-daw.desktop").read_text()
        self.assertIn("Exec=agent-daw-gui %f", desktop)
        self.assertIn("Icon=agent-daw", desktop)
        self.assertTrue((self.capture / "agent-daw.png").is_file())
        self.assertTrue(all((self.capture / "usr/share/cadenza" / p).is_file() for p in SAMPLES))
        self.assertTrue(all((self.capture / "usr/share/doc/agent-daw" / p).is_file() for p in DOCS))
        for args, expected in [(["Night Ferry.cdz"], ["agent-daw-gui", "Night Ferry.cdz"]),
                               (["--cli", "project", "open", "A B.cdz"], ["agent-daw", "project", "open", "A B.cdz"])]:
            output = subprocess.check_output([self.capture / "AppRun", *args], text=True)
            self.assertEqual(output.splitlines(), expected)

    def test_reject_unsafe_version_and_incomplete_build(self):
        executable(self.release / "agent-daw", "exit 0")
        for platform in ("linux", "macos"):
            self.assertEqual(self.package(platform, "../escape", check=False).returncode, 2)
            self.assertNotEqual(self.package(platform, check=False).returncode, 0)
            self.assertEqual(list(self.out.iterdir()), [])

    def test_macos_bundle(self):
        executable(self.tools / "xcodebuild", 'echo "Xcode 16.4"')
        self.check_macos_bundle(composer=False)

    def test_macos_icon_composer(self):
        executable(self.tools / "xcodebuild", 'echo "Xcode 26.1"')
        executable(self.tools / "xcrun", """
test "$1" = actool && test -f "$2/icon.json" || exit 1
test "$3" = --compile
echo catalog > "$4/Assets.car" """)
        source = self.root / "packaging/icons/AppIcon.icon"
        icon = json.loads((source / "icon.json").read_text())
        for group in icon["groups"]:
            for layer in group["layers"]:
                self.assertTrue((source / "Assets" / layer["image-name"]).is_file())
        self.env["BUSY_DMG"] = "1"
        self.check_macos_bundle(composer=True)
        self.assertTrue((self.capture / "verified").exists())

    def check_macos_bundle(self, composer):
        for arch in ("aarch64", "x86_64"):
            for binary in BINARIES:
                executable(self.root / f"target/{arch}-apple-darwin/release/{binary}", f"echo {arch}")
        executable(self.tools / "lipo", """
if [ "$1" = -create ]; then cat "$4" "$5" > "$3"
else test "$2 $3 $4" = "-verify_arch arm64 x86_64" && test -s "$1"; fi""")
        executable(self.tools / "plutil", """
if [ "$1" = -insert ]; then
    test "$3" = -string
    python3 -c 'import plistlib,sys
key, value, path = sys.argv[1:]
with open(path,"rb") as f: info = plistlib.load(f)
info[key] = value
with open(path,"wb") as f: plistlib.dump(info,f)' "$2" "$4" "$5"
else test -s "$2"; fi""")
        executable(self.tools / "codesign", 'test -e "$4"')
        executable(self.tools / "hdiutil", """
if [ "$1" = create ]; then cp -R "$5" "$CAPTURE"; touch "$8"
elif [ "${BUSY_DMG:-}" = 1 ] && [ ! -e "$CAPTURE/busy" ]; then
    touch "$CAPTURE/busy"
    echo "hdiutil: verify failed - Resource temporarily unavailable" >&2
    exit 1
else
    test "$1" = verify && test -e "$2" && touch "$CAPTURE/verified"
fi""")
        self.package("macos")
        self.assertTrue((self.out / f"agent-daw-{VERSION}-macos-universal.dmg").is_file())
        self.assertEqual(os.readlink(self.capture / "Applications"), "/Applications")
        contents = self.capture / "Agent DAW.app/Contents"
        info = plistlib.loads((contents / "Info.plist").read_bytes())
        self.assertEqual(info["CFBundleExecutable"], "agent-daw-gui")
        self.assertEqual(info["CFBundleVersion"], "0.1.0")
        self.assertTrue(info["NSMicrophoneUsageDescription"])
        resources = contents / "Resources"
        self.assertEqual((resources / info["CFBundleIconFile"]).read_bytes(),
                         (ROOT / "packaging/icons/cadenza.icns").read_bytes())
        self.assertEqual(info.get("CFBundleIconName"), "AppIcon" if composer else None)
        self.assertEqual((resources / "Assets.car").is_file(), composer)
        self.assertTrue(all((contents / "Resources" / p).is_file() for p in DOCS | SAMPLES))
        for binary in BINARIES:
            self.assertTrue(os.access(contents / "MacOS" / binary, os.X_OK))

    def test_windows_associations_leave_existing_defaults_alone(self):
        setup = (ROOT / "packaging/windows/cadenza.iss").read_text(encoding="utf-8-sig")
        for extension, handler in [(".cdz", "AgentDAW.Project"), (".cdzpack", "AgentDAW.Archive")]:
            key = rf"Software\Classes\{extension}"
            self.assertNotIn(f'Subkey: "{key}"', setup)
            shared = [line for line in setup.splitlines() if rf'{key}\OpenWithProgids' in line]
            self.assertEqual(len(shared), 1)
            self.assertIn(f'ValueName: "{handler}"', shared[0])
            self.assertIn("Flags: uninsdeletevalue", shared[0])
            self.assertIn("Tasks: associate", shared[0])

    @unittest.skipUnless(shutil.which("pwsh"), "requires PowerShell")
    def test_windows_zip_and_setup_payload_match(self):
        for binary in (*BINARIES, "stale-helper"):
            executable(self.release / f"{binary}.exe", "exit 0")
        self.env["ISCC"] = executable(self.tools / "ISCC.exe", """
test "$2" = /DNumericVersion=0.1.0
test -s "$5"
cp -R "${3#/DDist=}" "$CAPTURE"
touch "${4#/DOutputDir=}/agent-daw-${1#/DAppVersion=}-windows-x86_64-setup.exe" """)
        subprocess.run(["pwsh", "-NoProfile", "-File", "packaging/windows/package.ps1",
                        "-Version", VERSION, "-BinDir", "target/release", "-OutDir", self.out.name],
                       cwd=self.root, env=self.env, check=True)
        name = f"agent-daw-{VERSION}-windows-x86_64"
        self.assertTrue((self.out / f"{name}-setup.exe").is_file())
        files = {f.relative_to(self.capture).as_posix() for f in self.capture.rglob("*") if f.is_file()}
        self.assertEqual(files, DOCS | SAMPLES | {f"{b}.exe" for b in BINARIES})
        with zipfile.ZipFile(self.out / f"{name}.zip") as archive:
            self.assertEqual(set(archive.namelist()), {f"{name}/{p}" for p in files})


if __name__ == "__main__":
    unittest.main()
