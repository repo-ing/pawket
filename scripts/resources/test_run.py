import os
from pathlib import Path
import subprocess
import tempfile
import time
import unittest

import run


@unittest.skipUnless(Path("/usr/bin/time").exists(), "needs /usr/bin/time")
class TimedTests(unittest.TestCase):
    def test_a_run_that_times_out_leaves_nothing_running(self):
        with tempfile.TemporaryDirectory() as work:
            started = Path(work) / "child.pid"
            script = f"sleep 30 & echo $! > {started}; sleep 30"
            saved = run.RUN_TIMEOUT_S
            run.RUN_TIMEOUT_S = 1
            try:
                with self.assertRaises(subprocess.TimeoutExpired):
                    run.timed(["sh", "-c", script], Path(work))
            finally:
                run.RUN_TIMEOUT_S = saved
            child = int(started.read_text())
            time.sleep(0.2)
            with self.assertRaises(ProcessLookupError):
                os.kill(child, 0)

    def test_reports_exit_code_and_what_was_printed(self):
        with tempfile.TemporaryDirectory() as work:
            usage, code, printed = run.timed(["sh", "-c", "printf hello; exit 3"], Path(work))
        self.assertEqual((code, printed), (3, 5))
        self.assertGreater(usage.peak_rss_bytes, 0)


class CommandTests(unittest.TestCase):
    def test_pawket_alone_runs_without_ytdlp(self):
        tools = run.Tools("/p", "/y", "/f")
        folder = Path("/out")
        self.assertIn("--yt-dlp", tools.command("pawket", "look-up", "direct-mp3", folder))
        alone = tools.command("pawket-alone", "save", "direct-mp3", folder)
        self.assertNotIn("--yt-dlp", alone)
        self.assertEqual(alone[-4:], ["get", run.LINKS["direct-mp3"], "-o", "/out"])
        self.assertEqual(tools.command("yt-dlp", "startup", None, folder), ["/y", "--version"])
        kept = run.Tools("/p", "/y", "/f", "/state").command("pawket", "look-up", "direct-mp3", folder)
        self.assertEqual(kept[kept.index("--yt-dlp-dir") + 1], "/state")

    def test_both_tools_save_the_same_youtube_format(self):
        tools = run.Tools("/p", "/y", "/f")
        youtube = tools.command("yt-dlp", "save", "youtube", Path("/out"))
        self.assertEqual(youtube[youtube.index("-f") + 1], "bv*+ba/b")
        self.assertEqual(youtube[youtube.index("-S") + 1], "res,vcodec:h264,acodec:aac")
        self.assertEqual(youtube[youtube.index("--merge-output-format") + 1], "mp4")
        # Links with one file need no choice, so yt-dlp keeps its defaults.
        self.assertNotIn("-f", tools.command("yt-dlp", "save", "x-video", Path("/out")))

    def test_a_folder_build_counts_its_whole_folder(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "yt-dlp_macos").write_bytes(b"\0" * 100)
            (root / "_internal").mkdir()
            (root / "_internal" / "python.so").write_bytes(b"\0" * 900)
            self.assertEqual(run.program_size(root / "yt-dlp_macos"), (1000, "standalone folder build"))
            alone = root / "single"
            alone.mkdir()
            (alone / "yt-dlp").write_bytes(b"\0" * 50)
            self.assertEqual(run.program_size(alone / "yt-dlp"), (50, "standalone program"))

    def test_every_tool_goes_first_equally(self):
        self.assertEqual(run.tools_for("direct-mp3"), ["pawket", "yt-dlp", "pawket-alone"])
        self.assertEqual(run.tools_for("youtube"), ["pawket", "yt-dlp"])


if __name__ == "__main__":
    unittest.main()
