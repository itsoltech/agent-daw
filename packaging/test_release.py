"""Offline release policy checks, without calling GitHub or signing services."""
import base64
import json
import subprocess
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
        self.run = {"head_sha": SHA, "conclusion": "success", "head_branch": "main", "event": "push"}
        self.trial = dict(self.run, id=1, event="workflow_dispatch")
        self.jobs = [{"name": n, "conclusion": "success"}
                     for n in ("sign-windows", "sign-macos", "checksums", "sign-updates")]
        def respond(path):
            if path.startswith("actions/workflows/release.yml/runs?"):
                return {"workflow_runs": [self.trial]}
            if path == "actions/runs/1/jobs?per_page=100":
                return {"jobs": self.jobs}
            return self.api.return_value
        self.api.side_effect = respond
        self.api.return_value = {"workflow_runs": [self.run]}
        self.remote = self.enterContext(patch.object(release.subprocess, "check_output"))
        self.main = f"{SHA}\trefs/heads/main\n"
        self.tag = f"{SHA}\trefs/tags/{TAG}\n"
        self.remote.return_value = self.main + self.tag

    def test_preview_no_credentials(self):
        for ref in [release.MAIN, "refs/heads/feature", "refs/tags/v1.2.3"]:
            self.assertEqual(release.plan(env(ref), VERSION), ("1.2.3-dev.bbbbbbbb", False))
        self.api.assert_not_called()
        self.remote.assert_not_called()

    def test_signed_rehearsal_never_publishes(self):
        self.assertEqual(release.plan(env(mode="signed"), VERSION), ("1.2.3-signed.bbbbbbbb", True))
        with patch.dict(release.os.environ, env(mode="signed")), patch("sys.argv", ["release.py", "publish-check"]):
            with self.assertRaisesRegex(SystemExit, "Cannot publish"):
                release.main()

    def test_valid_tag_including_annotated(self):
        for tag in [self.tag, self.tag.replace(SHA, "a" * 40) + self.tag.rstrip() + "^{}\n"]:
            self.remote.return_value = self.main + tag
            self.assertEqual(release.plan(env("refs/tags/" + TAG, "push"), VERSION), (VERSION, True))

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
        self.assertEqual(release.plan(env("refs/tags/" + TAG, "push"), VERSION), (VERSION, True))

    def test_signing_requires_exact_files_and_a_matching_private_key(self):
        directory = Path(self.enterContext(tempfile.TemporaryDirectory()))
        public = directory / "test-key.pem"
        dist = directory / "dist"
        dist.mkdir()
        for suffix in (*release.PLATFORMS, "source.tar.gz"):
            (dist / f"agent-daw-{VERSION}-{suffix}").write_text(suffix)
        for script in ("install.sh", "install.ps1"):
            (dist / script).write_text(script)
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
        release.manifest(dist, VERSION, verify=True, signed=True)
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
