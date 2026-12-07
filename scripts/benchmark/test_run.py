"""Offline tests of benchmark accounting and interrupted/invalid runs."""

from contextlib import redirect_stderr, redirect_stdout
import io
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import run as benchmark


def result(case, tool, elapsed, status="ok", phase="measured", duration=10):
    return {"case_id": case, "repeat": 1, "tool": tool, "phase": phase,
            "elapsed_seconds": elapsed, "status": status, "duration_seconds": duration}


class AccountingTests(unittest.TestCase):
    def test_paired_speedups_and_ratio_of_medians_are_distinct(self):
        rows = []
        for case, p, y in [("a", 1, 2), ("b", 3, 4), ("c", 10, 100)]:
            rows.extend([result(case, "pawket", p), result(case, "yt_dlp", y)])
        summary = benchmark.summarize(rows, 3)
        self.assertEqual(summary["median_paired_speedup_yt_dlp_over_pawket"], 2)
        self.assertAlmostEqual(summary["ratio_of_matched_medians_yt_dlp_over_pawket"], 4 / 3)
        self.assertEqual(summary["matched_pairs"], 3)

    def test_failures_warmups_and_missing_pairs_cannot_inflate_success(self):
        rows = [result("a", "pawket", 1), result("a", "yt_dlp", 2),
                result("b", "pawket", 0.1, "cancelled"), result("b", "yt_dlp", 3),
                result("c", "pawket", 0.1, "interrupted"),
                result("w", "pawket", 99, phase="warmup")]
        summary = benchmark.summarize(rows, 4)
        self.assertEqual(summary["tools"]["pawket"]["successes"], 1)
        self.assertEqual(summary["tools"]["pawket"]["attempts"], 3)
        self.assertEqual(summary["tools"]["pawket"]["outcomes"],
                         {"ok": 1, "cancelled": 1, "interrupted": 1})
        self.assertEqual(summary["observed_pair_outcomes"],
                         {"matched": 1, "not_both_successful": 1, "incomplete": 1})
        self.assertEqual(summary["unstarted_pairs"], 1)
        self.assertEqual(summary["warmup_attempts_recorded"], 1)

    def test_truncated_audio_is_not_a_paired_speed_win(self):
        rows = [result("a", "pawket", 1, duration=2), result("a", "yt_dlp", 20, duration=100)]
        summary = benchmark.summarize(rows, 1)
        self.assertEqual(summary["observed_pair_outcomes"], {"duration_mismatch": 1})
        self.assertIsNone(summary["median_paired_speedup_yt_dlp_over_pawket"])

    def test_schedule_preserves_adjacent_pairs_and_reproducible_randomization(self):
        cases = [{"case_id": str(i)} for i in range(5)]
        plan = benchmark.schedule(cases, 3, 1, 42)
        self.assertEqual(plan, benchmark.schedule(cases, 3, 1, 42))
        self.assertNotEqual(plan, benchmark.schedule(cases, 3, 1, 43))
        self.assertEqual(len(plan), 40)
        for a, b in zip(plan[::2], plan[1::2]):
            self.assertEqual((a["phase"], a["repeat"], a["case_id"]),
                             (b["phase"], b["repeat"], b["case_id"]))
            self.assertEqual({a["tool"], b["tool"]}, {"pawket", "yt_dlp"})


class InputTests(unittest.TestCase):
    def test_rejects_invalid_repeat_counts_and_nonfinite_timeouts(self):
        for flag, value in [("--repeats", "0"), ("--warmup-rounds", "-1"),
                            ("--timeout", "nan"), ("--timeout", "inf"), ("--poll-interval", "0")]:
            with self.subTest(flag=flag, value=value), redirect_stderr(io.StringIO()):
                with self.assertRaises(SystemExit):
                    benchmark.parse_args(["--output", "unused", flag, value])

    def test_manifest_rejects_duplicate_ids_and_bad_durations(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "cases.csv"
            for rows in ["a,https://example.org/a,1\na,https://example.org/b,1\n",
                         "a,https://example.org/a,nan\n"]:
                path.write_text("id,url,duration_seconds\n" + rows)
                with self.assertRaises(ValueError):
                    benchmark.load_cases(path)

    def test_dry_run_needs_no_executables_and_creates_no_files(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "must-not-exist"
            stdout = io.StringIO()
            with patch.object(benchmark, "identify") as identify, redirect_stdout(stdout):
                code = benchmark.main(["--output", str(target), "--pawket", "missing", "--dry-run"])
            self.assertEqual(code, 0)
            identify.assert_not_called()
            self.assertFalse(target.exists())
            self.assertFalse(json.loads(stdout.getvalue())["presets"]["equivalent_source_or_audio_quality"])

    def test_windows_live_run_is_rejected_before_starting_tools(self):
        with tempfile.TemporaryDirectory() as directory:
            target = Path(directory) / "must-not-exist"
            with patch.object(benchmark.sys, "platform", "win32"), patch.object(benchmark, "identify") as identify:
                with self.assertRaisesRegex(ValueError, "Linux and macOS"):
                    benchmark.main(["--output", str(target)])
            identify.assert_not_called()
            self.assertFalse(target.exists())


class JobTests(unittest.TestCase):
    def test_rejected_submission_is_counted_without_aborting_other_cases(self):
        def reject(*args, **kwargs):
            raise benchmark.ApiError("HTTP 422: unsupported source")
        app = SimpleNamespace(args=SimpleNamespace(timeout=1), api=reject)
        row = {"url": "https://example.org/a"}
        with self.assertRaises(benchmark.ApiError):
            benchmark.measure_pawket(app, row, Path("unused"))
        self.assertFalse(row.get("stop_benchmark", False))

    def test_cancelled_and_interrupted_are_terminal_not_successful(self):
        for status in ("failed", "cancelled", "interrupted"):
            app = SimpleNamespace(args=SimpleNamespace(timeout=1),
                                  api=lambda *a, **k: {"id": "job", "jobs": [{"id": "job", "status": status}]})
            row = {"url": "https://example.org/a"}
            self.assertIsNone(benchmark.measure_pawket(app, row, Path("unused")))
            self.assertEqual(row["status"], status)

    def test_timeout_stops_benchmark_if_cancellation_cannot_be_confirmed(self):
        args = SimpleNamespace(timeout=1e-9, poll_interval=0.01)
        app = SimpleNamespace(args=args, cancel=lambda _: False,
                              api=lambda *a, **k: {"id": "job", "jobs": [{"id": "job", "status": "running"}]})
        row = {"url": "https://example.org/a"}
        with self.assertRaises(TimeoutError):
            benchmark.measure_pawket(app, row, Path("unused"))
        self.assertTrue(row["stop_benchmark"])
        self.assertGreaterEqual(row["elapsed_seconds"], 0)

    def test_timeout_stops_even_after_an_acknowledged_cancellation(self):
        args = SimpleNamespace(timeout=1e-9, poll_interval=0.01)
        cancelled = []
        def cancel(job_id):
            cancelled.append(job_id)
            return True  # A terminal row/HTTP 200 cannot prove the machine is idle.
        app = SimpleNamespace(args=args, cancel=cancel,
                              api=lambda *a, **k: {"id": "job", "jobs": [{"id": "job", "status": "running"}]})
        specification = dict(result("a", "pawket", 0), run_id=1, url="https://example.org/a")
        with tempfile.TemporaryDirectory() as directory:
            row = benchmark.attempt(args, app, specification, Path(directory))
        self.assertEqual(cancelled, ["job"])
        self.assertEqual(row["status"], "timeout")
        self.assertTrue(row["stop_benchmark"])
        summary = benchmark.summarize([row], 2)
        self.assertEqual(summary["tools"]["pawket"]["outcomes"], {"timeout": 1})
        self.assertEqual(summary["observed_pair_outcomes"], {"incomplete": 1})
        self.assertEqual(summary["unstarted_pairs"], 1)

    def test_lost_poll_acknowledgement_cancels_and_stops(self):
        args = SimpleNamespace(timeout=1, poll_interval=0.001)
        cancelled = []
        def api(path, *unused, **kwargs):
            if unused:  # Submission was acknowledged; the next poll was not.
                return {"id": "job", "jobs": [{"id": "job", "status": "running"}]}
            raise OSError("connection lost")
        app = SimpleNamespace(args=args, api=api, cancel=lambda job_id: cancelled.append(job_id) or True)
        row = {"url": "https://example.org/a"}
        with self.assertRaises(OSError):
            benchmark.measure_pawket(app, row, Path("unused"))
        self.assertEqual(cancelled, ["job"])
        self.assertTrue(row["stop_benchmark"])

    def test_lost_submission_acknowledgement_stops_without_guessing_job_id(self):
        def no_ack(*args, **kwargs):
            raise TimeoutError("submission acknowledgement lost")
        app = SimpleNamespace(args=SimpleNamespace(timeout=1), api=no_ack)
        row = {"url": "https://example.org/a"}
        with self.assertRaises(TimeoutError):
            benchmark.measure_pawket(app, row, Path("unused"))
        self.assertTrue(row["stop_benchmark"])

    def test_probe_rejects_wrong_codec_and_duration(self):
        args = SimpleNamespace(ffprobe="ffprobe", timeout=1, full_decode=False)
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "file.mp3"
            path.write_bytes(b"placeholder")
            for codec, duration, expected in [("aac", "10", 10), ("mp3", "2", 100), ("mp3", "nan", None)]:
                probe = {"streams": [{"codec_name": codec, "duration": duration, "bit_rate": "128000"}]}
                with patch.object(benchmark.subprocess, "check_output", return_value=json.dumps(probe).encode()):
                    with self.assertRaises(ValueError):
                        benchmark.validate_output(path, args, expected)


if __name__ == "__main__":
    unittest.main()
