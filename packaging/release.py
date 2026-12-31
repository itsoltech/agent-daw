"""Release policy for Agent DAW. Run only on GitHub Actions' Linux runner."""
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tarfile
import time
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


def check_refs(sha, tag=None):
    """Check exact Git refs, including annotated tags, before signing and publishing."""
    refs = [MAIN]
    if tag:
        refs.extend([f"refs/tags/{tag}", f"refs/tags/{tag}^{{}}"])
    remote = subprocess.check_output(
        ["git", "ls-remote", f"https://github.com/{REPO}.git", *refs], text=True, timeout=45)
    found = {name: commit for commit, name in (line.split() for line in remote.splitlines())}
    require(found.get(MAIN) == sha, "Signed builds must come from the current main commit")
    if tag:
        require(found.get(refs[2], found.get(refs[1])) == sha, "Tag is missing or has moved")


def on_main(run, sha, workflow, event):
    return (run.get("head_sha") == sha and run.get("head_branch") == "main"
            and run.get("event") == event and run.get("path") == f".github/workflows/{workflow}.yml"
            and (run.get("head_repository") or {}).get("full_name") == REPO)


def check_ci(sha, wait=False):
    """Only the main push tests all five targets. Dispatch builds can overlap it."""
    deadline = time.monotonic() + 90 * 60
    retry_grace = {}
    while True:
        runs = api(f"actions/workflows/ci.yml/runs?event=push&branch=main&head_sha={sha}&per_page=1")
        latest = next(iter(runs["workflow_runs"]), {})
        require(on_main(latest, sha, "ci", "push"), "No matching main push CI run")
        if latest.get("conclusion") == "success":
            return
        pending = (latest.get("status") in ("queued", "pending", "in_progress", "waiting")
                   and latest.get("conclusion") is None)
        # If both builds finish together, let the runner-capacity workflow
        # restart CI before failing the gate. Only success can open the gate.
        if (wait and latest.get("conclusion") == "failure" and latest.get("run_attempt", 3) <= 2
                and any(j["conclusion"] == "cancelled" and j["labels"] == ["macos-15"]
                        and not j["runner_id"] and not j["steps"]
                        for j in api(f"actions/runs/{latest['id']}/jobs?per_page=100")["jobs"])):
            until = retry_grace.setdefault(latest["run_attempt"], time.monotonic() + 90)
            pending = time.monotonic() < until
        require(wait and pending and time.monotonic() < deadline,
                "Main CI must succeed for this commit. After a successful retry, rerun check-ci.")
        print(f"Waiting for main CI on {sha[:8]}")
        time.sleep(30)


def artifact_ids(run_id, sha):
    """Pin all five immutable artifacts from one run. Never mix in inputs-*."""
    names = {"agent-daw-" + part for part in
             ("linux", "windows", "macos", "source-and-checksums", "update-signature")}
    artifacts = api(f"actions/runs/{run_id}/artifacts?per_page=100")["artifacts"]
    selected = [a for a in artifacts if a["name"] in names]
    require(len(selected) == len(names) == len({a["id"] for a in selected})
            and {a["name"] for a in selected} == names,
            "Incomplete or duplicate release artifacts. Prepare a new signed candidate.")
    for artifact in selected:
        origin = artifact["workflow_run"]
        require(origin["id"] == run_id and origin["head_sha"] == sha
                and origin["head_branch"] == "main" and not artifact["expired"]
                and re.fullmatch("sha256:[0-9a-f]{64}", artifact.get("digest") or "")
                and isinstance(artifact["id"], int) and artifact["id"] > 0,
                "Expired or invalid candidate artifact. Prepare a new signed candidate.")
    return ",".join(str(i) for i in sorted(a["id"] for a in selected))


def candidate(sha):
    """Only signed dispatches on the exact commit can be promoted."""
    runs = api("actions/workflows/release.yml/runs?event=workflow_dispatch&branch=main"
               f"&head_sha={sha}&status=success&per_page=100")
    for run in runs["workflow_runs"]:
        if not on_main(run, sha, "release", "workflow_dispatch") or run["conclusion"] != "success":
            continue
        run_id = run["id"]
        jobs = api(f"actions/runs/{run_id}/jobs?per_page=100")["jobs"]
        passed = {j["name"] for j in jobs if j["conclusion"] == "success"}
        # A preview also has a checksums job, but skips all signing environments.
        if {"check-ci", "sign-windows", "sign-macos", "checksums", "sign-updates"} <= passed:
            return {"candidate": str(run_id), "artifact_ids": artifact_ids(run_id, sha)}
    raise SystemExit("Complete a signed rehearsal on this exact main commit before publishing")


def plan(env, version):
    require(re.fullmatch(r"[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z]+(?:[.-][0-9A-Za-z]+)*)?", version),
            "Use a release version without build metadata in Cargo.toml")
    sha, event, ref = env["GITHUB_SHA"], env["GITHUB_EVENT_NAME"], env["GITHUB_REF"]
    require(re.fullmatch("[0-9a-f]{40}", sha), "Invalid commit SHA")
    if event == "push":
        tag = TAG_PREFIX + version
        require(ref == f"refs/tags/{tag}", "Release tag must match the Agent DAW version")
        require(env["GITHUB_REPOSITORY"] == REPO, "Unexpected signing repository")
        check_refs(sha, tag)
        check_ci(sha)
        return {"version": version, "signed": "false", **candidate(sha)}
    require(event == "workflow_dispatch", "Unexpected release event")
    mode = env.get("RELEASE_MODE") or "preview"
    require(mode in ("preview", "signed"), "Unknown release mode")
    if mode == "preview":
        return {"version": f"{version}-dev.{sha[:8]}", "signed": "false"}
    require(ref == MAIN and env["GITHUB_REPOSITORY"] == REPO, "Sign on the official main only")
    check_refs(sha)
    # This is the only production build. Versioned filenames, archive roots and
    # receipts must already have their final names when the manifest is signed.
    return {"version": version, "signed": "true"}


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


def verify_candidate(directory, version, sha):
    manifest(directory, version, verify=True, signed=True)
    # git archive records the source commit in the global PAX comment.
    with tarfile.open(directory / f"agent-daw-{version}-source.tar.gz", "r:gz") as archive:
        require(archive.pax_headers.get("comment") == sha, "Wrong source commit")


def main():
    task, = sys.argv[1:]
    if task in ("plan", "publish-check"):
        version = tomllib.loads(Path("Cargo.toml").read_text())["package"]["version"]
        outputs = plan(os.environ, version)
        if task == "publish-check":
            require(os.environ["GITHUB_EVENT_NAME"] == "push" and version == os.environ["VERSION"],
                    "Cannot publish a manual build")
            require(outputs["candidate"] == os.environ["CANDIDATE"]
                    and outputs["artifact_ids"] == os.environ["ARTIFACT_IDS"],
                    "The selected candidate changed during publication")
            verify_candidate(Path("dist"), version, os.environ["GITHUB_SHA"])
        else:
            with open(os.environ["GITHUB_OUTPUT"], "a") as out:
                for key, value in outputs.items():
                    print(f"{key}={value}", file=out)
    elif task == "wait-ci":
        sha = os.environ["GITHUB_SHA"]
        check_ci(sha, wait=True)
        check_refs(sha)
    elif task == "sign-updates":
        sign_updates(Path("dist"), os.environ["VERSION"])
    elif task == "checksums":
        manifest(Path("dist"), os.environ["VERSION"])
    else:
        raise SystemExit("Expected plan, wait-ci, publish-check, sign-updates or checksums")


if __name__ == "__main__":
    main()
