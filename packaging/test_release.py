"""Offline release policy checks, without calling GitHub or signing services."""
import base64
import json
import subprocess
import tarfile
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import release

SHA = "b" * 40
VERSION = "1.2.3"
TAG = "agent-daw-v" + VERSION
SUBJECT = "repo:itsoltech@132451117/agent-daw@1519193497:environment:release-windows"


def env(ref=release.MAIN, event="workflow_dispatch", mode="preview"):
    return {"GITHUB_SHA": SHA, "GITHUB_EVENT_NAME": event, "GITHUB_REF": ref,
            "GITHUB_REPOSITORY": release.REPO, "RELEASE_MODE": mode}


class TestRelease(unittest.TestCase):
    def setUp(self):
        self.api = self.enterContext(patch.object(release, "api"))
        self.run = {"head_sha": SHA, "conclusion": "success", "head_branch": "main", "event": "push",
                    "path": ".github/workflows/ci.yml", "head_repository": {"full_name": release.REPO}}
        self.trial = dict(self.run, id=1, event="workflow_dispatch", path=".github/workflows/release.yml")
        self.artifacts = [
            {"id": i, "name": name, "expired": False, "digest": "sha256:" + "f" * 64,
             "workflow_run": {"id": 1, "head_sha": SHA, "head_branch": "main"}}
            for i, name in enumerate(("agent-daw-linux", "agent-daw-windows", "agent-daw-macos",
                                      "agent-daw-source-and-checksums", "agent-daw-update-signature",
                                      "inputs-windows", "inputs-macos"), start=1)]
        self.promotion = {"version": VERSION, "signed": "false", "candidate": "1", "artifact_ids": "1,2,3,4,5"}
        self.jobs = [{"name": n, "conclusion": "success"}
                     for n in ("check-ci", "sign-windows", "sign-macos", "checksums", "sign-updates")]
        def respond(path):
            if path.startswith("actions/workflows/release.yml/runs?"):
                return {"workflow_runs": [self.trial]}
            if path == "actions/runs/1/jobs?per_page=100":
                return {"jobs": self.jobs}
            if path == "actions/runs/1/artifacts?per_page=100":
                return {"artifacts": self.artifacts}
            self.assertTrue(path.startswith("actions/workflows/ci.yml/runs?"))
            return self.api.return_value
        self.api.side_effect = respond
        self.api.return_value = {"workflow_runs": [self.run]}
        self.remote = self.enterContext(patch.object(release.subprocess, "check_output"))
        self.main = f"{SHA}\trefs/heads/main\n"
        self.tag = f"{SHA}\trefs/tags/{TAG}\n"
        self.remote.return_value = self.main + self.tag

    def test_preview_no_credentials(self):
        for ref in [release.MAIN, "refs/heads/feature", "refs/tags/v1.2.3"]:
            self.assertEqual(release.plan(env(ref), VERSION), {"version": "1.2.3-dev.bbbbbbbb", "signed": "false"})
        self.api.assert_not_called()
        self.remote.assert_not_called()

    def test_signed_rehearsal_never_publishes(self):
        self.assertEqual(release.plan(env(mode="signed"), VERSION), {"version": VERSION, "signed": "true"})
        with patch.dict(release.os.environ, env(mode="signed")), patch("sys.argv", ["release.py", "publish-check"]):
            with self.assertRaisesRegex(SystemExit, "Cannot publish"):
                release.main()

    def test_build_overlaps_tests_but_signing_waits_for_main_ci(self):
        pending = dict(self.run, status="in_progress", conclusion=None)
        with patch.object(release.time, "sleep") as sleep:
            with patch.object(release, "api", side_effect=[{"workflow_runs": [pending]},
                                                           {"workflow_runs": [self.run]}]) as api:
                release.plan(env(mode="signed"), VERSION)
                api.assert_not_called()
                release.check_ci(SHA, wait=True)
            sleep.assert_called_once_with(30)
        for changes in (dict(conclusion="failure"), dict(conclusion="cancelled"),
                        dict(event="pull_request"), dict(head_repository={"full_name": "other/repo"})):
            self.api.return_value = {"workflow_runs": [dict(self.run, **changes)]}
            with self.assertRaises(SystemExit):
                release.check_ci(SHA, wait=True)

    def test_ci_retry_must_finish_successfully_before_signing(self):
        failed = dict(self.run, id=1, run_attempt=1, conclusion="failure")
        cancelled = {"conclusion": "cancelled", "labels": ["macos-15"], "runner_id": 0, "steps": []}
        responses = [{"workflow_runs": [failed]}, {"jobs": [cancelled]}, {"workflow_runs": [self.run]}]
        with patch.object(release.time, "sleep") as sleep, patch.object(release, "api", side_effect=responses):
            release.check_ci(SHA, wait=True)
            sleep.assert_called_once_with(30)
        with patch.object(release, "api", return_value={"workflow_runs": [failed]}), self.assertRaises(SystemExit):
            release.check_ci(SHA)

    def test_invalid_missing_expired_or_mixed_artifacts(self):
        tag_env = env("refs/tags/" + TAG, "push")
        for change in (dict(expired=True), dict(name="agent-daw-extra"), dict(digest=""),
                       dict(name="agent-daw-linux"), dict(id=0), dict(id=1),
                       dict(workflow_run={"id": 2, "head_branch": "main", "head_sha": SHA}),
                       dict(workflow_run={"id": 1, "head_branch": "main", "head_sha": "f" * 40})):
            with patch.dict(self.artifacts[1], change), self.assertRaises(SystemExit):
                release.plan(tag_env, VERSION)
        for change in (dict(path=".github/workflows/ci.yml"), dict(event="push"),
                       dict(head_repository={"full_name": "owner/fork"})):
            with patch.dict(self.trial, change), self.assertRaises(SystemExit):
                release.plan(tag_env, VERSION)

    def test_revalidate_selection_before_publication(self):
        config = dict(env("refs/tags/" + TAG, "push"), VERSION=VERSION, CANDIDATE="1",
                      ARTIFACT_IDS="1,2,3,4,5")
        with patch.dict(release.os.environ, config), patch("sys.argv", ["release.py", "publish-check"]), \
                patch.object(release.tomllib, "loads", return_value={"package": {"version": VERSION}}), \
                patch.object(release, "verify_candidate") as verify:
            release.main()
            verify.assert_called_once_with(Path("dist"), VERSION, SHA)
            for change in (dict(CANDIDATE="2"), dict(ARTIFACT_IDS="1,2,3,4,6")):
                with patch.dict(release.os.environ, change), self.assertRaisesRegex(SystemExit, "changed"):
                    release.main()

    def test_valid_tag_including_annotated(self):
        for tag in [self.tag, self.tag.replace(SHA, "a" * 40) + self.tag.rstrip() + "^{}\n"]:
            self.remote.return_value = self.main + tag
            self.assertEqual(release.plan(env("refs/tags/" + TAG, "push"), VERSION), self.promotion)

    def test_tag_requires_a_signed_rehearsal_on_the_exact_commit(self):
        for job in self.jobs:
            with patch.dict(job, conclusion="skipped"), self.assertRaisesRegex(SystemExit, "signed rehearsal"):
                release.plan(env("refs/tags/" + TAG, "push"), VERSION)
        for change in (dict(head_sha="c" * 40), dict(head_branch="dev"), dict(conclusion="failure")):
            with patch.dict(self.trial, change), self.assertRaisesRegex(SystemExit, "signed rehearsal"):
                release.plan(env("refs/tags/" + TAG, "push"), VERSION)

    def test_reject_wrong_event_ref_version_or_repo(self):
        for config in [env("refs/heads/main", "push"), env("refs/tags/agent-daw-v1.2.4", "push"),
                       env("refs/tags/v1.2.3", "push"), env("refs/tags/v0.2.0", "push"),
                       env("refs/tags/" + TAG, mode="signed"), env("refs/heads/test", mode="signed"),
                       env(event="pull_request"), env(mode="unknown"),
                       dict(env(mode="signed"), GITHUB_REPOSITORY="other/repo")]:
            with self.assertRaises(SystemExit):
                release.plan(config, VERSION)
        with self.assertRaises(SystemExit):
            release.plan(env(), VERSION + "\nsigned=true")
        self.remote.assert_not_called()

    def test_reject_moved_or_missing_refs_and_stale_failed_or_partial_ci(self):
        for refs in [self.main, self.main + self.tag.replace(SHA, "c" * 40), self.tag,
                     self.main.replace(SHA, "a" * 40) + self.tag]:
            self.remote.return_value = refs
            with self.assertRaises(SystemExit):
                release.plan(env("refs/tags/" + TAG, "push"), VERSION)
        self.remote.return_value = self.main + self.tag
        for changes in [{"head_branch": "test"}, {"head_sha": "a" * 40}, {"event": "workflow_dispatch"},
                        {"conclusion": "cancelled"}, {"conclusion": "failure"}, {"conclusion": None}]:
            self.api.return_value = {"workflow_runs": [dict(self.run, **changes)]}
            with self.assertRaises(SystemExit):
                release.plan(env("refs/tags/" + TAG, "push"), VERSION)

    def test_manifest(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        for suffix in (*release.PLATFORMS, "source.tar.gz"):
            (directory / f"agent-daw-{VERSION}-{suffix}").write_text(suffix)
        (directory / "install.sh").write_bytes(b"sh")
        with self.assertRaises(SystemExit):
            release.manifest(directory, VERSION)
        (directory / "install.ps1").write_bytes(b"pwsh")
        release.manifest(directory, VERSION)
        release.manifest(directory, VERSION, verify=True)
        self.assertEqual(len((directory / "SHA256SUMS").read_text().splitlines()), 8)
        extra = directory / "unsigned.exe"
        extra.write_bytes(b"exe")
        with self.assertRaises(SystemExit):
            release.manifest(directory, VERSION, verify=True)
        extra.unlink()
        (directory / "install.sh").write_bytes(b"altered")
        with self.assertRaisesRegex(SystemExit, "Checksum"):
            release.manifest(directory, VERSION, verify=True)

    def test_product_tag_is_never_an_upstream_tag(self):
        self.assertEqual(release.TAG_PREFIX, "agent-daw-v")
        self.assertEqual(release.plan(env("refs/tags/" + TAG, "push"), VERSION), self.promotion)

    def test_signing_requires_exact_files_and_a_matching_private_key(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        public = directory / "test-key.pem"
        dist = directory / "dist"
        dist.mkdir()
        for suffix in (*release.PLATFORMS, "source.tar.gz"):
            (dist / f"agent-daw-{VERSION}-{suffix}").write_text(suffix)
        for script in ("install.sh", "install.ps1"):
            (dist / script).write_text(script)
        with tarfile.open(dist / f"agent-daw-{VERSION}-source.tar.gz", "w:gz",
                          pax_headers={"comment": SHA}) as archive:
            archive.addfile(tarfile.TarInfo("Cargo.lock"))
        release.manifest(dist, VERSION)
        def generate():
            return subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519", "-outform", "DER"],
                                  check=True, capture_output=True).stdout
        private = generate()
        public.write_bytes(subprocess.run(["openssl", "pkey", "-inform", "DER", "-pubout"],
                                          input=private, check=True, capture_output=True).stdout)
        self.enterContext(patch.object(release, "PUBLIC_KEY", public))
        self.enterContext(patch.dict(release.os.environ, {"UPDATE_SIGNING_KEY": ""}))
        with self.assertRaisesRegex(SystemExit, "required"):
            release.sign_updates(dist, VERSION)
        release.os.environ["UPDATE_SIGNING_KEY"] = base64.b64encode(private).decode()
        release.sign_updates(dist, VERSION)
        release.verify_candidate(dist, VERSION, SHA)
        with self.assertRaisesRegex(SystemExit, "Wrong source commit"):
            release.verify_candidate(dist, VERSION, "f" * 40)
        self.assertNotIn("UPDATE_SIGNING_KEY", release.os.environ)
        sig = dist / "SHA256SUMS.sig"
        sig.write_bytes(base64.b64encode(bytes(64)))
        with self.assertRaisesRegex(SystemExit, "Invalid update signature"):
            release.manifest(dist, VERSION, verify=True, signed=True)
        sig.unlink()
        release.os.environ["UPDATE_SIGNING_KEY"] = base64.b64encode(generate()).decode()
        with self.assertRaisesRegex(SystemExit, "Invalid update signature"):
            release.sign_updates(dist, VERSION)

    def test_limited_azure_identity(self):
        template = json.loads((Path(__file__).parent / "windows/azure.json").read_text())
        identity, trust, role = template["resources"]
        self.assertEqual(identity["type"], "Microsoft.ManagedIdentity/userAssignedIdentities")
        self.assertEqual(trust["type"], identity["type"] + "/federatedIdentityCredentials")
        self.assertEqual(trust["properties"], {
            "subject": SUBJECT, "issuer": "https://token.actions.githubusercontent.com",
            "audiences": ["api://AzureADTokenExchange"]})
        self.assertEqual(role["type"], "Microsoft.Authorization/roleAssignments")
        self.assertEqual(role["scope"], "[resourceId('Microsoft.CodeSigning/codeSigningAccounts/certificateProfiles', "
                         "parameters('signingAccount'), parameters('certificateProfile'))]")
        self.assertEqual(role["properties"]["roleDefinitionId"], "[variables('signer')]")
        self.assertEqual(template["variables"]["signer"], "[subscriptionResourceId('Microsoft.Authorization/roleDefinitions', "
                         "'2837e146-70d7-4cfd-ad55-7efa6464f958')]")


if __name__ == "__main__":
    unittest.main()
