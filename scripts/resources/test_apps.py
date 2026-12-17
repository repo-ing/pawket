import plistlib
import tempfile
import unittest
from pathlib import Path

import apps


class BundleTests(unittest.TestCase):
    INFO = {"CFBundleName": "Downloader", "CFBundleShortVersionString": "4.2",
            "CFBundleIdentifier": "com.example.app"}

    def test_reads_name_version_and_size_without_following_links(self):
        with tempfile.TemporaryDirectory() as work:
            # Named as in Applications: some apps' own names leave out the maker.
            app = Path(work) / "Maker Downloader.app"
            (app / "Contents/MacOS").mkdir(parents=True)
            (app / "Contents/Info.plist").write_bytes(plistlib.dumps(self.INFO))
            (app / "Contents/MacOS/Example").write_bytes(b"x" * 1000)
            (app / "Contents/link").symlink_to("/usr/bin")
            bundle = apps.Bundle.read(app)
        self.assertEqual((bundle.name, bundle.version, bundle.identifier),
                         ("Maker Downloader", "4.2", "com.example.app"))
        info_size = len(plistlib.dumps(self.INFO))
        self.assertEqual(bundle.size_bytes, 1000 + info_size + len("/usr/bin"))


class RowTests(unittest.TestCase):
    def test_a_row_per_app_with_what_it_keeps_running(self):
        row = apps.row({"name": "Example", "version": "4.2", "size_bytes": 300 * 1024 * 1024,
                        "idle": {"rss_bytes": 200 * 1024 * 1024, "processes": 4,
                                 "largest_rss_bytes": 120 * 1024 * 1024, "cpu_s": 0.25,
                                 "seconds": 30.0, "energy_impact": 1.25}})
        self.assertEqual(row, "| Example 4.2 | 300.0 MiB | 200.0 MiB in 4 | 120.0 MiB | 250 ms | 1.2 |")

    def test_a_failed_measurement_says_why(self):
        row = apps.row({"name": "Example", "version": "4.2", "size_bytes": 1024 * 1024,
                        "idle": {"error": "nothing to watch: the program isn't running"}})
        self.assertEqual(row, "| Example 4.2 | 1.0 MiB | not measured: nothing to watch: "
                              "the program isn't running | – | – | – |")


if __name__ == "__main__":
    unittest.main()
