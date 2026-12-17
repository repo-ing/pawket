"""Sign Pawket's macOS builds with a Developer ID and notarize them with Apple.

Credentials come only from the environment (GitHub Actions secrets in CI),
never from files in the repository:

  PAWKET_MAC_SIGN_IDENTITY   "Developer ID Application: Name (TEAMID)" or its SHA-1
  PAWKET_MAC_CERT_P12        base64 .p12 holding that certificate and its key (CI only)
  PAWKET_MAC_CERT_PASSWORD   the .p12 export password (CI only)
  PAWKET_NOTARY_KEY          base64 App Store Connect API key (.p8 file contents)
  PAWKET_NOTARY_KEY_ID       that key's ID
  PAWKET_NOTARY_ISSUER       the App Store Connect issuer ID

With none of them set, builds are ad hoc signed, as before, and macOS warns
whoever downloads them. PAWKET_REQUIRE_SIGNING=1 (set for tagged releases)
turns a missing or partial setup into an error.

  python mac_sign.py setup-keychain    import the .p12 into a throwaway keychain (CI only)
  python mac_sign.py remove-keychain   delete that keychain
  python mac_sign.py binary FILE...    sign standalone executables
  python mac_sign.py notarize ZIP...   notarize archives of standalone executables
"""

import base64
from collections.abc import Callable, Iterable, Mapping, Sequence
from dataclasses import dataclass
import filecmp
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import sys
import tempfile

IDENTITY = "PAWKET_MAC_SIGN_IDENTITY"
CERT_P12, CERT_PASSWORD = "PAWKET_MAC_CERT_P12", "PAWKET_MAC_CERT_PASSWORD"
NOTARY = ("PAWKET_NOTARY_KEY", "PAWKET_NOTARY_KEY_ID", "PAWKET_NOTARY_ISSUER")
REQUIRE = "PAWKET_REQUIRE_SIGNING"
KEYCHAIN_NAME = "pawket-signing.keychain-db"
NOTARY_TIMEOUT = "45m"
AD_HOC = "-"
THIN_MAGICS = {b"\xfe\xed\xfa\xce", b"\xfe\xed\xfa\xcf", b"\xce\xfa\xed\xfe", b"\xcf\xfa\xed\xfe"}
FAT_MAGICS = {b"\xca\xfe\xba\xbe", b"\xca\xfe\xba\xbf"}
# A fat header's second word counts architectures; a Java class file, which
# shares the CAFEBABE magic, has its format version (45 or more) there.
JAVA_CLASS_MIN_VERSION = 45
# Executables that need more than the hardened runtime allows by default.
EXTRA_ENTITLEMENTS = {"yt-dlp_macos": Path(__file__).resolve().parent / "mac-app/python-runtime.entitlements"}
# Needed in every build, signed or not: macOS loads only sandboxed extensions.
SHARE_EXTENSION = "PawketShare.appex"
ALWAYS_ENTITLEMENTS = {SHARE_EXTENSION: Path(__file__).resolve().parent / "mac-app/share.entitlements"}
IDENTITY_PATTERN = re.compile(r"Developer ID Application: .+ \([A-Z0-9]{10}\)|[0-9A-F]{40}")


Runner = Callable[..., subprocess.CompletedProcess]


class SigningError(RuntimeError):
    """Signing is misconfigured or Apple refused the build."""


@dataclass(frozen=True)
class MacSigning:
    identity: str
    notary_key: str
    notary_key_id: str
    notary_issuer: str


def required(env: Mapping[str, str]) -> bool:
    return env.get(REQUIRE, "") == "1"


def from_env(env: Mapping[str, str]) -> MacSigning | None:
    """Return the signing setup, or None for an ad hoc build."""
    names = (IDENTITY, *NOTARY)
    present = [name for name in names if env.get(name)]
    if not present:
        if required(env):
            raise SigningError(f"{REQUIRE}=1 but no Mac signing secrets are set: {', '.join(names)}")
        return None
    missing = [name for name in names if not env.get(name)]
    if missing:
        # A signed but un-notarized app still gets the same Gatekeeper warning.
        raise SigningError(f"Mac signing is half set up; missing: {', '.join(missing)}")
    if not IDENTITY_PATTERN.fullmatch(env[IDENTITY]):
        raise SigningError(f"{IDENTITY} must be 'Developer ID Application: Name (TEAMID)' or a SHA-1")
    return MacSigning(env[IDENTITY], *(env[name] for name in NOTARY))


def is_macho(path: Path) -> bool:
    with path.open("rb") as source:
        head = source.read(8)
    if head[:4] in THIN_MAGICS:
        return True
    return head[:4] in FAT_MAGICS and len(head) == 8 \
        and int.from_bytes(head[4:], "big") < JAVA_CLASS_MIN_VERSION


def macho_files(root: Path) -> list[Path]:
    """Every Mach-O file under root, deepest first, so nested code is signed before its container."""
    found = []
    for folder, _, names in os.walk(root):  # never follows symlinks
        found += [path for path in (Path(folder) / name for name in names)
                  if path.is_file() and not path.is_symlink() and is_macho(path)]
    return sorted(found, key=lambda path: (-len(path.parts), str(path)))


def same_tree(a: Path, b: Path) -> bool:
    if a.is_file() or b.is_file():
        return a.is_file() and b.is_file() and filecmp.cmp(a, b, shallow=False)
    names = sorted(path.name for path in a.iterdir())
    return names == sorted(path.name for path in b.iterdir()) \
        and all(same_tree(a / name, b / name) for name in names)


def restore_framework_links(root: Path) -> None:
    """Put back the symlinks a ZIP dropped from a framework, so codesign can sign it.

    yt-dlp's macOS folder build unpacks Python.framework with full copies where
    Versions/Current, Python and Resources should be links, and codesign then
    calls the bundle ambiguous. Copies are replaced only if they match exactly.
    """
    for framework in sorted(root.rglob("*.framework")):
        versions = framework / "Versions"
        real = [path for path in versions.iterdir() if path.name != "Current" and not path.is_symlink()] \
            if versions.is_dir() else []
        if len(real) != 1:
            continue
        version, current = real[0], versions / "Current"
        tops = [path for path in framework.iterdir() if path.name != "Versions"]
        copies = [current, *tops]
        if not any(path.exists() and not path.is_symlink() for path in copies):
            continue
        for path in copies:
            source = version / path.name if path in tops else version
            if path.is_symlink() or not path.exists():
                continue
            if not same_tree(path, source):
                raise SigningError(f"{path} differs from {source}; not replacing it with a link")
            shutil.rmtree(path) if path.is_dir() else path.unlink()
        if not current.exists():
            current.symlink_to(version.name)
        for path in tops:
            if not path.is_symlink():
                path.symlink_to(Path("Versions/Current") / path.name)


def codesign_command(identity: str, path: Path, hardened: bool) -> list[str]:
    command = ["codesign", "--force", "--sign", identity]
    if identity != AD_HOC:
        command.append("--timestamp")
    if path.name in ALWAYS_ENTITLEMENTS:
        command += ["--entitlements", str(ALWAYS_ENTITLEMENTS[path.name])]
        return command + (["--options", "runtime"] if hardened else []) + [str(path)]
    if hardened:
        command += ["--options", "runtime"]
        if path.name in EXTRA_ENTITLEMENTS:
            command += ["--entitlements", str(EXTRA_ENTITLEMENTS[path.name])]
        else:
            # Keeping each file's own entitlements keeps the ones Deno needs for its JIT.
            command.append("--preserve-metadata=entitlements")
    return command + [str(path)]


def run(command: Sequence[str], **kwargs) -> subprocess.CompletedProcess:
    return subprocess.run(command, check=True, **kwargs)


def sign_paths(paths: Iterable[Path], signing: MacSigning | None, runner: Runner = run,
               hardened: bool | None = None) -> None:
    """Notarization needs the hardened runtime. Ad hoc builds go without it by
    default: it refuses libraries from a different Team ID, and ad hoc code has none."""
    identity = signing.identity if signing else AD_HOC
    hardened = signing is not None if hardened is None else hardened
    for path in paths:
        runner(codesign_command(identity, path, hardened))
        runner(["codesign", "--verify", "--strict", str(path)])


def sign_app(app: Path, signing: MacSigning | None, runner: Runner = run,
             hardened: bool | None = None) -> None:
    """Sign every executable inside the app, then its extensions, then the app."""
    restore_framework_links(app / "Contents")
    extensions = sorted((app / "Contents/PlugIns").glob("*.appex"))
    sign_paths([*macho_files(app / "Contents"), *extensions, app], signing, runner, hardened)
    runner(["codesign", "--verify", "--deep", "--strict", str(app)])


def notarize(archive: Path, signing: MacSigning, runner: Runner = run) -> str:
    """Submit an archive and wait. Raises with Apple's log unless it is accepted."""
    with tempfile.TemporaryDirectory() as directory:
        key = Path(directory) / "notary-key.p8"
        key.touch(mode=0o600)
        key.write_bytes(base64.b64decode(signing.notary_key, validate=True))
        auth = ["--key", str(key), "--key-id", signing.notary_key_id, "--issuer", signing.notary_issuer]
        submitted = runner(["xcrun", "notarytool", "submit", str(archive), *auth, "--wait",
                            "--timeout", NOTARY_TIMEOUT, "--output-format", "json"],
                           capture_output=True, text=True)
        result = json.loads(submitted.stdout)
        if result.get("status") == "Accepted":
            return result["id"]
        log = ""
        if result.get("id"):
            log = runner(["xcrun", "notarytool", "log", result["id"], *auth],
                         capture_output=True, text=True).stdout
        raise SigningError(f"Apple did not accept {archive.name}: {result.get('status')}\n{log}")


def staple(app: Path, runner: Runner = run) -> None:
    runner(["xcrun", "stapler", "staple", str(app)])
    runner(["xcrun", "stapler", "validate", str(app)])


def keychain_path(env: Mapping[str, str]) -> Path:
    return Path(env["RUNNER_TEMP"]) / KEYCHAIN_NAME


def setup_keychain(env: Mapping[str, str], runner: Runner = run) -> Path | None:
    """Import the .p12 into a throwaway keychain on a CI runner. Never on a person's Mac."""
    if not env.get(CERT_P12):
        if required(env):
            raise SigningError(f"{REQUIRE}=1 but {CERT_P12} is not set")
        return None
    if env.get("CI") != "true" or not env.get("RUNNER_TEMP"):
        raise SigningError("setup-keychain only runs on a CI runner; locally, use your own login keychain")
    keychain = keychain_path(env)
    password = secrets.token_urlsafe(24)
    with tempfile.TemporaryDirectory() as directory:
        p12 = Path(directory) / "signing.p12"
        p12.touch(mode=0o600)
        p12.write_bytes(base64.b64decode(env[CERT_P12], validate=True))
        runner(["security", "create-keychain", "-p", password, str(keychain)])
        runner(["security", "set-keychain-settings", "-lut", "21600", str(keychain)])
        runner(["security", "unlock-keychain", "-p", password, str(keychain)])
        runner(["security", "import", str(p12), "-k", str(keychain), "-f", "pkcs12",
                "-P", env.get(CERT_PASSWORD, ""), "-T", "/usr/bin/codesign"])
    runner(["security", "set-key-partition-list", "-S", "apple-tool:,apple:,codesign:",
            "-s", "-k", password, str(keychain)], stdout=subprocess.DEVNULL)
    listed = runner(["security", "list-keychains", "-d", "user"], capture_output=True, text=True).stdout
    existing = [line.strip().strip('"') for line in listed.splitlines() if line.strip()]
    runner(["security", "list-keychains", "-d", "user", "-s", str(keychain), *existing])
    return keychain


def remove_keychain(env: Mapping[str, str], runner: Runner = run) -> None:
    if env.get("CI") == "true" and env.get("RUNNER_TEMP") and keychain_path(env).exists():
        runner(["security", "delete-keychain", str(keychain_path(env))])


def main(argv: Sequence[str], env: Mapping[str, str]) -> None:
    if not argv or argv[0] not in {"setup-keychain", "remove-keychain", "binary", "notarize"}:
        raise SystemExit(__doc__)
    command, paths = argv[0], [Path(arg) for arg in argv[1:]]
    if command == "setup-keychain":
        setup_keychain(env)
        return
    if command == "remove-keychain":
        remove_keychain(env)
        return
    signing = from_env(env)
    if signing is None:
        print(f"Mac signing is not set up; leaving {len(paths)} file(s) ad hoc signed", file=sys.stderr)
        return
    if command == "binary":
        sign_paths(paths, signing)
    else:
        for path in paths:
            print(f"{path.name}: notarized as {notarize(path, signing)}")


if __name__ == "__main__":
    try:
        main(sys.argv[1:], os.environ)
    except SigningError as error:
        raise SystemExit(f"error: {error}") from None
