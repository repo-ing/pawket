"""Offline tests for the compatibility matrix. No processes, no network."""

from __future__ import annotations

import copy
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

import checks
import run
from pawket_app import ApiError

HERE = Path(__file__).resolve().parent

VIDEO_CASE = {
    "id": "clip", "provider": "Example", "situation": "Video with sound",
    "url": "https://media.example.org/clip",
    "expect": {"route": ["x"], "kinds": ["video"], "min_formats": 2},
    "save": {"pick": "smallest", "streams": ["video", "audio"], "seconds": [9, 11]},
}
ERROR_CASE = {
    "id": "gone", "provider": "Example", "situation": "Deleted post",
    "url": "https://media.example.org/gone",
    "expect": {"error": ["source_unavailable"], "message": "doesn.t exist"},
}
INFO = {"provider": "x", "formats": [
    {"id": "big", "kind": "video", "height": 1080, "size_bytes": 9_000_000, "has_audio": True},
    {"id": "small", "kind": "video", "height": 270, "size_bytes": 200_000, "has_audio": True},
    {"id": "silent", "kind": "video", "height": 144, "size_bytes": 50_000, "has_audio": False},
    {"id": "mp3", "kind": "audio", "conversion": "mp3"},
]}
PROBE = {"format": {"duration": "9.3"}, "streams": [
    {"codec_type": "video", "codec_name": "h264", "width": 480, "height": 270},
    {"codec_type": "audio", "codec_name": "aac"},
]}


def document(*cases):
    return {"cases": [copy.deepcopy(case) for case in cases]}


class CaseFileTest(unittest.TestCase):
    def test_shipped_case_file_is_valid(self):
        cases = checks.validate_cases(json.loads((HERE / "cases.json").read_text(encoding="utf-8")))
        self.assertGreaterEqual(len(cases), 20)
        self.assertGreaterEqual(len({case["provider"] for case in cases}), 8)

    def test_rejects_duplicates_plain_http_and_saving_an_expected_error(self):
        for broken, reason in [
            (document(VIDEO_CASE, VIDEO_CASE), "unique"),
            (document(dict(VIDEO_CASE, url="http://media.example.org/a")), "https"),
            (document(dict(ERROR_CASE, save={"pick": "first", "streams": ["video"]})), "cannot save"),
            (document(dict(VIDEO_CASE, requires=["vlc"])), "requirement"),
            (document(dict(VIDEO_CASE, save={"pick": "best", "streams": ["video"]})), "save.pick"),
            (document(dict(VIDEO_CASE, save={"pick": "first", "error": ["x"], "streams": ["video"]})),
             "pick, error codes and message"),
            (document(dict(ERROR_CASE, expect={"error": ["source_unavailable"]})), "needs \"message\""),
            (document(dict(VIDEO_CASE, save={"pick": "first", "streams": ["audio"]})), "seconds is required"),
        ]:
            with self.subTest(reason), self.assertRaisesRegex(ValueError, reason):
                checks.validate_cases(broken)


class InspectionTest(unittest.TestCase):
    def test_a_matching_inspection_has_no_problems(self):
        self.assertEqual(checks.check_inspection(VIDEO_CASE, INFO), [])

    def test_reports_wrong_route_missing_kinds_and_too_few_qualities(self):
        case = dict(VIDEO_CASE, expect={"route": ["ytdlp"], "kinds": ["image"], "min_heights": 4})
        problems = checks.check_inspection(case, INFO)
        self.assertEqual(len(problems), 3, problems)

    def test_has_audio_must_hold_for_every_original_video(self):
        case = dict(VIDEO_CASE, expect={"has_audio": False})
        self.assertIn("has_audio should be false on every video", checks.check_inspection(case, INFO))

    def test_success_where_an_error_was_expected_fails(self):
        self.assertIn("expected source_unavailable", checks.check_inspection(ERROR_CASE, INFO)[0])

    def test_errors_are_pass_blocked_or_fail(self):
        rule = ERROR_CASE["expect"]
        self.assertEqual(checks.check_error(rule, "source_unavailable", "It doesn't exist")[0], "pass")
        self.assertEqual(checks.check_error(None, "rate_limited", "slow down")[0], "blocked")
        self.assertEqual(checks.check_error(None, "source_unavailable",
                                            "Sign in to confirm you're not a bot")[0], "blocked")
        self.assertEqual(checks.check_error(None, "unsupported_source", "no files")[0], "fail")

    def test_the_right_code_with_the_wrong_message_fails(self):
        # A deleted video must not pass a row about DRM just because the code matches.
        status, problems = checks.check_error({"error": ["source_unavailable"], "message": "DRM"},
                                              "source_unavailable", "This video was deleted")
        self.assertEqual(status, "fail")
        self.assertIn("does not match /DRM/", problems[0])

    def test_a_plain_403_is_a_failure_not_a_block(self):
        self.assertEqual(checks.check_error(None, "http_error", "HTTP Error 403: Forbidden")[0], "fail")

    def test_conversions_do_not_count_as_kinds_the_source_has(self):
        video_only = {"formats": [{"id": "v", "kind": "video"}, {"id": "m", "kind": "audio", "conversion": "mp3"}]}
        case = dict(VIDEO_CASE, expect={"kinds": ["audio"]})
        self.assertEqual(checks.check_inspection(case, video_only), ["no audio format"])


class FormatChoiceTest(unittest.TestCase):
    def test_smallest_prefers_video_with_sound_and_skips_conversions(self):
        self.assertEqual(checks.choose_format(INFO, "smallest"), "small")

    def test_first_and_shortcuts(self):
        self.assertEqual(checks.choose_format(INFO, "first"), "big")
        self.assertEqual(checks.choose_format({"formats": []}, "quick-mp3"), "quick-mp3")
        with self.assertRaises(ValueError):
            checks.choose_format({"formats": []}, "first")

    def test_unknown_sizes_sort_after_known_ones(self):
        info = {"formats": [{"id": "unknown", "kind": "video", "height": 144},
                            {"id": "known", "kind": "video", "height": 720, "size_bytes": 10}]}
        self.assertEqual(checks.choose_format(info, "smallest"), "known")


class SavedFileTest(unittest.TestCase):
    def test_a_matching_file_has_no_problems(self):
        self.assertEqual(checks.check_saved(VIDEO_CASE["save"], PROBE), [])

    def test_a_silent_file_does_not_pass_as_video_with_sound(self):
        silent = {"format": {"duration": "9.3"}, "streams": PROBE["streams"][:1]}
        self.assertIn("file has video, expected audio+video", checks.check_saved(VIDEO_CASE["save"], silent))

    def test_length_and_codec_are_checked(self):
        problems = checks.check_saved({"streams": ["video", "audio"], "seconds": [20, 30], "codec": "mp3"}, PROBE)
        self.assertEqual(len(problems), 2, problems)

    def test_photos_are_images_and_cover_art_is_ignored(self):
        photo = {"streams": [{"codec_type": "video", "codec_name": "mjpeg"}]}
        self.assertEqual(checks.stream_kinds(photo), ["image"])
        song = {"streams": [{"codec_type": "audio", "codec_name": "mp3"},
                            {"codec_type": "video", "codec_name": "mjpeg", "disposition": {"attached_pic": 1}}]}
        self.assertEqual(checks.stream_kinds(song), ["audio"])

    def test_describes_the_file(self):
        self.assertEqual(checks.describe_file(PROBE, 206_300), "h264 480×270 + aac, 9.3 s, 206.3 KB")


class ReportTest(unittest.TestCase):
    METADATA = {"date": "2026-12-17", "platform": "macOS 26.5.1 arm64", "network": "home",
                "executables": {"pawket": {"version": "pawket 0.3.6"}}}

    def test_versions_and_plurals_read_cleanly(self):
        self.assertEqual(checks.short_version("ffmpeg version 9.0.2 Copyright (c) 2000-2026"), "9.0.2")
        self.assertEqual(checks.short_version("pawket 0.3.6"), "0.3.6")
        self.assertEqual(checks.short_version("2026.12.12"), "2026.12.12")
        self.assertEqual((checks.plural(1, "format"), checks.plural(3, "format")), ("1 format", "3 formats"))

    def test_matrix_counts_and_escapes(self):
        results = [
            {"provider": "X", "situation": "Video", "status": "pass", "route": "x", "seconds": 0.9,
             "evidence": "3 formats", "problems": []},
            {"provider": "YouTube", "situation": "Video", "status": "blocked", "seconds": 2.0,
             "problems": ["rate_limited: a|b"]},
        ]
        matrix = checks.render_matrix(self.METADATA, results)
        self.assertIn("**1 of 2 passed**, 1 blocked by the provider on this network.", matrix)
        self.assertIn("| X | Video | Pass | `x` | 0.9 s | 3 formats |", matrix)
        self.assertIn("rate_limited: a\\|b", matrix)


class FakeApp:
    """Answers the runner's API calls from a script instead of a server."""

    def __init__(self, inspections):
        self.inspections = list(inspections)
        self.calls = 0

    def api(self, path, data=None, timeout=10):
        self.calls += 1
        answer = self.inspections.pop(0)
        if isinstance(answer, Exception):
            raise answer
        return answer


def api_error(code, message="nope"):
    return ApiError(f"HTTP 422: {code}", 422, json.dumps({"error": {"code": code, "message": message}}))


class RunnerTest(unittest.TestCase):
    ARGS = SimpleNamespace(inspect_timeout=1, save_timeout=1, no_decode=True, ffmpeg="")

    def test_expected_error_passes_with_the_message_as_evidence(self):
        app = FakeApp([api_error("source_unavailable", "That X post doesn't exist")])
        result = run.attempt(app, ERROR_CASE, self.ARGS, Path("."))
        self.assertEqual(result["status"], "pass")
        self.assertIn("doesn't exist", result["evidence"])

    def test_a_transient_failure_is_retried_once(self):
        app = FakeApp([api_error("network_error"), api_error("source_unavailable", "It doesn't exist")])
        with patch.object(run.time, "sleep"):
            result = run.run_case(app, ERROR_CASE, self.ARGS, Path("."), set())
        self.assertEqual((result["status"], app.calls), ("pass", 2))
        self.assertEqual(result["first_attempt"]["error_code"], "network_error")

    def test_an_unexpected_crash_fails_one_row_instead_of_the_run(self):
        app = FakeApp([KeyError("jobs")])
        result = run.run_case(app, ERROR_CASE, self.ARGS, Path("."), set())
        self.assertEqual(result["status"], "fail")
        self.assertIn("KeyError", result["problems"][0])

    def test_the_saved_file_is_removed_even_when_checking_it_fails(self):
        with tempfile.TemporaryDirectory() as directory:
            saved = Path(directory) / "clip.mp4"

            def fake_save(*_):
                saved.write_bytes(b"x")
                return saved

            with patch.object(run, "save", fake_save), patch.object(run, "probe", side_effect=OSError("ffprobe")):
                result = run.run_case(FakeApp([INFO]), VIDEO_CASE, self.ARGS, Path(directory), set())
            self.assertEqual(result["status"], "fail")
            self.assertFalse(saved.exists())

    def test_publishing_a_partial_run_is_refused(self):
        with self.assertRaisesRegex(ValueError, "drop --only"):
            run.main(["--only", "x-gif", "--write-doc", "docs/RELIABILITY.md", "--output", "unused"])

    def test_missing_tools_skip_without_calling_the_app(self):
        app = FakeApp([])
        result = run.run_case(app, dict(ERROR_CASE, requires=["yt-dlp"]), self.ARGS, Path("."), {"ffmpeg"})
        self.assertEqual((result["status"], app.calls), ("skipped", 0))

    def test_a_save_that_must_fail_but_succeeds_is_a_failure(self):
        case = dict(VIDEO_CASE, save={"pick": "smallest", "error": ["source_unavailable"], "message": "DRM"})
        with tempfile.TemporaryDirectory() as directory:
            saved = Path(directory) / "clip.mp4"

            def fake_save(*_):
                saved.write_bytes(b"x")
                return saved

            with patch.object(run, "save", fake_save):
                result = run.run_case(FakeApp([INFO]), case, self.ARGS, Path(directory), set())
            self.assertEqual(result["status"], "fail")
            self.assertFalse(saved.exists())

    def test_a_refused_save_that_was_expected_passes(self):
        case = dict(VIDEO_CASE, save={"pick": "smallest", "error": ["source_unavailable"], "message": "DRM"})
        with patch.object(run, "save", side_effect=api_error("source_unavailable", "DRM-protected")):
            result = run.attempt(FakeApp([INFO]), case, self.ARGS, Path("."))
        self.assertEqual(result["status"], "pass")
        self.assertIn("saving refused with `source_unavailable`", result["evidence"])


if __name__ == "__main__":
    unittest.main()
