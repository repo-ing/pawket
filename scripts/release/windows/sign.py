"""Sign Pawket's Windows executables with Azure Artifact Signing.

Credentials come only from the environment (GitHub Actions secrets in CI):

  AZURE_TENANT_ID, AZURE_CLIENT_ID, AZURE_CLIENT_SECRET
      an app registration holding the "Artifact Signing Certificate Profile
      Signer" role on the certificate profile
  PAWKET_SIGNING_ENDPOINT   the account's regional endpoint, e.g. https://eus.codesigning.azure.net
  PAWKET_SIGNING_ACCOUNT    the Artifact Signing account name
  PAWKET_SIGNING_PROFILE    the certificate profile name

With none of them set, builds stay unsigned, as before, and Windows warns
whoever downloads them. PAWKET_REQUIRE_SIGNING=1 (set for tagged releases)
turns a missing or partial setup into an error.

  python sign.py FILE...   sign and verify each file
"""

from collections.abc import Callable, Mapping, Sequence
from dataclasses import dataclass
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from urllib.request import urlopen
from zipfile import ZipFile

CREDENTIALS = ("AZURE_TENANT_ID", "AZURE_CLIENT_ID", "AZURE_CLIENT_SECRET")
SETTINGS = ("PAWKET_SIGNING_ENDPOINT", "PAWKET_SIGNING_ACCOUNT", "PAWKET_SIGNING_PROFILE")
REQUIRE = "PAWKET_REQUIRE_SIGNING"
# Microsoft's SignTool plug-in for Artifact Signing, pinned by checksum. 1.0.146 needs
# .NET 8 or newer; 1.0.151 needs .NET 10, which older runner images lack.
CLIENT_URL = "https://www.nuget.org/api/v2/package/Microsoft.ArtifactSigning.Client/1.0.146"
CLIENT_SHA256 = "7761e5d8f31e54b764da21d33cd8b0a2940e1b05526c7dfcb5e94b0431426f70"
CLIENT_DLIB = "bin/x64/Azure.CodeSigning.Dlib.dll"
TIMESTAMP_URL = "http://timestamp.acs.microsoft.com"
ENDPOINT_PATTERN = re.compile(r"https://[a-z0-9-]+\.codesigning\.azure\.net/?")
WINDOWS_KITS = Path(os.environ.get("ProgramFiles(x86)", r"C:\Program Files (x86)")) / "Windows Kits/10/bin"
DOWNLOAD_TIMEOUT_SECONDS = 120

Runner = Callable[..., subprocess.CompletedProcess]


class SigningError(RuntimeError):
    """Signing is misconfigured or SignTool refused a file."""


@dataclass(frozen=True)
class WindowsSigning:
    endpoint: str
    account: str
    profile: str


def from_env(env: Mapping[str, str]) -> WindowsSigning | None:
    """Return the signing setup, or None for an unsigned build."""
    names = (*CREDENTIALS, *SETTINGS)
    if not any(env.get(name) for name in names):
        if env.get(REQUIRE, "") == "1":
            raise SigningError(f"{REQUIRE}=1 but no Windows signing secrets are set: {', '.join(names)}")
        return None
    missing = [name for name in names if not env.get(name)]
    if missing:
        raise SigningError(f"Windows signing is half set up; missing: {', '.join(missing)}")
    endpoint = env["PAWKET_SIGNING_ENDPOINT"]
    if not ENDPOINT_PATTERN.fullmatch(endpoint):
        raise SigningError("PAWKET_SIGNING_ENDPOINT must look like https://eus.codesigning.azure.net")
    return WindowsSigning(endpoint, env["PAWKET_SIGNING_ACCOUNT"], env["PAWKET_SIGNING_PROFILE"])


def metadata(signing: WindowsSigning) -> dict[str, str]:
    return {"Endpoint": signing.endpoint, "CodeSigningAccountName": signing.account,
            "CertificateProfileName": signing.profile}


def sign_command(signtool: Path, dlib: Path, metadata_file: Path, files: Sequence[Path]) -> list[str]:
    return [str(signtool), "sign", "/v", "/fd", "SHA256", "/tr", TIMESTAMP_URL, "/td", "SHA256",
            "/dlib", str(dlib), "/dmdf", str(metadata_file), *map(str, files)]


def verify_command(signtool: Path, files: Sequence[Path]) -> list[str]:
    return [str(signtool), "verify", "/pa", "/all", *map(str, files)]


def find_signtool(env: Mapping[str, str]) -> Path:
    if env.get("PAWKET_SIGNTOOL"):
        return Path(env["PAWKET_SIGNTOOL"])
    found = sorted(WINDOWS_KITS.glob("10.*/x64/signtool.exe"),
                   key=lambda path: tuple(int(part) for part in path.parts[-3].split(".")))
    if not found:
        raise SigningError(f"No x64 signtool.exe under {WINDOWS_KITS}; install the Windows SDK")
    return found[-1]


def client_dlib(cache: Path, fetch: Callable[[str], bytes] | None = None) -> Path:
    """Download Microsoft's signing plug-in once, check its hash, and return the DLL."""
    package = cache / "artifact-signing-client.nupkg"
    if not package.exists():
        cache.mkdir(parents=True, exist_ok=True)
        package.write_bytes((fetch or download)(CLIENT_URL))
    if hashlib.sha256(package.read_bytes()).hexdigest() != CLIENT_SHA256:
        package.unlink()
        raise SigningError("Checksum mismatch for the Artifact Signing client package")
    dlib = cache / "client" / CLIENT_DLIB
    if not dlib.exists():
        with ZipFile(package) as archive:
            archive.extractall(cache / "client")
    return dlib


def download(url: str) -> bytes:
    with urlopen(url, timeout=DOWNLOAD_TIMEOUT_SECONDS) as response:
        return response.read()


def run(command: Sequence[str], **kwargs) -> subprocess.CompletedProcess:
    return subprocess.run(command, check=True, **kwargs)


def sign_files(files: Sequence[Path], signing: WindowsSigning, env: Mapping[str, str] = os.environ,
               runner: Runner = run, dlib: Path | None = None) -> None:
    """Sign every file in one SignTool call, then check each signature chains to a trusted root."""
    missing = [str(path) for path in files if not path.is_file()]
    if missing:
        raise SigningError(f"Nothing to sign at: {', '.join(missing)}")
    signtool = find_signtool(env)
    cache = Path(env.get("RUNNER_TEMP") or tempfile.gettempdir()) / "pawket-artifact-signing"
    dlib = dlib or client_dlib(cache)
    with tempfile.TemporaryDirectory() as directory:
        metadata_file = Path(directory) / "metadata.json"
        metadata_file.write_text(json.dumps(metadata(signing)))
        runner(sign_command(signtool, dlib, metadata_file, files))
    runner(verify_command(signtool, files))


def main(argv: Sequence[str], env: Mapping[str, str]) -> None:
    if not argv:
        raise SystemExit(__doc__)
    signing = from_env(env)
    if signing is None:
        print(f"Windows signing is not set up; leaving {len(argv)} file(s) unsigned", file=sys.stderr)
        return
    sign_files([Path(arg) for arg in argv], signing, env)


if __name__ == "__main__":
    try:
        main(sys.argv[1:], os.environ)
    except SigningError as error:
        raise SystemExit(f"error: {error}") from None
