"""The benchmark harness, offline: ranges, output checks, verdicts, commands
and the report. No Pawket, yt-dlp or FFmpeg needed.

Run: python3 -m unittest discover -s benchmarks -p 'test_*.py' -v
"""

import csv
import io
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from urllib.request import ProxyHandler, Request, build_opener

sys.path.insert(0, str(Path(__file__).resolve().parent))
import bench  # noqa: E402
import fixtures  # noqa: E402

MIB = 1024 * 1024


def setup(**changes) -> bench.Setup:
    values = dict(pawket="/bin/pawket", jobs_pawket="/bin/pawket-fixtures", ytdlp="/bin/yt-dlp", ffmpeg="/bin/ffmpeg",
                  ffprobe="/bin/ffprobe", aria2c=None, hyperfine=None, work=Path("/work"))
    values.update(changes)
    return bench.Setup(**values)


def probe(*streams, duration=60.0, container="mov,mp4,m4a,3gp,3g2,mj2", bit_rate=None):
    return {"streams": list(streams), "format": {"duration": str(duration), "format_name": container,
                                                 **({"bit_rate": str(bit_rate)} if bit_rate else {})}}


VIDEO = {"codec_type": "video", "height": 1080}
AAC = {"codec_type": "audio", "codec_name": "aac"}
MP3 = {"codec_type": "audio", "codec_name": "mp3", "bit_rate": "128000"}


class RangeTests(unittest.TestCase):
    def test_single_ranges(self):
        self.assertEqual(fixtures.parse_range("bytes=0-99", 1000), (0, 99))
        self.assertEqual(fixtures.parse_range("bytes=900-", 1000), (900, 999))
        self.assertEqual(fixtures.parse_range("bytes=-100", 1000), (900, 999))
        self.assertEqual(fixtures.parse_range("bytes=990-5000", 1000), (990, 999))

    def test_unsatisfiable_ranges(self):
        for header in ("bytes=1000-", "bytes=5-4", "bytes=-0", "bytes=0-1,5-6", "items=0-1"):
            self.assertIsNone(fixtures.parse_range(header, 1000), header)
        self.assertIsNone(fixtures.parse_range("bytes=0-", 0))


class FixtureServerTests(unittest.TestCase):
    def test_serves_ranges_and_only_files_under_its_root(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder) / "root"
            root.mkdir()
            (root / "clip.mp4").write_bytes(bytes(range(256)))
            (Path(folder) / "secret.txt").write_text("outside")
            opener = build_opener(ProxyHandler({}))
            with fixtures.FixtureServer(root) as server:
                with opener.open(Request(f"{server.origin}/clip.mp4", headers={"Range": "bytes=10-19"})) as answer:
                    self.assertEqual(answer.status, 206)
                    self.assertEqual(answer.headers["Content-Range"], "bytes 10-19/256")
                    self.assertEqual(answer.read(), bytes(range(10, 20)))
                with opener.open(f"{server.origin}/clip.mp4") as answer:
                    self.assertEqual(answer.headers["Content-Type"], "video/mp4")
                    self.assertEqual(len(answer.read()), 256)
                    etag, modified = answer.headers["ETag"], answer.headers["Last-Modified"]
                for validator, status in ((etag, 206), (modified, 206), ('"other"', 200)):
                    asked = Request(f"{server.origin}/clip.mp4", headers={"Range": "bytes=0-9", "If-Range": validator})
                    with opener.open(asked) as answer:
                        self.assertEqual(answer.status, status, validator)
                for path in ("/../secret.txt", "/%2e%2e/secret.txt", "/missing.mp4", "/1mbit/../../secret.txt"):
                    with self.assertRaises(Exception, msg=path) as caught:
                        opener.open(f"{server.origin}{path}")
                    self.assertEqual(getattr(caught.exception, "code", None), 404, path)

    def test_a_rate_path_paces_each_connection_and_everything_is_counted(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "clip.mp4").write_bytes(bytes(100_000))
            opener = build_opener(ProxyHandler({}))
            with fixtures.FixtureServer(root) as server:
                started = time.monotonic()
                with opener.open(f"{server.origin}/2mbit/clip.mp4") as answer:  # 250 kB/s
                    self.assertEqual(len(answer.read()), 100_000)
                self.assertGreater(time.monotonic() - started, 0.3)
                with opener.open(Request(f"{server.origin}/2mbit/clip.mp4",
                                         headers={"Range": "bytes=0-9"})) as answer:
                    self.assertEqual(answer.status, 206)
                    self.assertEqual(answer.read(), bytes(10))
                self.assertEqual(server.counts(), (2, 100_010))

    def test_a_padded_file_is_exactly_the_size_asked_for(self):
        with tempfile.TemporaryDirectory() as folder:
            clip = Path(folder) / "big.mp4"
            clip.write_bytes(b"\0\0\0\x08moov")
            fixtures.pad(clip, 3 * MIB)
            data = clip.read_bytes()
            self.assertEqual(len(data), 3 * MIB)
            self.assertEqual(data[8:16], (3 * MIB - 8).to_bytes(4, "big") + b"free")
            with self.assertRaises(ValueError):
                fixtures.pad(clip, 3 * MIB + 4)


class CheckTests(unittest.TestCase):
    mp3 = bench.Case("mp3", "MP3", "mp3", "https://example.com/a", "x", 60)
    mp4 = bench.Case("mp4", "MP4", "mp4", "https://example.com/a", "x", 60)

    def test_a_good_mp3_and_mp4_pass(self):
        self.assertIsNone(bench.check_probe(self.mp3, probe(MP3, container="mp3")))
        self.assertIsNone(bench.check_probe(self.mp4, probe(VIDEO, AAC)))

    def test_a_known_file_must_match_its_sha256(self):
        with tempfile.TemporaryDirectory() as folder:
            saved = Path(folder) / "a.mp4"
            saved.write_bytes(b"media")
            case = bench.Case("f", "F", "mp4", "https://example.com/a.mp4", "original", 60, (),
                              transport="file", sha256=fixtures.sha256(saved))
            self.assertIsNone(bench.check_saved("/missing/ffprobe", case, [saved]))
            saved.write_bytes(b"other")
            self.assertEqual(bench.check_saved("/missing/ffprobe", case, [saved]), "SHA-256 differs")
            self.assertEqual(bench.check_saved("/missing/ffprobe", case, []), "saved 0 files")

    def test_wrong_length_codec_rate_or_shape_fails(self):
        self.assertIn("lasts", bench.check_probe(self.mp3, probe(MP3, duration=30, container="mp3")))
        self.assertEqual(bench.check_probe(self.mp3, probe(AAC, container="mp4")), "not an MP3")
        slow = {**MP3, "bit_rate": "96000"}
        self.assertIn("expected 128", bench.check_probe(self.mp3, probe(slow, container="mp3")))
        self.assertIn("container", bench.check_probe(self.mp4, probe(VIDEO, AAC, container="matroska,webm")))
        self.assertIn("1080p", bench.check_probe(self.mp4, probe({**VIDEO, "height": 720}, AAC)))
        self.assertIn("with sound", bench.check_probe(self.mp4, probe(VIDEO)))


class VerdictTests(unittest.TestCase):
    def test_within_fifteen_percent_is_a_tie(self):
        self.assertEqual(bench.verdict(bench.speed_ratio(1.0, 1.1)), "tie (1.10×)")
        self.assertEqual(bench.verdict(bench.speed_ratio(1.1, 1.0)), "tie (0.91×)")
        self.assertEqual(bench.verdict(bench.speed_ratio(1.0, 1.5)), "**1.50× faster**")
        self.assertEqual(bench.verdict(bench.speed_ratio(1.0, 10.0)), "**10.0× faster**")
        self.assertEqual(bench.verdict(bench.speed_ratio(2.0, 1.0)), "2.00× slower")
        self.assertEqual(bench.verdict(None), "–")
        self.assertIsNone(bench.speed_ratio(None, 1.0))

    def test_summaries_use_only_good_runs(self):
        runs = [{"status": "ok", "wall_s": 1.0, "cpu_s": 0.5}, {"status": "ok", "wall_s": 3.0, "cpu_s": 0.7},
                {"status": "ok", "wall_s": 2.0, "cpu_s": 0.6}, {"status": "timed out", "log": "a.log"}]
        summary = bench.summarise(runs)
        self.assertEqual((summary["runs"], summary["succeeded"]), (4, 3))
        self.assertEqual(summary["median_wall_s"], 2.0)
        self.assertEqual(summary["failures"], ["timed out"])
        self.assertEqual(bench.job_cell(summary), "2.00 s (3/4 ok)")


class CommandTests(unittest.TestCase):
    case = bench.Case("mp4-hls", "HLS", "mp4", "http://127.0.0.1:1/hls/master.m3u8", "ytdlp-1080p", 60)

    def test_both_tools_get_their_isolating_flags(self):
        folder = Path("/out")
        pawket = bench.command(setup(), "pawket", self.case, folder)
        self.assertEqual(pawket[0], "/bin/pawket-fixtures")
        self.assertIn("--no-yt-dlp-update", pawket)
        self.assertEqual(pawket[-6:], ["get", self.case.url, "--format", "ytdlp-1080p", "--output", "/out"])
        ytdlp = bench.command(setup(), "yt-dlp", self.case, folder)
        self.assertIn("--ignore-config", ytdlp)
        self.assertEqual(ytdlp[ytdlp.index("-f") + 1], bench.YTDLP_1080P[1])
        self.assertEqual(ytdlp[-1], self.case.url)

    def test_each_pawket_keeps_its_own_state(self):
        both = setup(before="/bin/old", jobs_before="/bin/old-fixtures")
        new, old = (bench.command(both, tool, self.case, Path("/out")) for tool in ("pawket", "pawket-before"))
        self.assertEqual(old[0], "/bin/old-fixtures")
        self.assertNotEqual(new[new.index("--yt-dlp-dir") + 1], old[old.index("--yt-dlp-dir") + 1])

    def test_which_tools_run_which_jobs(self):
        look_up = bench.Case("inspect-hls", "Look up", "inspect", self.case.url)
        quick = bench.Case("mp3-quick", "Quick", "mp3", self.case.url, "mp3", 60)
        hls = bench.Case("mp4-hls", "HLS", "mp4", self.case.url, "ytdlp-1080p", 60, transport="hls")
        file = bench.Case("mp4-file", "File", "mp4", "http://127.0.0.1:1/a.mp4", "original", 60, (),
                          transport="file")
        stream = bench.Case("stream-youtube", "Stream", "stream", "https://www.youtube.com/watch?v=x", "ytdlp-1080p")
        full = setup(aria2c="/bin/aria2c", before="/bin/old", jobs_before="/bin/old", curl="/bin/curl",
                     lux="/bin/lux", vsd="/bin/vsd", nre="/bin/nre")
        self.assertEqual(bench.tools_for(self.case, full), ["pawket", "pawket-before", "yt-dlp", "yt-dlp+aria2c"])
        self.assertEqual(bench.tools_for(hls, full),
                         ["pawket", "pawket-before", "yt-dlp", "yt-dlp+aria2c", "vsd", "N_m3u8DL-RE"])
        self.assertEqual(bench.tools_for(file, full),
                         ["pawket", "pawket-before", "yt-dlp", "yt-dlp+aria2c", "aria2c", "curl", "lux"])
        self.assertEqual(bench.tools_for(look_up, full), ["pawket", "pawket-before", "yt-dlp"])
        self.assertEqual(bench.tools_for(quick, full), ["pawket", "yt-dlp", "yt-dlp+aria2c"])
        self.assertEqual(bench.tools_for(stream, full), ["pawket", "pawket-before", "yt-dlp"])
        self.assertEqual(bench.tools_for(file, setup(curl="/bin/curl")), ["pawket", "yt-dlp", "curl"])
        self.assertEqual(bench.tools_for(self.case, setup()), ["pawket", "yt-dlp"])

    def test_other_tools_save_into_the_run_folder(self):
        file = bench.Case("big", "Big", "mp4", "http://127.0.0.1:1/50mbit/big.mp4", "original", 60, (),
                          transport="file")
        tools = setup(aria2c="/bin/aria2c", curl="/bin/curl", lux="/bin/lux", vsd="/bin/vsd", nre="/bin/nre")
        out = Path("/out")
        self.assertEqual(bench.command(tools, "curl", file, out), ["/bin/curl", "-sS", "--fail", "-o",
                                                                   "/out/big.mp4", file.url])
        self.assertIn("-C", bench.command(tools, "curl", file, out, resume=True))
        aria2c = bench.command(tools, "aria2c", file, out)
        self.assertEqual(aria2c[-6:], ["--dir", "/out", "--out", "big.mp4", "--", file.url])
        self.assertTrue({"-x16", "-s16", "-j16"} <= set(aria2c))
        self.assertEqual(bench.command(tools, "lux", file, out), ["/bin/lux", "-m", "-o", "/out", "-O", "big", file.url])
        self.assertEqual(bench.command(tools, "vsd", self.case, out)[:3], ["/bin/vsd", "save", self.case.url])
        nre = bench.command(tools, "N_m3u8DL-RE", self.case, out)
        self.assertEqual(nre[nre.index("--ffmpeg-binary-path") + 1], "/bin/ffmpeg")

    def test_a_case_can_ask_for_fewer_runs_than_the_suite(self):
        slow = bench.Case("big-50mbit", "Big", "mp4", "u", runs=3, warmup=0)
        self.assertEqual(bench.rounds_for(slow, 5, 1), (3, 0))
        self.assertEqual(bench.rounds_for(slow, 1, 0), (1, 0))
        self.assertEqual(bench.rounds_for(self.case, 5, 1), (5, 1))


class StopTests(unittest.TestCase):
    def test_stop_ends_the_whole_process_group(self):
        with tempfile.TemporaryDirectory() as folder:
            marker = Path(folder) / "child"
            # A background child ignores Ctrl+C and would write a file later.
            process = subprocess.Popen(["sh", "-c", f"(sleep 1; touch {marker}) & sleep 30"],
                                       start_new_session=True)
            time.sleep(0.2)
            bench.stop(process)
            self.assertIsNotNone(process.poll())
            time.sleep(1.5)
            self.assertFalse(marker.exists())

    def test_a_run_that_ignores_ctrl_c_is_killed(self):
        process = subprocess.Popen(["sh", "-c", "trap '' INT; sleep 30"], start_new_session=True)
        time.sleep(0.2)
        started = time.monotonic()
        bench.stop(process, grace=0.5)
        self.assertEqual(process.poll(), -9)
        self.assertLess(time.monotonic() - started, 5)

    def test_first_media_needs_bytes(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.assertIsNone(bench.first_media(root))
            (root / "sub").mkdir()
            (root / "sub" / "a.part").write_bytes(b"")
            self.assertIsNone(bench.first_media(root))
            (root / "sub" / "a.part").write_bytes(b"x")
            self.assertEqual(bench.first_media(root), root / "sub" / "a.part")


class ReportTests(unittest.TestCase):
    def results(self, before: bool) -> dict:
        timing = {"mean": 0.002, "stddev": 0.0001, "median": 0.002, "min": 0.002, "max": 0.003}
        slow = {**timing, "mean": 0.2}
        pawkets = {"pawket": timing, **({"pawket-before": timing} if before else {})}
        job = {"runs": 3, "succeeded": 3, "failures": [], "median_wall_s": 0.5, "median_cpu_s": 0.1,
               "median_peak_rss_bytes": 8 * MIB}
        return {
            "mode": "local", "measured_at": "2026-12-17T00:00:00Z",
            "host": {"os": "Darwin", "release": "26.5", "machine": "arm64", "cpu": "Apple M3", "cores": 8,
                     "memory_bytes": 16 * 1024 * MIB},
            "tools": {"pawket": {"version": "pawket 9.9.9", "bytes": 9 * MIB},
                      **({"pawket-before": {"version": "pawket 9.9.8", "bytes": 9 * MIB}} if before else {}),
                      "yt-dlp": {"version": "2026.12.12", "bytes": 130 * MIB, "kind": "standalone build"},
                      "ffmpeg": {"version": "ffmpeg version 9.0.2 Copyright (c)"}},
            "settings": {"runs": 3, "warmup": 1, "startup_runs": 20, "startup_warmup": 3},
            "startup": {"timer": "hyperfine", "version": {**pawkets, "yt-dlp": slow},
                        "help": {**pawkets, "yt-dlp": slow},
                        "peak_rss_bytes": {"pawket": 3 * MIB, "yt-dlp": 60 * MIB,
                                           **({"pawket-before": 4 * MIB} if before else {})}},
            "jobs": {"mp3": {"label": "Save an MP3",
                             "tools": {"pawket": job, "yt-dlp": {**job, "median_wall_s": 1.5},
                                       **({"pawket-before": {**job, "median_wall_s": 0.9}} if before else {})}}},
        }

    def test_the_table_has_a_row_per_measurement(self):
        text = bench.report(self.results(before=False))
        self.assertIn("| Measurement | pawket | yt-dlp | pawket vs yt-dlp |", text)
        self.assertIn("| Save an MP3 | 500.0 ms | 1.50 s | **3.0× faster** |", text)
        self.assertIn("**100.0× faster**", text)
        self.assertIn("Apple M3, 8 cores, 16 GiB RAM", text)
        self.assertEqual(bench.cpu(0.0), "under 10 ms")
        self.assertEqual(bench.cpu(0.04), "40.0 ms")

    def test_an_earlier_pawket_gets_its_own_column(self):
        text = bench.report(self.results(before=True))
        self.assertIn("| Measurement | pawket before | pawket | yt-dlp | pawket vs yt-dlp |", text)
        self.assertIn("| Save an MP3 | 900.0 ms | 500.0 ms | 1.50 s |", text)
        self.assertIn("pawket 9.9.9 (before: pawket 9.9.8)", text)
        self.assertIn("| Peak memory: `--version` | 4.0 MiB | 3.0 MiB | 60.0 MiB |", text)

    def test_a_baseline_file_works_the_same_way(self):
        baseline = self.results(before=False)
        baseline["jobs"]["mp3"]["tools"]["pawket"] = {**baseline["jobs"]["mp3"]["tools"]["pawket"],
                                                      "median_wall_s": 0.8}
        text = bench.report(self.results(before=False), baseline)
        self.assertIn("| Save an MP3 | 800.0 ms | 500.0 ms | 1.50 s |", text)

    def test_downloads_list_every_tool_and_the_resume_test(self):
        results = self.results(before=False)
        good = {"runs": 3, "succeeded": 3, "failures": [], "median_wall_s": 2.0, "min_wall_s": 1.9,
                "max_wall_s": 2.2, "median_cpu_s": 0.5, "median_peak_rss_bytes": 9 * MIB,
                "median_connections": 8, "mib_per_s": 512.0}
        slow = {**good, "median_wall_s": 20.0, "min_wall_s": 19.0, "max_wall_s": 21.0, "median_connections": 1,
                "mib_per_s": 51.2}
        results["jobs"]["big"] = {"label": "1 GiB MP4 file, uncapped", "kind": "mp4", "transport": "file",
                                  "tools": {"pawket": good, "curl": slow,
                                            "lux": {"runs": 3, "succeeded": 0, "failures": ["exit 1"]}}}
        results["resume"] = {"label": "Stopped at half", "url": "http://127.0.0.1:1/500mbit/big.mp4",
                             "bytes": 1024 * MIB, "signal": "SIGINT", "runs": 3,
                             "tools": {"pawket": {**good, "median_stopped_at_bytes": 512 * MIB,
                                                  "median_fetched_bytes": 1075 * MIB},
                                       "curl": {"runs": 3, "succeeded": 2, "failures": ["SHA-256 differs"],
                                                "median_wall_s": 9.0, "median_stopped_at_bytes": 513 * MIB,
                                                "median_fetched_bytes": 1536 * MIB}}}
        text = bench.report(results)
        self.assertIn("| 1 GiB MP4 file, uncapped | pawket | **2.00 s (1.90 s–2.20 s)** | 512 | 500.0 ms | "
                      "9.0 MiB | 8 | 3/3 |", text)
        self.assertIn("| 1 GiB MP4 file, uncapped | curl | 20.00 s (19.00 s–21.00 s) | 51.2 |", text)
        self.assertIn("| 1 GiB MP4 file, uncapped | lux | failed (exit 1) |", text)
        self.assertIn("1 GiB file at 500mbit", text)
        self.assertIn("| pawket | 50% | 1.05× | 2.00 s | 3/3 |", text)
        self.assertIn("| curl | 50% | 1.50× | 9.00 s | 2/3 (SHA-256 differs) |", text)
        rows = list(csv.DictReader(io.StringIO(bench.csv_text(results))))
        by = {(row["measurement"], row["tool"]): row for row in rows}
        self.assertEqual(by[("big", "pawket")]["connections"], "8")
        self.assertEqual(by[("resume", "curl")]["fetched_bytes"], str(1536 * MIB))

    def test_csv_keeps_every_figure_and_run(self):
        results = self.results(before=False)
        results["jobs"]["mp3"]["tools"]["pawket"]["samples"] = [0.4, 0.5, 0.6]
        results["jobs"]["mp3"]["tools"]["yt-dlp"]["failures"] = ["exit 1"]
        rows = list(csv.DictReader(io.StringIO(bench.csv_text(results))))
        self.assertEqual(list(rows[0]), bench.CSV_COLUMNS)
        by = {(row["measurement"], row["tool"]): row for row in rows}
        self.assertEqual(by[("program-size", "yt-dlp")]["bytes"], str(130 * MIB))
        self.assertEqual(by[("startup-version", "yt-dlp")]["mean_s"], "0.2")
        self.assertEqual(by[("startup-version-memory", "pawket")]["peak_rss_bytes"], str(3 * MIB))
        mp3 = by[("mp3", "pawket")]
        self.assertEqual((mp3["median_s"], mp3["samples_s"], mp3["mode"]), ("0.5", "0.4 0.5 0.6", "local"))
        self.assertEqual(by[("mp3", "yt-dlp")]["failures"], "exit 1")
        self.assertNotIn(("program-size", "ffmpeg"), by)  # no size was measured for it


if __name__ == "__main__":
    unittest.main()
