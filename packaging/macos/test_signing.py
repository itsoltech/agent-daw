"""Offline tests for package.sh and verify.sh. Run with python3 packaging/macos/test_signing.py."""
import base64
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
TEAM = "AB12345678"
INPUTS = {
    "MACOS_CERTIFICATE_P12_BASE64": base64.b64encode(b"fake-p12-content").decode(),
    "MACOS_CERTIFICATE_PASSWORD": "fake password! $xyz",
    "APPLE_API_KEY_P8_BASE64": base64.b64encode(b"fake-p8-content").decode(),
    "APPLE_API_KEY_ID": "TESTKEY123",
    "APPLE_API_ISSUER_ID": "00000000-0000-0000-0000-111111111111",
}

# Each Apple tool is a local stand-in. Record only operations, never arguments.
MOCK = r'''#!/usr/bin/env python3
import os
import sys

env = os.environ
assert not any(k.startswith(("APPLE_API_", "MACOS_CERTIFICATE_")) for k in env)
tool = os.path.basename(sys.argv[0])
a = sys.argv[1:]
team = "AB12345678"
identity = "B" * 40
target = a[-1]
fault = env["FAULT"]

def event(name):
    with open(env["TRACE"], "a") as log:
        print(name, file=log)
    if name == fault:
        sys.exit(3)

def value(option):
    return a[a.index(option) + 1]

def check_private(path, data):
    assert os.path.dirname(os.path.dirname(path)) == env["RUNNER_TEMP"]
    assert os.stat(path).st_mode & 0o077 == 0
    assert open(path).read() == data

if tool == "lipo":
    if a[0] == "-create":
        assert all(os.path.isfile(p) for p in a[3:])
        open(a[2], "w").write("universal")
    else:
        assert os.path.isfile(a[0]) and a[1:] == ["-verify_arch", "arm64", "x86_64"]
elif tool == "plutil":
    if a[0] == "-extract":
        import json
        print(json.load(open(target))[a[1]])
    elif a[0] == "-convert":
        import json
        import plistlib
        data = sys.stdin.buffer.read() if target == "-" else open(target, "rb").read()
        print(json.dumps(plistlib.loads(data), sort_keys=True))
    else:
        assert a[0] == "-lint" and os.path.isfile(a[1])
elif tool == "security":
    if a[0] == "list-keychains":
        original = ["/Users/Runner Name/login.keychain-db", "/other.keychain"]
        if "-s" not in a:
            for path in original:
                print('    "' + path + '"')
        else:
            assert a[4:6] == original
            event("restore" if len(a) == 6 else "extend")
    elif a[0] == "find-identity":
        assert a[1:4] == ["-v", "-p", "codesigning"] and os.path.exists(target)
        print('  1) ' + "A" * 40 + ' "Developer ID Application: Wrong (CD12345678)"')
        print('  2) ' + "C" * 40 + ' "Developer ID Installer: Test (' + team + ')"')
        if fault != "wrong identity":
            print('  3) ' + identity + ' "Developer ID Application: Test (' + team + ')"')
    else:
        if a[0] == "create-keychain":
            open(target, "x").close()
        if a[0] == "import":
            check_private(a[1], "fake-p12-content")
            assert os.path.exists(value("-k")) and value("-P") == "fake password! $xyz"
            assert value("-T") == "/usr/bin/codesign" and "-A" not in a
            print(value("-P"), file=sys.stderr)
        if a[0] == "set-key-partition-list":
            assert "apple-tool:" in value("-S")
        event(a[0])
elif tool == "codesign":
    kind = "app" if target.endswith(".app") else "dmg" if target.endswith(".dmg") else "cli"
    assert os.path.exists(target)
    if "--sign" in a:
        assert value("--sign") == identity and os.path.isfile(value("--keychain"))
        assert "--timestamp" in a and "--deep" not in a
        if kind != "dmg":
            assert value("--options") == "runtime"
            assert value("--entitlements").endswith("/packaging/macos/entitlements.plist")
        event("sign " + kind)
    elif "--verify" in a:
        assert "--strict" in a and "--all-architectures" in a
        assert kind != "app" or "--deep" in a
        requirement = next(x for x in a if x.startswith("-R="))
        assert "anchor apple generic" in requirement and "100.6.1.13" in requirement
        assert 'subject.OU] = "' + team + '"' in requirement
        event("verify " + kind)
    elif "--entitlements" in a:
        assert "--display" in a and "--xml" in a and value("--entitlements") == "-"
        data = open("packaging/macos/entitlements.plist").read()
        if fault == "bad entitlements" and kind == "app" and value("--architecture") == "arm64":
            data = data.replace("<true/>", "<false/>")
        print(data)
    else:
        assert "--display" in a
        arch = value("--architecture") if kind != "dmg" else ""
        print("TeamIdentifier=" + ("CD12345678" if fault == "wrong team" else team))
        if fault != "no timestamp" or kind != "dmg":
            print("Timestamp=Feb 5, 2026 at 10:00:00")
        if kind != "dmg" and not (fault == "no runtime" and arch == "x86_64" and kind == "cli"):
            print("CodeDirectory v=20500 size=456 flags=0x10000(runtime) hashes=123")
elif tool == "ditto":
    assert "--keepParent" in a and os.path.isdir(a[-2])
    open(target, "x").close()
elif tool == "hdiutil":
    if a[0] == "create":
        import shutil
        event("create dmg")
        if fault == "small image" and "-size" not in a:
            print("hdiutil: create failed - No space left on device", file=sys.stderr)
            sys.exit(1)
        if "-size" in a:
            assert fault == "small image" and int(value("-size").rstrip("m")) >= 128
        shutil.copytree(value("-srcfolder"), env["MOUNT"], symlinks=True)
        open(target, "x").close()
    else:
        assert a[0] == "verify" and os.path.isfile(a[1])
elif tool == "xcrun":
    if a[0] == "notarytool":
        assert a[1] == "submit" and "--wait" in a and value("--output-format") == "json"
        assert os.path.isfile(a[2])
        check_private(value("--key"), "fake-p8-content")
        assert value("--key-id") == "TESTKEY123" and value("--issuer").endswith("111111111111")
        print(value("--key-id"), file=sys.stderr)
        kind = "zip" if a[2].endswith(".zip") else "dmg"
        event("submit " + kind)
        print('{"status":"Invalid","id":"bad"}' if fault == "reject " + kind else '{"status":"Accepted"}')
    else:
        assert a[0] == "stapler" and os.path.exists(target)
        event(a[1] + (" app" if target.endswith(".app") else " dmg"))
elif tool == "spctl":
    assert "--assess" in a
    if value("--type") == "open":
        assert value("--context") == "context:primary-signature"
    event("assess " + value("--type"))
else:
    raise AssertionError(tool)
'''


class Signing(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory(prefix="agent daw ")
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.out = self.root / "dist"
        self.runner = self.root / "runner temp"
        self.runner.mkdir()
        self.trace = self.root / "events"
        tools = self.root / "tools"
        tools.mkdir()
        (tools / "xcodebuild").write_text('#!/bin/sh\necho "Xcode 16.4"\n')
        (tools / "xcodebuild").chmod(0o755)
        for tool in ("lipo", "plutil", "security", "codesign", "ditto", "hdiutil", "xcrun", "spctl"):
            (tools / tool).write_text(MOCK)
            (tools / tool).chmod(0o755)
        shutil.copytree(ROOT / "packaging", self.root / "packaging")
        for path in ("LICENSE", "README.md", "README-Cadenza.md", "crates", "assets"):
            (self.root / path).symlink_to(ROOT / path)
        for arch in ("aarch64", "x86_64"):
            release = self.root / f"target/{arch}-apple-darwin/release"
            release.mkdir(parents=True)
            for binary in ("agent-daw", "agent-daw-gui"):
                (release / binary).touch()
        self.env = dict(PATH=f"{tools}:{os.environ['PATH']}", MACOS_TEAM_ID=TEAM,
                        RUNNER_TEMP=str(self.runner), TRACE=str(self.trace), MOUNT=str(self.root / "mount"))

    def invoke(self, script, *args, fault="", **overrides):
        self.trace.write_text("")
        env = dict(self.env, FAULT=fault)
        if script == "package":
            env.update(INPUTS, AGENT_DAW_SIGN="1")
        env.update(overrides)
        result = subprocess.run(["bash", "-x", f"packaging/macos/{script}.sh", *args],
                                cwd=self.root, env=env, capture_output=True, text=True)
        output = result.stdout + result.stderr
        for secret in (*INPUTS.values(), "fake-p12-content", "fake-p8-content"):
            self.assertNotIn(secret, output)
        self.assertEqual(list(self.runner.iterdir()), [])
        if (fault and fault != "small image") or overrides:
            self.assertNotEqual(result.returncode, 0)
            if script == "package":
                self.assertEqual(list(self.out.iterdir()), [])
        else:
            self.assertEqual(result.returncode, 0, output)
        return self.trace.read_text().splitlines()

    def test_release_and_mounted_verification(self):
        entitlements = plistlib.loads((ROOT / "packaging/macos/entitlements.plist").read_bytes())
        self.assertEqual(entitlements, {"com.apple.security.device.audio-input": True,
                                       "com.apple.security.cs.disable-library-validation": True})
        events = self.invoke("package", "1.0.0", "dist")
        self.assertEqual(events, [
            "create-keychain", "extend", "set-keychain-settings", "unlock-keychain",
            "import", "set-key-partition-list", "sign cli", "sign app", "verify cli", "verify app",
            "submit zip", "staple app", "validate app", "create dmg", "sign dmg", "verify dmg",
            "submit dmg", "staple dmg", "validate dmg", "restore", "delete-keychain",
        ])
        dmg = self.out / "agent-daw-1.0.0-macos-universal.dmg"
        self.assertEqual(list(self.out.iterdir()), [dmg])
        args = ("verify", "mount/Agent DAW.app", dmg)
        self.assertEqual(self.invoke(*args), ["verify cli", "verify app", "verify dmg",
                         "validate app", "validate dmg", "assess execute", "assess open"])
        for fault in ("wrong team", "no timestamp", "no runtime", "bad entitlements",
                      "validate app", "assess open"):
            with self.subTest(fault=fault):
                self.invoke(*args, fault=fault)

    def test_image_size_retry_does_not_repeat_app_signing_or_submission(self):
        events = self.invoke("package", "1.0.0", "dist", fault="small image")
        self.assertEqual(events.count("create dmg"), 2)
        for event in ("sign app", "submit zip", "sign dmg", "submit dmg", "validate dmg"):
            self.assertEqual(events.count(event), 1)

    def test_no_downgrade_on_invalid_inputs(self):
        for key in (*INPUTS, "MACOS_TEAM_ID", "AGENT_DAW_SIGN"):
            with self.subTest(key=key):
                self.assertEqual(self.invoke("package", "1.0.0", "dist", **{key: ""}), [])
        self.invoke("package", "1.0.0", "dist", APPLE_API_KEY_P8_BASE64="%%%")

    def test_abort_and_clean_up(self):
        for fault in ("import", "wrong identity", "sign cli", "submit zip", "reject zip",
                      "staple app", "create dmg", "reject dmg", "validate dmg", "delete-keychain"):
            with self.subTest(fault=fault):
                shutil.rmtree(self.root / "mount", ignore_errors=True)
                events = self.invoke("package", "1.0.0", "dist", fault=fault)
                self.assertEqual(events[-2:], ["restore", "delete-keychain"])
                if fault == "reject zip":
                    self.assertNotIn("staple app", events)
                if fault == "wrong identity":
                    self.assertNotIn("sign cli", events)


if __name__ == "__main__":
    unittest.main()
