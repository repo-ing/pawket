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
from unittest import mock
from urllib.error import HTTPError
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
                # The server counts an answer just after sending it.
                deadline = time.monotonic() + 5
                while server.counts() != (2, 100_010) and time.monotonic() < deadline:
                    time.sleep(0.01)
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


class StreamingServerTests(unittest.TestCase):
    """Live playlists, faults and the first-media-byte timer."""

    def live_root(self, folder: str, segments: int = 8) -> Path:
        root = Path(folder)
        (root / "hls-live").mkdir()
        lines = ["#EXTM3U", "#EXT-X-TARGETDURATION:2"]
        for number in range(segments):
            (root / "hls-live" / f"seg{number:03d}.ts").write_bytes(bytes([number]) * 100)
            lines += ["#EXTINF:2.000000,", f"seg{number:03d}.ts"]
        (root / "hls-live" / "index.m3u8").write_text("\n".join(lines + ["#EXT-X-ENDLIST"]) + "\n")
        return root

    def test_a_live_playlist_grows_keeps_a_window_and_ends(self):
        with tempfile.TemporaryDirectory() as folder:
            root = self.live_root(folder)
            opener = build_opener(ProxyHandler({}))
            clock = [100.0]
            with fixtures.FixtureServer(root) as server, mock.patch.object(fixtures.time, "monotonic",
                                                                          lambda: clock[0]):
                def playlist(session="a"):
                    with opener.open(f"{server.origin}/live/{session}/index.m3u8") as answer:
                        self.assertEqual(answer.headers["Cache-Control"], "no-cache")
                        return answer.read().decode()

                # A segment can't be fetched before its session has started.
                with self.assertRaises(HTTPError) as caught:
                    opener.open(f"{server.origin}/live/a/seg000.ts")
                self.assertEqual(caught.exception.code, 404)
                first = playlist()
                self.assertIn("#EXT-X-MEDIA-SEQUENCE:0", first)
                self.assertEqual([line for line in first.splitlines() if line.endswith(".ts")],
                                 ["seg000.ts", "seg001.ts", "seg002.ts"])
                self.assertNotIn("ENDLIST", first)
                with self.assertRaises(HTTPError):
                    opener.open(f"{server.origin}/live/a/seg003.ts")
                clock[0] += 2 * fixtures.LIVE_SEGMENT_S
                grown = playlist()
                self.assertIn("seg004.ts", grown)
                with opener.open(f"{server.origin}/live/a/seg004.ts") as answer:
                    self.assertEqual(answer.read(), bytes([4]) * 100)
                # Another session starts from the beginning.
                self.assertNotIn("seg003.ts", playlist("b"))
                clock[0] += 10 * fixtures.LIVE_SEGMENT_S
                last = playlist()
                self.assertIn("#EXT-X-MEDIA-SEQUENCE:3", last)
                self.assertEqual(sum(line.endswith(".ts") for line in last.splitlines()), fixtures.LIVE_WINDOW)
                self.assertTrue(last.rstrip().endswith("#EXT-X-ENDLIST"))

    def test_faults_hit_a_segments_first_request_only(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "hls").mkdir()
            for number in (0, 1, 2, 3, 6):
                (root / "hls" / f"seg{number:03d}.ts").write_bytes(bytes(1000))
            (root / "hls" / "index.m3u8").write_text("#EXTM3U\n")
            opener = build_opener(ProxyHandler({}))
            with fixtures.FixtureServer(root) as server:
                server.stall_s = 0.3
                base = f"{server.origin}/faults/s1/hls"
                for name in ("seg000.ts", "seg006.ts"):
                    with self.assertRaises(HTTPError) as caught:
                        opener.open(f"{base}/{name}")
                    self.assertEqual(caught.exception.code, 503, name)
                with self.assertRaises(Exception):  # Cut off half-way: fewer bytes than promised.
                    with opener.open(f"{base}/seg001.ts") as answer:
                        answer.read()
                started = time.monotonic()
                with self.assertRaises(Exception):  # Headers, then nothing, then closed.
                    with opener.open(f"{base}/seg002.ts", timeout=5) as answer:
                        answer.read()
                self.assertGreater(time.monotonic() - started, 0.25)
                for name in ("seg000.ts", "seg001.ts", "seg002.ts", "seg003.ts", "index.m3u8"):
                    with opener.open(f"{base}/{name}") as answer:
                        self.assertEqual(answer.status, 200, name)
                        answer.read()
                # A new session gets the faults again; the plain path never does.
                with self.assertRaises(HTTPError):
                    opener.open(f"{server.origin}/faults/s2/hls/seg000.ts")
                with opener.open(f"{server.origin}/hls/seg000.ts") as answer:
                    self.assertEqual(len(answer.read()), 1000)

    def test_the_first_media_byte_is_timed_from_arming(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            (root / "index.m3u8").write_text("#EXTM3U\n")
            (root / "seg000.ts").write_bytes(bytes(10))
            opener = build_opener(ProxyHandler({}))
            with fixtures.FixtureServer(root) as server:
                self.assertIsNone(server.first_media_after())
                server.arm()
                opener.open(f"{server.origin}/index.m3u8").read()
                self.assertIsNone(server.first_media_after())  # A playlist isn't media.
                time.sleep(0.05)
                opener.open(f"{server.origin}/seg000.ts").read()
                first = server.first_media_after()
                self.assertGreater(first, 0.04)
                opener.open(f"{server.origin}/seg000.ts").read()
                self.assertEqual(server.first_media_after(), first)
                server.arm()
                self.assertIsNone(server.first_media_after())


class ManifestTests(unittest.TestCase):
    PART = """<?xml version="1.0" encoding="utf-8"?>
<MPD xmlns="urn:mpeg:dash:schema:mpd:2011" type="static" mediaPresentationDuration="PT{seconds}S">
  <Period id="0" start="PT0.0S">
    <AdaptationSet id="0" contentType="video">
      <Representation id="0"><SegmentTemplate initialization="init-$RepresentationID$.m4s"
        media="chunk-$RepresentationID$-$Number%05d$.m4s" startNumber="1"/></Representation>
    </AdaptationSet>
  </Period>
</MPD>
"""

    def test_durations_and_playlists_are_read(self):
        self.assertEqual(fixtures.mpd_seconds('mediaPresentationDuration="PT1M0.5S"'), 60.5)
        self.assertEqual(fixtures.mpd_seconds('mediaPresentationDuration="PT1H2M3S"'), 3723)
        with self.assertRaises(ValueError):
            fixtures.mpd_seconds("<MPD/>")
        with tempfile.TemporaryDirectory() as folder:
            playlist = Path(folder) / "index.m3u8"
            playlist.write_text("#EXTM3U\n#EXTINF:4.000000,\nseg000.ts\n#EXTINF:2.5,\nseg001.ts\n#EXT-X-ENDLIST\n")
            self.assertEqual(fixtures.playlist_segments(playlist), [(4.0, "seg000.ts"), (2.5, "seg001.ts")])

    def test_two_manifests_become_one_with_two_periods(self):
        import xml.etree.ElementTree as ET
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            parts = []
            for number, seconds in ((1, "30.0"), (2, "30.5")):
                (root / f"p{number}").mkdir()
                part = root / f"p{number}" / "manifest.mpd"
                part.write_text(self.PART.format(seconds=seconds))
                parts.append(part)
            fixtures.two_periods(parts, root / "manifest.mpd")
            tree = ET.parse(root / "manifest.mpd").getroot()
            ns = {"d": "urn:mpeg:dash:schema:mpd:2011"}
            self.assertEqual(tree.get("mediaPresentationDuration"), "PT60.500S")
            periods = tree.findall("d:Period", ns)
            self.assertEqual([(p.get("id"), p.get("start"), p.get("duration")) for p in periods],
                             [("p1", "PT0.000S", "PT30.000S"), ("p2", "PT30.000S", "PT30.500S")])
            templates = [p.find(".//d:SegmentTemplate", ns) for p in periods]
            self.assertEqual([t.get("media") for t in templates],
                             ["p1/chunk-$RepresentationID$-$Number%05d$.m4s",
                              "p2/chunk-$RepresentationID$-$Number%05d$.m4s"])
            self.assertEqual(templates[1].get("initialization"), "p2/init-$RepresentationID$.m4s")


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

    def test_a_stream_must_hold_the_sources_packets(self):
        with tempfile.TemporaryDirectory() as folder:
            saved = Path(folder) / "video.mp4"
            saved.write_bytes(b"media")
            case = bench.Case("hls", "HLS", "mp4", "u", "x", 60, transport="hls", packets=("0,v,SHA256=a",))
            with mock.patch.object(bench, "check_probe", return_value=None), \
                    mock.patch.object(bench.subprocess, "run",
                                      return_value=mock.Mock(stdout=b'{"streams": [], "format": {}}')), \
                    mock.patch.object(bench.fixtures, "packet_hashes", return_value=["0,v,SHA256=a"]) as hashes:
                self.assertIsNone(bench.check_saved("/bin/ffprobe", case, [saved], "/bin/ffmpeg"))
                hashes.assert_called_once_with("/bin/ffmpeg", saved)
                hashes.return_value = ["0,v,SHA256=b"]
                self.assertEqual(bench.check_saved("/bin/ffprobe", case, [saved], "/bin/ffmpeg"),
                                 "packets differ from the source")
                hashes.side_effect = RuntimeError("bad")
                self.assertEqual(bench.check_saved("/bin/ffprobe", case, [saved], "/bin/ffmpeg"),
                                 "FFmpeg couldn't read its packets")

    def test_a_live_recording_may_last_anywhere_in_its_range(self):
        live = bench.Case("hls-live", "Live", "mp4", "u", "x", duration_range=(20.0, 31.0))
        self.assertIsNone(bench.check_probe(live, probe(VIDEO, AAC, duration=24)))
        self.assertIn("expected 20–31 s", bench.check_probe(live, probe(VIDEO, AAC, duration=12)))

    def test_a_portrait_video_is_checked_against_its_own_height(self):
        tiktok = bench.Case("mp4-tiktok", "TikTok", "mp4", "u", "ytdlp-1080p", height=1024)
        self.assertIsNone(bench.check_probe(tiktok, probe({**VIDEO, "height": 1024}, AAC)))
        self.assertIn("1024p", bench.check_probe(tiktok, probe(VIDEO, AAC)))
        self.assertTrue(all(case.url.startswith("https://") for case in bench.SITE_CASES))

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

    def test_dash_goes_to_the_streaming_tools(self):
        dash = bench.Case("mp4-dash", "DASH", "mp4", "http://127.0.0.1:1/dash/manifest.mpd", "ytdlp-1080p", 60,
                          transport="dash")
        full = setup(aria2c="/bin/aria2c", curl="/bin/curl", lux="/bin/lux", vsd="/bin/vsd", nre="/bin/nre")
        self.assertEqual(bench.tools_for(dash, full), ["pawket", "yt-dlp", "yt-dlp+aria2c", "vsd", "N_m3u8DL-RE"])

    def test_each_run_of_a_session_link_gets_its_own_session(self):
        case = bench.Case("hls-live", "Live", "mp4", "http://127.0.0.1:1/live/{session}/index.m3u8")
        first, second = bench.fresh(case), bench.fresh(case)
        self.assertNotIn("{session}", first.url)
        self.assertNotEqual(first.url, second.url)
        self.assertIs(bench.fresh(self.case), self.case)

    def test_the_streaming_jobs_cover_every_layout(self):
        media = {"video_seconds": 60, "big_seconds": 3600, "live": {"seconds": 30.0, "segment_s": 2, "start": 3},
                 "packets": {"clip": ["c"], "big": ["b"], "dash-2period-reset": ["p"]},
                 "files": {"cmaf/init-stream0.m4s": {"bytes": 10}, "cmaf/chunk-stream0-00001.m4s": {"bytes": 90},
                           "cmaf/master.m3u8": {"bytes": 5}, "cmaf/manifest.mpd": {"bytes": 7}}}
        cases = {case.name: case for case in bench.stream_cases("http://h", media)}
        self.assertEqual(bench.cmaf_bytes(media), 100)
        self.assertEqual(bench.cmaf_bytes(media, playlists=True), 105)
        self.assertEqual({case.transport for case in cases.values() if case.kind == "mp4"}, {"hls", "dash"})
        self.assertEqual(cases["mp4-dash-2period-reset"].packets, ("p",))
        self.assertEqual(cases["mp4-dash-2period"].packets, ("c",))
        self.assertEqual(cases["big-dash-uncapped"].packets, ("b",))
        self.assertEqual(cases["mp4-hls-aes"].packets, ("c",))
        self.assertIn("{session}", cases["mp4-hls-faults"].url)
        self.assertEqual(cases["hls-live"].duration_range, (22.0, 31.0))
        self.assertIsNone(cases["hls-live"].packets)
        self.assertEqual(cases["big-hls-50mbit"].url, "http://h/50mbit/cmaf/master.m3u8")
        self.assertEqual(bench.resume_hls_case("http://h", media).url, "http://h/500mbit/cmaf/master.m3u8")

    def test_data_on_disk_counts_and_a_sparse_file_does_not(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            self.assertFalse(bench.landed(root))
            with (root / "big.part").open("wb") as sparse:
                sparse.truncate(64 * MIB)
            self.assertFalse(bench.landed(root))
            (root / "big.part").write_bytes(b"x")
            self.assertTrue(bench.landed(root))

    def test_a_case_can_ask_for_fewer_runs_than_the_suite(self):
        slow = bench.Case("big-50mbit", "Big", "mp4", "u", runs=3, warmup=0)
        self.assertEqual(bench.rounds_for(slow, 5, 1), (3, 0))
        self.assertEqual(bench.rounds_for(slow, 1, 0), (1, 0))
        self.assertEqual(bench.rounds_for(self.case, 5, 1), (5, 1))


class ExitTests(unittest.TestCase):
    def test_only_pawkets_own_failures_fail_the_run(self):
        self.assertEqual(bench.fails_the_run(["mp4-hls/yt-dlp", "mp4-hls/pawket", "resume/pawket", "resume/vsd"]),
                         ["mp4-hls/pawket", "resume/pawket"])

    def test_a_job_no_tool_can_do_does_not_fail_the_run(self):
        self.assertEqual(bench.fails_the_run(["mp4-dash-2period-reset/pawket", "mp4-dash-2period-reset/yt-dlp"]), [])
        self.assertEqual(bench.fails_the_run(["mp4-dash-2period/pawket"]), ["mp4-dash-2period/pawket"])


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
        self.assertIn("| 1 GiB MP4 file, uncapped | pawket | **2.00 s (1.90 s–2.20 s)** | – | 512 | 500.0 ms | "
                      "9.0 MiB | 8 | 3/3 |", text)
        self.assertIn("| 1 GiB MP4 file, uncapped | curl | 20.00 s (19.00 s–21.00 s) | – | 51.2 |", text)
        self.assertIn("| 1 GiB MP4 file, uncapped | lux | failed (exit 1) |", text)
        self.assertIn("1 GiB file at 500mbit", text)
        self.assertIn("| pawket | 50% | 1.05× | 2.00 s | 3/3 |", text)
        self.assertIn("| curl | 50% | 1.50× | 9.00 s | 2/3 (SHA-256 differs) |", text)
        rows = list(csv.DictReader(io.StringIO(bench.csv_text(results))))
        by = {(row["measurement"], row["tool"]): row for row in rows}
        self.assertEqual(by[("big", "pawket")]["connections"], "8")
        self.assertEqual(by[("resume", "curl")]["fetched_bytes"], str(1536 * MIB))

    def test_streams_show_first_byte_spread_packets_and_conditions(self):
        results = self.results(before=False)
        results["host"].update({"load_start": 3.21, "load_end": 4.5, "disk_free_start": 9 * 1024 ** 3,
                                "disk_free_end": 8 * 1024 ** 3})
        good = {"runs": 3, "succeeded": 3, "failures": [], "median_wall_s": 0.9, "min_wall_s": 0.8,
                "max_wall_s": 1.2, "median_first_byte_s": 0.05, "median_cpu_s": 0.2,
                "median_peak_rss_bytes": 20 * MIB}
        results["jobs"]["mp3"]["tools"]["pawket"].update(min_wall_s=0.4, max_wall_s=0.6)
        results["jobs"]["mp4-dash"] = {"label": "DASH", "kind": "mp4", "transport": "dash", "tools": {"pawket": good}}
        results["resume_hls"] = {"label": "Stopped", "what": "1 GiB from HLS (CMAF)", "check": "packets",
                                 "url": "u", "bytes": 1024 * MIB, "signal": "SIGINT", "runs": 3,
                                 "tools": {"pawket": {**good, "median_stopped_at_bytes": 512 * MIB,
                                                      "median_fetched_bytes": 1024 * MIB}}}
        text = bench.report(results)
        self.assertIn("| DASH | pawket | **900.0 ms (800.0 ms–1.20 s)** | 50.0 ms |", text)
        self.assertIn("| Save an MP3 | 500.0 ms (400.0 ms–600.0 ms) | 1.50 s |", text)
        self.assertIn("Kill and resume, 1 GiB from HLS (CMAF)", text)
        self.assertIn("checked packet for packet against the source", text)
        self.assertIn("| Tool | Stopped at | Sent in all | Second run | Packets matched |", text)
        self.assertIn("load (1-minute average) 3.21 at the start and 4.50 at the end; free disk 9.0 GiB and 8.0 GiB",
                      text)
        rows = list(csv.DictReader(io.StringIO(bench.csv_text(results))))
        by = {(row["measurement"], row["tool"]): row for row in rows}
        self.assertEqual(by[("mp4-dash", "pawket")]["first_byte_s"], "0.05")
        self.assertEqual(by[("resume-hls", "pawket")]["fetched_bytes"], str(1024 * MIB))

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
