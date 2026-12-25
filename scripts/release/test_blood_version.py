"""Pawket in Blood says the same version as the Rust program, everywhere it says one.

Run: python3 -m unittest discover -s scripts/release -p 'test_blood_version.py' -v
"""

from pathlib import Path
import re
import tomllib
import unittest

ROOT = Path(__file__).resolve().parents[2]
# Each place that names it, as the text around the version.
PLACES = [
    ("cli.blood", r'version: "pawket ([^"]+)"'),
    ("main.blood", r'"pawket", "pawket ([^"]+)"'),
    ("mcp.blood", r'\\"version\\":\\"([^"\\]+)'),
    ("net.blood", r'"Pawket/(\S+) '),
    ("server.blood", r'SERVER_VERSION: str = "([^"]+)"'),
    ("ytdlp_update.blood", r'"pawket/([^"]+)"'),
]


class BloodVersionTests(unittest.TestCase):
    def test_blood_and_rust_name_one_version(self):
        version = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))["workspace"]["package"]["version"]
        for name, pattern in PLACES:
            with self.subTest(file=name):
                self.assertEqual(re.findall(pattern, (ROOT / "blood" / name).read_text(encoding="utf-8")), [version])


if __name__ == "__main__":
    unittest.main()
