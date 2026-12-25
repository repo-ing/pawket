"""The Homebrew formula and Scoop manifest pin every release ZIP's checksum.

Run: python3 -m unittest discover -s scripts/release -p 'test_package_managers.py' -v
"""

import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import package_managers  # noqa: E402

ROOT = Path(__file__).resolve().parents[2]
NAMES = ["pawket-linux-arm64.zip", "pawket-linux-x64.zip", "pawket-macos-arm64.zip", "pawket-macos-x64.zip",
         "pawket-windows-x64.zip", "Pawket-Setup.exe"]


def fake_sums(names=NAMES):
    return {name: f"{index:064x}" for index, name in enumerate(names, 1)}


def as_text(sums):
    return "".join(f"{digest}  {name}\n" for name, digest in sums.items())


class PackageManagerTests(unittest.TestCase):
    def test_reads_sha256sum_output(self):
        sums = fake_sums()
        self.assertEqual(package_managers.parse_sums(as_text(sums)), sums)
        self.assertEqual(package_managers.parse_sums(f"{'a' * 64} *binary.zip\n"), {"binary.zip": "a" * 64})
        with self.assertRaises(ValueError):
            package_managers.parse_sums("not a checksum\n")

    def test_the_formula_pins_each_platform(self):
        sums = fake_sums()
        text = package_managers.formula("v1.2.3", sums)
        self.assertNotIn("version \"", text)  # Homebrew reads it from the URLs
        for name in NAMES[:4]:
            url = f"https://github.com/repo-ing/pawket/releases/download/v1.2.3/{name}"
            self.assertRegex(text, rf'url "{re.escape(url)}"\n\s+sha256 "{sums[name]}"')
        self.assertNotIn("Setup", text)
        self.assertIn('bin.install "pawket"', text)

    def test_macs_before_macos_15_get_their_own_zip(self):
        sums = fake_sums([*NAMES, "pawket-macos-arm64-older.zip"])
        text = package_managers.formula("v1.2.3", sums)
        for system, name in (("on_sequoia :or_newer", "pawket-macos-arm64.zip"),
                             ("on_sonoma :or_older", "pawket-macos-arm64-older.zip")):
            self.assertRegex(text, rf'{system} do\n\s+url "[^"]+/v1\.2\.3/{re.escape(name)}"\n\s+sha256 "{sums[name]}"')
        self.assertNotIn("on_sequoia", package_managers.formula("v1.2.3", fake_sums()))

    def test_platforms_without_a_zip_are_left_out(self):
        text = package_managers.formula("v1.2.3", fake_sums(NAMES[1:]))
        self.assertNotIn("linux-arm64", text)
        self.assertEqual(text.count("on_arm do"), 1)

    def test_the_scoop_manifest_pins_the_windows_zip(self):
        sums = fake_sums()
        manifest = json.loads(package_managers.scoop("v1.2.3", sums))
        self.assertEqual(manifest["version"], "1.2.3")
        build = manifest["architecture"]["64bit"]
        self.assertEqual(build["url"], "https://github.com/repo-ing/pawket/releases/download/v1.2.3/pawket-windows-x64.zip")
        self.assertEqual(build["hash"], sums["pawket-windows-x64.zip"])
        self.assertEqual(manifest["bin"], "pawket.exe")
        self.assertIn("$version", manifest["autoupdate"]["architecture"]["64bit"]["url"])

    def test_writes_both_files_from_a_sums_file(self):
        with tempfile.TemporaryDirectory() as folder:
            sums = Path(folder) / "SHA256SUMS"
            sums.write_text(as_text(fake_sums()), encoding="utf-8")
            subprocess.run([sys.executable, str(ROOT / "scripts/release/package_managers.py"), "v1.2.3",
                            "--sums", str(sums), "--output", folder], check=True, capture_output=True)
            self.assertIn("class Pawket < Formula", (Path(folder) / "pawket.rb").read_text(encoding="utf-8"))
            self.assertEqual(json.loads((Path(folder) / "pawket.json").read_text(encoding="utf-8"))["version"],
                             "1.2.3")

    def test_the_committed_copies_match_the_renderer(self):
        manifest = json.loads((ROOT / "scoop/pawket.json").read_text(encoding="utf-8"))
        tag = f"v{manifest['version']}"
        windows = manifest["architecture"]["64bit"]["hash"]
        formula = (ROOT / "Formula/pawket.rb").read_text(encoding="utf-8")
        sums = dict(re.findall(r'url "[^"]+/([^/"]+)"\n\s+sha256 "([0-9a-f]{64})"', formula))
        sums["pawket-windows-x64.zip"] = windows
        self.assertEqual(package_managers.formula(tag, sums), formula)
        self.assertEqual(package_managers.scoop(tag, sums), (ROOT / "scoop/pawket.json").read_text(encoding="utf-8"))


if __name__ == "__main__":
    unittest.main()
