import unittest

import report

MEDIAN = {"wall_s": 0.28, "cpu_s": 0.19, "peak_rss_bytes": 62 * 1024 * 1024}
RESULTS = {
    "measured": "2026-12-17",
    "network": "home broadband",
    "runs": 4,
    "tools": {
        "pawket": {"version": "0.3.6", "binary_bytes": 9 * 1024 * 1024},
        "yt-dlp": {"version": "2026.12.12", "binary_bytes": 10 * 1024 * 1024, "kind": "standalone program"},
        "host": {"system": "Darwin", "machine": "arm64", "release": "25.5.0"},
    },
    "jobs": {
        "startup": {"pawket": {"failures": [], "median": {**MEDIAN, "wall_s": 0.0}},
                    "yt-dlp": {"failures": [], "median": MEDIAN}},
        "look-up:direct-mp3": {
            "pawket": {"failures": [], "median": MEDIAN, "output_bytes": 2048},
            "yt-dlp": {"failures": ["timed out"], "median": MEDIAN, "output_bytes": 8192},
            "pawket-alone": {"failures": [], "median": {**MEDIAN, "peak_rss_bytes": 15 * 1024 * 1024}},
        },
        "save:direct-mp3": {
            "pawket": {"failures": [], "median": MEDIAN, "output_bytes": 8_000_000},
            "yt-dlp": {"failures": [], "median": MEDIAN, "output_bytes": 8_000_100},
        },
    },
    "idle": {"ready_s": 0.21, "rss_bytes": 5 * 1024 * 1024, "cpu_s": 0.01, "seconds": 30.0,
             "energy_impact": 0.0},
}


class ReportTests(unittest.TestCase):
    def setUp(self):
        self.text = report.table(RESULTS)

    def test_names_the_versions_without_repeating_the_program_name(self):
        self.assertIn("Pawket 0.3.6 and yt-dlp 2026.12.12 on Darwin arm64, home broadband, 2026-12-17.", self.text)
        self.assertIn("after one warm-up round", self.text)

    def test_shows_what_each_job_produced(self):
        self.assertIn("| look-up:direct-mp3 | Answer printed | 2 KiB | 8 KiB | – |", self.text)
        self.assertIn("| save:direct-mp3 | Saved | 7.6 MiB | 7.6 MiB | same size |", self.text)
        self.assertIn("| startup | Time | under 10 ms | 280 ms | too little to measure |", self.text)

    def test_shows_pawket_without_ytdlp_separately(self):
        self.assertIn("| look-up:direct-mp3 | 280 ms | 190 ms | 15.0 MiB |", self.text)

    def test_idle_counts_what_the_server_keeps_running(self):
        idle = {**RESULTS["idle"], "processes": 2, "rss_bytes": 45 * 1024 * 1024,
                "largest_rss_bytes": 40 * 1024 * 1024}
        self.assertIn("45.0 MiB resident across 2 processes (the largest 40.0 MiB)",
                      report.idle_line(idle))

    def test_idle_and_failures(self):
        self.assertIn("Idle server, one run: ready to serve 210 ms after launch, 5.0 MiB resident, "
                      "10 ms of CPU over 30 s, energy impact 0.0.", self.text)
        self.assertIn("Failures, left out of the medians: look-up:direct-mp3 yt-dlp: timed out.", self.text)
        broken = {**RESULTS, "idle": {"error": "pawket serve stopped before it was ready"}}
        self.assertIn("Idle server: not measured (pawket serve stopped before it was ready).",
                      report.table(broken))


if __name__ == "__main__":
    unittest.main()
