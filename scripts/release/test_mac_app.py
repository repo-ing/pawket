"""Checks for the Mac app's link handling and Info.plist."""
import importlib.util
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import unittest

HERE = Path(__file__).resolve().parent
APP = HERE / "mac-app"
sys.path.insert(0, str(HERE))


def load_build():
    spec = importlib.util.spec_from_file_location("mac_app_build", APP / "build.py")
    assert spec is not None and spec.loader is not None, "mac-app/build.py is missing"
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class InfoPlistTests(unittest.TestCase):
    def setUp(self):
        self.info = plistlib.loads(plistlib.dumps(load_build().info_plist("9.9.9")))

    def test_offers_save_with_pawket_in_the_services_menu(self):
        [service] = self.info["NSServices"]
        self.assertEqual(service["NSMenuItem"]["default"], "Save with Pawket")
        # The launcher's @objc saveLink(_:userData:error:) answers this.
        self.assertEqual(service["NSMessage"], "saveLink")
        self.assertIn("public.url", service["NSSendTypes"])
        self.assertIn("public.utf8-plain-text", service["NSSendTypes"])
        self.assertIn("func saveLink(_ board: NSPasteboard, userData: String?, error:",
                      (APP / "main.swift").read_text())

    def test_opens_pawket_links(self):
        [kind] = self.info["CFBundleURLTypes"]
        self.assertEqual(kind["CFBundleURLSchemes"], ["pawket"])
        self.assertEqual(self.info["CFBundleShortVersionString"], "9.9.9")


class ShareExtensionTests(unittest.TestCase):
    def test_is_a_share_extension_for_links_and_text(self):
        info = plistlib.loads(plistlib.dumps(load_build().share_info_plist("9.9.9")))
        self.assertEqual(info["CFBundlePackageType"], "XPC!")
        # An extension's ID must start with its app's.
        self.assertTrue(info["CFBundleIdentifier"].startswith("app.repoing.pawket.launcher."))
        extension = info["NSExtension"]
        self.assertEqual(extension["NSExtensionPointIdentifier"], "com.apple.share-services")
        self.assertIn("@objc(ShareViewController)", (APP / "Share.swift").read_text())
        self.assertEqual(extension["NSExtensionPrincipalClass"], "ShareViewController")
        rule = extension["NSExtensionAttributes"]["NSExtensionActivationRule"]
        self.assertEqual(rule["NSExtensionActivationSupportsWebURLWithMaxCount"], 1)
        self.assertTrue(rule["NSExtensionActivationSupportsText"])
        self.assertEqual(info["CFBundleShortVersionString"], "9.9.9")

    @unittest.skipUnless(sys.platform == "darwin", "the extension needs macOS's AppKit")
    def test_compiles_as_an_app_extension(self):
        with tempfile.TemporaryDirectory() as work:
            subprocess.run(["swiftc", "-typecheck", "-application-extension", APP / "Share.swift"],
                           check=True, capture_output=True, cwd=work)


@unittest.skipUnless(shutil.which("swiftc"), "needs the Swift compiler")
class SwiftLinkTests(unittest.TestCase):
    def test_link_rules(self):
        with tempfile.TemporaryDirectory() as work:
            program = Path(work) / "links-test"
            subprocess.run(["swiftc", "-parse-as-library", APP / "Links.swift", APP / "links_test.swift",
                            "-o", program], check=True, capture_output=True)
            result = subprocess.run([program], capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn("All link checks passed", result.stdout)

    @unittest.skipUnless(sys.platform == "darwin", "the launcher needs macOS's AppKit")
    def test_the_launcher_compiles_with_its_link_rules(self):
        with tempfile.TemporaryDirectory() as work:
            subprocess.run(["swiftc", "-typecheck", APP / "main.swift", APP / "Links.swift"],
                           check=True, capture_output=True, cwd=work)


if __name__ == "__main__":
    unittest.main()
