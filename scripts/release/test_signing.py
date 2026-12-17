"""Offline tests for the release signing scripts: python -m unittest discover -s scripts/release -p 'test_*.py'"""

import base64
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from zipfile import ZipFile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE / "windows"))
import mac_sign  # noqa: E402
import sign as windows_sign  # noqa: E402

IDENTITY = "Developer ID Application: Example Maker (ABCDE12345)"
MAC_ENV = {"PAWKET_MAC_SIGN_IDENTITY": IDENTITY,
           "PAWKET_NOTARY_KEY": base64.b64encode(b"-----BEGIN PRIVATE KEY-----").decode(),
           "PAWKET_NOTARY_KEY_ID": "KEY123", "PAWKET_NOTARY_ISSUER": "issuer-uuid"}
WINDOWS_ENV = {"AZURE_TENANT_ID": "t", "AZURE_CLIENT_ID": "c", "AZURE_CLIENT_SECRET": "s",
               "PAWKET_SIGNING_ENDPOINT": "https://eus.codesigning.azure.net",
               "PAWKET_SIGNING_ACCOUNT": "pawket", "PAWKET_SIGNING_PROFILE": "public"}


class Recorder:
    """Stands in for subprocess.run and records each command."""

    def __init__(self, outputs=None):
        self.commands, self.outputs = [], list(outputs or [])

    def __call__(self, command, **kwargs):
        self.commands.append([str(part) for part in command])
        stdout = self.outputs.pop(0) if kwargs.get("capture_output") and self.outputs else ""
        return subprocess.CompletedProcess(command, 0, stdout=stdout)


class MacConfigTests(unittest.TestCase):
    def test_returns_none_for_an_ad_hoc_build_when_nothing_is_set(self):
        self.assertIsNone(mac_sign.from_env({}))

    def test_refuses_an_unsigned_tag_build(self):
        with self.assertRaisesRegex(mac_sign.SigningError, "PAWKET_MAC_SIGN_IDENTITY"):
            mac_sign.from_env({"PAWKET_REQUIRE_SIGNING": "1"})

    def test_refuses_signing_without_notarizing(self):
        env = {"PAWKET_MAC_SIGN_IDENTITY": IDENTITY}
        with self.assertRaisesRegex(mac_sign.SigningError, "PAWKET_NOTARY_KEY_ID"):
            mac_sign.from_env(env)

    def test_refuses_an_identity_that_is_not_developer_id(self):
        env = {**MAC_ENV, "PAWKET_MAC_SIGN_IDENTITY": "Apple Development: Someone (ABCDE12345)"}
        with self.assertRaisesRegex(mac_sign.SigningError, "Developer ID Application"):
            mac_sign.from_env(env)

    def test_reads_a_complete_setup(self):
        signing = mac_sign.from_env(MAC_ENV)
        self.assertEqual((signing.identity, signing.notary_key_id), (IDENTITY, "KEY123"))


class MachOTests(unittest.TestCase):
    def write(self, root, name, data):
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(data)
        return path

    def test_recognizes_thin_and_universal_binaries_but_not_java_or_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            thin = self.write(root, "thin", b"\xcf\xfa\xed\xfe" + b"\0" * 28)
            fat = self.write(root, "fat", b"\xca\xfe\xba\xbe\0\0\0\x02" + b"\0" * 40)
            java = self.write(root, "Thing.class", b"\xca\xfe\xba\xbe\0\0\0\x34")
            text = self.write(root, "script.sh", b"#!/bin/sh\necho hi\n")
            short = self.write(root, "short", b"\xca\xfe")
            self.assertEqual([mac_sign.is_macho(p) for p in (thin, fat, java, text, short)],
                             [True, True, False, False, False])

    def test_lists_nested_code_first_and_skips_symlinks(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            macho = b"\xcf\xfa\xed\xfe" + b"\0" * 28
            top = self.write(root, "Helpers/pawket", macho)
            deep = self.write(root, "Resources/yt/_internal/lib.so", macho)
            self.write(root, "Resources/LICENSE", b"MIT")
            (root / "Helpers/yt-dlp").symlink_to("../Resources/yt/_internal/lib.so")
            self.assertEqual(mac_sign.macho_files(root), [deep, top])


class FrameworkLinkTests(unittest.TestCase):
    def unzipped_framework(self, root, top_binary=b"python"):
        """The layout yt-dlp_macos.zip unpacks to: full copies where links belong."""
        framework = root / "_internal/Python.framework"
        for folder in ("Versions/3.15", "Versions/Current", ""):
            (framework / folder / "Resources").mkdir(parents=True, exist_ok=True)
            (framework / folder / "Resources/Info.plist").write_text("<plist/>")
            (framework / folder / "Python").write_bytes(b"python")
        (framework / "Python").write_bytes(top_binary)
        return framework

    def test_replaces_identical_copies_with_the_standard_links(self):
        with tempfile.TemporaryDirectory() as directory:
            framework = self.unzipped_framework(Path(directory))
            mac_sign.restore_framework_links(Path(directory))
            self.assertEqual(os.readlink(framework / "Versions/Current"), "3.15")
            self.assertEqual(os.readlink(framework / "Python"), "Versions/Current/Python")
            self.assertEqual(os.readlink(framework / "Resources"), "Versions/Current/Resources")
            self.assertEqual((framework / "Python").read_bytes(), b"python")
            self.assertEqual(mac_sign.macho_files(Path(directory)), [])

    def test_refuses_to_replace_a_copy_that_differs(self):
        with tempfile.TemporaryDirectory() as directory:
            framework = self.unzipped_framework(Path(directory), top_binary=b"patched")
            with self.assertRaisesRegex(mac_sign.SigningError, "differs"):
                mac_sign.restore_framework_links(Path(directory))
            self.assertEqual((framework / "Python").read_bytes(), b"patched")

    def test_leaves_a_framework_that_already_has_its_links(self):
        with tempfile.TemporaryDirectory() as directory:
            framework = Path(directory) / "Python.framework"
            (framework / "Versions/3.15").mkdir(parents=True)
            (framework / "Versions/3.15/Python").write_bytes(b"python")
            (framework / "Versions/Current").symlink_to("3.15")
            (framework / "Python").symlink_to("Versions/Current/Python")
            mac_sign.restore_framework_links(Path(directory))
            self.assertEqual(os.readlink(framework / "Python"), "Versions/Current/Python")


class MacCommandTests(unittest.TestCase):
    def test_ad_hoc_builds_skip_the_hardened_runtime_and_timestamp(self):
        runner = Recorder()
        mac_sign.sign_paths([Path("Helpers/yt-dlp_macos")], None, runner)
        self.assertEqual(runner.commands[0], ["codesign", "--force", "--sign", "-", "Helpers/yt-dlp_macos"])

    def test_developer_id_signs_with_a_secure_timestamp_and_keeps_entitlements(self):
        runner = Recorder()
        mac_sign.sign_paths([Path("Helpers/deno")], mac_sign.from_env(MAC_ENV), runner)
        command = runner.commands[0]
        self.assertIn("--timestamp", command)
        self.assertEqual(command[command.index("--options") + 1], "runtime")
        self.assertIn("--preserve-metadata=entitlements", command)

    def test_python_runtime_gets_its_library_validation_entitlement(self):
        command = mac_sign.codesign_command(IDENTITY, Path("yt-runtime/yt-dlp_macos"), hardened=True)
        entitlements = Path(command[command.index("--entitlements") + 1])
        self.assertIn("com.apple.security.cs.disable-library-validation", entitlements.read_text())
        self.assertNotIn("--preserve-metadata=entitlements", command)

    def test_signs_contents_before_the_app(self):
        with tempfile.TemporaryDirectory() as directory:
            app = Path(directory) / "Pawket.app"
            helper = app / "Contents/Helpers/pawket"
            helper.parent.mkdir(parents=True)
            helper.write_bytes(b"\xcf\xfa\xed\xfe" + b"\0" * 28)
            runner = Recorder()
            mac_sign.sign_app(app, mac_sign.from_env(MAC_ENV), runner)
            signed = [command[-1] for command in runner.commands if command[1] == "--force"]
            self.assertEqual(signed, [str(helper), str(app)])
            self.assertEqual(runner.commands[-1][:4], ["codesign", "--verify", "--deep", "--strict"])

    def test_the_share_extension_is_sandboxed_even_in_ad_hoc_builds(self):
        # macOS only loads a sandboxed extension, signed or not.
        for identity, hardened in ((mac_sign.AD_HOC, False), (IDENTITY, True)):
            command = mac_sign.codesign_command(identity, Path("PlugIns/PawketShare.appex"), hardened)
            entitlements = Path(command[command.index("--entitlements") + 1])
            self.assertIn("com.apple.security.app-sandbox", entitlements.read_text())

    def test_signs_the_share_extension_after_its_code_and_before_the_app(self):
        with tempfile.TemporaryDirectory() as directory:
            app = Path(directory) / "Pawket.app"
            extension = app / "Contents/PlugIns/PawketShare.appex"
            binary = extension / "Contents/MacOS/PawketShare"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"\xcf\xfa\xed\xfe" + b"\0" * 28)
            runner = Recorder()
            mac_sign.sign_app(app, None, runner)
            signed = [command[-1] for command in runner.commands if command[1] == "--force"]
            self.assertEqual(signed, [str(binary), str(extension), str(app)])

    def test_notarize_returns_the_submission_id_when_accepted(self):
        runner = Recorder([json.dumps({"id": "abc", "status": "Accepted"})])
        self.assertEqual(mac_sign.notarize(Path("Pawket.zip"), mac_sign.from_env(MAC_ENV), runner), "abc")

    def test_notarize_raises_with_apples_log_when_rejected(self):
        runner = Recorder([json.dumps({"id": "abc", "status": "Invalid"}), "The binary is not signed."])
        with self.assertRaisesRegex(mac_sign.SigningError, "Invalid[\\s\\S]*not signed"):
            mac_sign.notarize(Path("Pawket.zip"), mac_sign.from_env(MAC_ENV), runner)
        self.assertEqual(runner.commands[-1][:4], ["xcrun", "notarytool", "log", "abc"])

    def test_notary_key_file_is_gone_after_submission(self):
        runner = Recorder([json.dumps({"id": "abc", "status": "Accepted"})])
        mac_sign.notarize(Path("Pawket.zip"), mac_sign.from_env(MAC_ENV), runner)
        key = Path(runner.commands[0][runner.commands[0].index("--key") + 1])
        self.assertFalse(key.exists())


class KeychainTests(unittest.TestCase):
    def test_never_imports_into_a_keychain_outside_ci(self):
        env = {"PAWKET_MAC_CERT_P12": base64.b64encode(b"p12").decode()}
        runner = Recorder()
        with self.assertRaisesRegex(mac_sign.SigningError, "CI runner"):
            mac_sign.setup_keychain(env, runner)
        self.assertEqual(runner.commands, [])

    def test_does_nothing_without_a_certificate(self):
        self.assertIsNone(mac_sign.setup_keychain({"CI": "true"}, Recorder()))

    def test_requires_a_certificate_for_tag_builds(self):
        with self.assertRaisesRegex(mac_sign.SigningError, "PAWKET_MAC_CERT_P12"):
            mac_sign.setup_keychain({"PAWKET_REQUIRE_SIGNING": "1"}, Recorder())

    def test_imports_into_a_throwaway_keychain_on_ci(self):
        with tempfile.TemporaryDirectory() as directory:
            env = {"CI": "true", "RUNNER_TEMP": directory, "PAWKET_MAC_CERT_PASSWORD": "pw",
                   "PAWKET_MAC_CERT_P12": base64.b64encode(b"p12").decode()}
            runner = Recorder(['    "/Users/runner/Library/Keychains/login.keychain-db"'])
            keychain = mac_sign.setup_keychain(env, runner)
            self.assertEqual(keychain, Path(directory) / mac_sign.KEYCHAIN_NAME)
            self.assertEqual(runner.commands[-1][-2:],
                             [str(keychain), "/Users/runner/Library/Keychains/login.keychain-db"])


class WindowsConfigTests(unittest.TestCase):
    def test_returns_none_for_an_unsigned_build_when_nothing_is_set(self):
        self.assertIsNone(windows_sign.from_env({}))

    def test_refuses_an_unsigned_tag_build(self):
        with self.assertRaisesRegex(windows_sign.SigningError, "AZURE_TENANT_ID"):
            windows_sign.from_env({"PAWKET_REQUIRE_SIGNING": "1"})

    def test_names_whatever_is_missing(self):
        env = {**WINDOWS_ENV, "AZURE_CLIENT_SECRET": ""}
        with self.assertRaisesRegex(windows_sign.SigningError, "AZURE_CLIENT_SECRET"):
            windows_sign.from_env(env)

    def test_refuses_an_endpoint_that_is_not_artifact_signing(self):
        env = {**WINDOWS_ENV, "PAWKET_SIGNING_ENDPOINT": "https://attacker.example/sign"}
        with self.assertRaisesRegex(windows_sign.SigningError, "codesigning.azure.net"):
            windows_sign.from_env(env)


class WindowsCommandTests(unittest.TestCase):
    def test_signs_all_files_in_one_call_then_verifies_them(self):
        with tempfile.TemporaryDirectory() as directory:
            files = [Path(directory) / name for name in ("pawket.exe", "Pawket-Setup.exe")]
            for path in files:
                path.write_bytes(b"MZ")
            runner, captured = Recorder(), {}

            def remember_metadata(command, **kwargs):
                if command[1] == "sign":
                    captured.update(json.loads(Path(command[command.index("/dmdf") + 1]).read_text()))
                return runner(command, **kwargs)

            env = {"PAWKET_SIGNTOOL": r"C:\kits\signtool.exe"}
            windows_sign.sign_files(files, windows_sign.from_env(WINDOWS_ENV), env,
                                    remember_metadata, dlib=Path("dlib.dll"))
            sign_command, verify_command = runner.commands
            self.assertEqual(sign_command[-2:], [str(path) for path in files])
            self.assertIn("http://timestamp.acs.microsoft.com", sign_command)
            self.assertEqual(verify_command[1:4], ["verify", "/pa", "/all"])
            self.assertEqual(captured["CodeSigningAccountName"], "pawket")

    def test_refuses_to_sign_a_missing_file(self):
        with self.assertRaisesRegex(windows_sign.SigningError, "Nothing to sign"):
            windows_sign.sign_files([Path("absent.exe")], windows_sign.from_env(WINDOWS_ENV),
                                    {}, Recorder(), dlib=Path("dlib.dll"))

    def test_rejects_a_client_package_with_the_wrong_checksum(self):
        with tempfile.TemporaryDirectory() as directory:
            cache = Path(directory)
            with self.assertRaisesRegex(windows_sign.SigningError, "Checksum mismatch"):
                windows_sign.client_dlib(cache, fetch=lambda url: b"tampered")
            self.assertFalse((cache / "artifact-signing-client.nupkg").exists())

    def test_unpacks_the_pinned_client_package(self):
        package = io.BytesIO()
        with ZipFile(package, "w") as archive:
            archive.writestr(windows_sign.CLIENT_DLIB, b"dll")
        data = package.getvalue()
        original = windows_sign.CLIENT_SHA256
        windows_sign.CLIENT_SHA256 = hashlib.sha256(data).hexdigest()
        try:
            with tempfile.TemporaryDirectory() as directory:
                dlib = windows_sign.client_dlib(Path(directory), fetch=lambda url: data)
                self.assertEqual(dlib.read_bytes(), b"dll")
        finally:
            windows_sign.CLIENT_SHA256 = original


if __name__ == "__main__":
    unittest.main()
