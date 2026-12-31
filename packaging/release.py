"""Release policy for Agent DAW. Run only on GitHub Actions' Linux runner."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tomllib

REPO = "itsoltech/agent-daw"
MAIN = "refs/heads/main"
TAG_PREFIX = "agent-daw-v"
PUBLIC_KEY = Path(__file__).with_name("update-public.pem")
PLATFORMS = ("linux-x86_64.tar.gz", "linux-x86_64.AppImage", "windows-x86_64.zip",
             "windows-x86_64-setup.exe", "macos-universal.dmg")


def require(ok, message):
    if not ok:
        raise SystemExit(message)


def api(path):
    return json.loads(subprocess.check_output(["gh", "api", f"repos/{REPO}/{path}"], timeout=45))


def check_rehearsal(sha):
    """A successful preview skips the signing jobs and cannot authorize a tag."""
    runs = api("actions/workflows/release.yml/runs?event=workflow_dispatch&branch=main"
               f"&head_sha={sha}&status=success&per_page=10")
    for run in runs["workflow_runs"]:
        if (run["head_sha"] != sha or run["head_branch"] != "main"
                or run["event"] != "workflow_dispatch" or run["conclusion"] != "success"):
            continue
        jobs = api(f"actions/runs/{run['id']}/jobs?per_page=100")["jobs"]
        passed = {j["name"] for j in jobs if j["conclusion"] == "success"}
        # sign-updates depends on checksums, both native verifications and all builds.
        if {"sign-windows", "sign-macos", "checksums", "sign-updates"} <= passed:
            return
    raise SystemExit("Complete a signed rehearsal on this exact main commit before publishing")


def check_target(sha, tag=None):
    """Check the exact Git refs, including annotated tags, before signing and publishing."""
    refs = ["refs/heads/main"]
    if tag:
        refs.extend([f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"])
    remote = subprocess.check_output(
        ["git", "ls-remote", f"https://github.com/{REPO}.git", *refs], text=True, timeout=45)
    found = {name: commit for commit, name in (line.split() for line in remote.splitlines())}
    require(found.get(MAIN) == sha, "Signed builds must come from the current main commit")
    if tag:
        require(found.get(refs[2], found.get(refs[1])) == sha, "Tag is missing or has moved")
    runs = api(f"actions/workflows/ci.yml/runs?event=push&branch=main&head_sha={sha}&per_page=1")
    latest = next(iter(runs["workflow_runs"]), {})
    require(latest.get("head_sha") == sha and latest.get("conclusion") == "success"
            and latest.get("head_branch") == "main" and latest.get("event") == "push",
            "Complete a successful main CI run for this exact commit before signing")
    if tag:
        check_rehearsal(sha)


def plan(env, version):
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?", version),
            "Use a release version without build metadata in Cargo.toml")
    sha, event, ref = env["GITHUB_SHA"], env["GITHUB_EVENT_NAME"], env["GITHUB_REF"]
    require(re.fullmatch("[0-9a-f]{40}", sha), "Invalid commit SHA")
    tag = None
    if event == "push":
        tag = TAG_PREFIX + version
        require(ref == f"refs/tags/{tag}", "Release tag must match the Agent DAW version")
        signed = True
    else:
        require(event == "workflow_dispatch", "Unexpected release event")
        mode = env.get("RELEASE_MODE") or "preview"
        require(mode in ("preview", "signed"), "Unknown release mode")
        signed = mode == "signed"
        require(not signed or ref == MAIN, "Run signed rehearsals on main only")
        version += f"-{'signed' if signed else 'dev'}.{sha[:8]}"
    if signed:
        require(env["GITHUB_REPOSITORY"] == REPO, "Unexpected signing repository")
        check_target(sha, tag)
    return version, signed


def manifest(directory, version, verify=False, signed=False):
    """No missing package, unsigned intermediary or stray file can be published."""
    expected = {f"agent-daw-{version}-{suffix}" for suffix in (*PLATFORMS, "source.tar.gz")}
    expected.update(["install.sh", "install.ps1"])
    checksum = directory / "SHA256SUMS"
    extra = {"SHA256SUMS.sig"} if signed else set()
    require({p.name for p in directory.iterdir()} == expected | extra | ({"SHA256SUMS"} if verify else set()),
            "Unexpected or missing release files")
    lines = []
    for name in sorted(expected):
        path = directory / name
        require(not path.is_symlink() and path.is_file() and path.stat().st_size,
                f"Invalid release asset: {name}")
        with path.open("rb") as stream:
            digest = hashlib.file_digest(stream, "sha256").hexdigest()
        lines.append(f"{digest}  {name}\n")
    content = "".join(lines).encode()
    if verify:
        require(not checksum.is_symlink() and checksum.read_bytes() == content, "Checksum mismatch")
    else:
        checksum.write_bytes(content)
    if signed:
        verify_signature(directory)


def sign_updates(directory, version):
    """Sign the exact manifest from a separate protected runner. No private key files."""
    private = base64.b64decode(os.environ.pop("UPDATE_SIGNING_KEY", ""), validate=True)
    require(private, "UPDATE_SIGNING_KEY is required")
    manifest(directory, version, verify=True)
    result = subprocess.run(
        ["openssl", "pkeyutl", "-sign", "-rawin", "-inkey", "/dev/stdin", "-keyform", "DER",
         "-in", str(directory / "SHA256SUMS")], input=private, capture_output=True, timeout=30)
    require(result.returncode == 0 and len(result.stdout) == 64, "Update manifest signing failed")
    with (directory / "SHA256SUMS.sig").open("xb") as f:
        f.write(base64.b64encode(result.stdout) + b"\n")
    verify_signature(directory)


def verify_signature(directory):
    path = directory / "SHA256SUMS.sig"
    require(path.is_file() and not path.is_symlink() and path.stat().st_size <= 100, "Missing or invalid update signature")
    signature = base64.b64decode(path.read_bytes().strip(), validate=True)
    require(len(signature) == 64, "Invalid update signature length")
    result = subprocess.run(
        ["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", str(PUBLIC_KEY),
         "-sigfile", "/dev/stdin", "-in", str(directory / "SHA256SUMS")],
        input=signature, capture_output=True, timeout=30)
    require(result.returncode == 0, "Invalid update signature")


def main():
    task, = sys.argv[1:]
    if task in ("plan", "publish-check"):
        version, signed = plan(os.environ, tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"])
        if task == "publish-check":
            require(signed and os.environ["GITHUB_EVENT_NAME"] == "push"
                    and version == os.environ["VERSION"], "Cannot publish a preview")
            manifest(Path("dist"), version, verify=True, signed=True)
        else:
            with open(os.environ["GITHUB_OUTPUT"], "a") as out:
                print(f"version={version}\nsigned={str(signed).lower()}", file=out)
    elif task == "sign-updates":
        sign_updates(Path("dist"), os.environ["VERSION"])
    elif task == "checksums":
        manifest(Path("dist"), os.environ["VERSION"])
    else:
        raise SystemExit("Expected plan, publish-check, sign-updates or checksums")


if __name__ == "__main__":
    main()
