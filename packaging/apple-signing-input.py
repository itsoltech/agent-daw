"""Install Apple credentials from a trusted local terminal into release-macos."""
import argparse
import base64
import getpass
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import warnings

REPOSITORY = "itsoltech/agent-daw"
ENVIRONMENT = "release-macos"


def run(*args, data=b""):
    return subprocess.run(args, input=data, capture_output=True, check=False)


def certificate_team(p12, password):
    # Only public certificate data leaves OpenSSL. Its diagnostics list bag types.
    for extra in [(), ("-legacy",)]:
        result = run("openssl", "pkcs12", *extra, "-in", str(p12), "-clcerts", "-nokeys",
                     "-info", "-passin", "stdin", data=password + b"\n")
        if result.returncode == 0:
            break
    if result.returncode or b"keybag" not in result.stderr.lower().replace(b" ", b""):
        raise SystemExit("Sprawdź hasło i obecność klucza prywatnego w pliku .p12.")
    cert = run("openssl", "x509", "-noout", "-subject", "-nameopt", "RFC2253",
               "-checkend", "0", data=result.stdout)
    team = re.search(rb"OU=([A-Z0-9]{10})(?:,|$)", cert.stdout, flags=re.MULTILINE)
    if cert.returncode or b"CN=Developer ID Application:" not in cert.stdout or not team:
        raise SystemExit("Potrzebny jest ważny certyfikat Developer ID Application.")
    return team[1]


def upload(values):
    for name, value in values.items():
        result = run("gh", "secret", "set", name, "--repo", f"github.com/{REPOSITORY}",
                     "--env", ENVIRONMENT, data=value)
        if result.returncode:
            raise SystemExit(f"Zapis {name} nie powiódł się. Sprawdź dostęp i ponów konfigurację.")
        print(f"Zapisano {name}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("p12", type=Path)
    parser.add_argument("p8", type=Path)
    args = parser.parse_args()
    if not sys.stdin.isatty():
        raise SystemExit("Uruchom w prywatnym terminalu.")
    for path, suffix in [(args.p12, ".p12"), (args.p8, ".p8")]:
        if path.suffix.lower() != suffix or not path.is_file() or not 0 < path.stat().st_size <= 36 * 1024:
            raise SystemExit(f"Sprawdź plik {suffix}. Limit po kodowaniu Base64 wynosi 48 KiB.")
    # Do not let a local gh configuration redirect credentials to a different host.
    os.environ.pop("GH_DEBUG", None)
    os.environ["GH_HOST"] = "github.com"
    base = f"repos/{REPOSITORY}/environments/{ENVIRONMENT}"
    config = run("gh", "api", "--hostname", "github.com", base)
    if config.returncode:
        raise SystemExit("Sprawdź logowanie gh oraz uprawnienia do środowiska release-macos.")
    rules = {rule["type"] for rule in json.loads(config.stdout)["protection_rules"]}
    if not {"required_reviewers", "branch_policy"} <= rules:
        raise SystemExit("Najpierw włącz ograniczenie gałęzi i obowiązkową akceptację środowiska.")
    secrets = run("gh", "api", "--hostname", "github.com", base + "/secrets")
    required = {"APPLE_API_ISSUER_ID", "APPLE_API_KEY_ID", "MACOS_TEAM_ID"}
    if secrets.returncode or not required <= {x["name"] for x in json.loads(secrets.stdout)["secrets"]}:
        raise SystemExit("Najpierw ustaw identyfikatory zespołu, klucza i wystawcy w release-macos.")
    key = args.p8.read_bytes()
    if not key.startswith(b"-----BEGIN PRIVATE KEY-----"):
        raise SystemExit("Sprawdź klucz API App Store Connect.")
    if run("openssl", "ec", "-noout", "-check", "-passin", "pass:", data=key).returncode:
        raise SystemExit("Nieprawidłowy klucz API.")
    print(f"GitHub • {REPOSITORY} • {ENVIRONMENT}")
    warnings.simplefilter("error", getpass.GetPassWarning)
    password = getpass.getpass("Hasło pliku .p12: ").encode()
    if not password:
        raise SystemExit("Plik .p12 musi mieć hasło.")
    certificate_team(args.p12, password)
    values = {
        "MACOS_CERTIFICATE_P12_BASE64": base64.b64encode(args.p12.read_bytes()),
        "APPLE_API_KEY_P8_BASE64": base64.b64encode(key),
        "MACOS_CERTIFICATE_PASSWORD": password,
    }
    upload(values)


if __name__ == "__main__":
    main()
