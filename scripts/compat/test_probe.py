"""Offline tests for reporting a saved file ffprobe cannot read."""

import argparse
import shutil
import tempfile
import unittest
from pathlib import Path

from run import UnreadableFile, describe_unreadable, probe


class UnreadableFileTests(unittest.TestCase):
    def test_the_report_names_the_size_the_start_and_the_reason(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            saved = Path(directory) / "video.mp4"
            saved.write_bytes(b"<!DOCTYPE html><html>" + b"x" * 200)
            report = describe_unreadable(saved, b"Invalid data found when processing input\n")
        self.assertIn("221 bytes", report)
        self.assertIn("<!DOCTYPE html>", report)
        self.assertIn("Invalid data found", report)

    def test_an_empty_file_says_so(self) -> None:
        with tempfile.TemporaryDirectory() as directory:
            saved = Path(directory) / "video.mp4"
            saved.write_bytes(b"")
            self.assertIn("(0 bytes, starts b'')", describe_unreadable(saved, b""))

    @unittest.skipUnless(shutil.which("ffprobe"), "needs ffprobe")
    def test_probe_raises_the_report_for_a_page_saved_as_video(self) -> None:
        args = argparse.Namespace(ffprobe="ffprobe", ffmpeg="", no_decode=True)
        with tempfile.TemporaryDirectory() as directory:
            saved = Path(directory) / "video.mp4"
            saved.write_bytes(b"<!DOCTYPE html><html><body>Sign in</body></html>")
            with self.assertRaises(UnreadableFile) as raised:
                probe(saved, args)
        self.assertIn("<!DOCTYPE html>", str(raised.exception))


if __name__ == "__main__":
    unittest.main()
