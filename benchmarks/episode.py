#!/usr/bin/env python3
"""Offline end-to-end checks for Pawket Episode. Never contacts a provider."""

import argparse
import hashlib
import json
import os
import platform
from pathlib import Path
import statistics
import subprocess
import tempfile
import time
from array import array

ROOT = Path(__file__).resolve().parents[1]


def call(*args, **options):
    return subprocess.run(args, check=True, stdout=subprocess.PIPE,
                          timeout=60, **options).stdout


def ff(*args):
    return call("ffmpeg", "-nostdin", "-hide_banner", "-loglevel", "error",
                "-threads", "2", *args)


def fixtures(height):
    width = height * 16 // 9
    resolution = f"{width}x{height}"
    Path("en.srt").write_text("1\n00:00:00,150 --> 00:00:01,200\nStay still.\n\n"
                              "2\n00:00:02,200 --> 00:00:03,500\nNow move.\n")
    Path("es.srt").write_text("1\n00:00:00,100 --> 00:00:01,200\nEspera.\n")
    ff("-f", "lavfi", "-i", f"testsrc2=duration=4:size={resolution}:rate=24",
       "-f", "lavfi", "-i", "sine=frequency=330:duration=4:sample_rate=48000",
       "-f", "lavfi", "-i", "sine=frequency=880:duration=4:sample_rate=48000",
       "-i", "en.srt", "-i", "es.srt", "-map", "0:v", "-map", "1:a", "-map", "2:a",
       "-map", "3:s", "-map", "4:s", "-metadata:s:a:0", "language=jpn",
       "-metadata:s:a:1", "language=eng", "-metadata:s:s:0", "language=eng",
       "-metadata:s:s:1", "language=spa", "-c:v", "libx264", "-pix_fmt", "yuv420p",
       "-threads:v", "2", "-g", "24", "-sc_threshold", "0", "-c:a", "aac",
       "-c:s", "mov_text", "dual.mp4")
    call("ffmpeg", "-nostdin", "-v", "error", "-i", "dual.mp4", "-map", "0:v",
         "-map", "0:a:0", "-c:v", "libsvtav1", "-preset", "12", "-svtav1-params", "lp=2",
         "-c:a", "libopus", "av1.webm", stderr=subprocess.DEVNULL)
    ff("-i", "dual.mp4", "-map", "0:v", "-map", "0:a:0", "-c:v", "libx265",
       "-x265-params", "pools=2:log-level=error", "-preset", "ultrafast", "-tag:v",
       "hvc1", "-c:a", "copy", "hevc.mp4")
    for track, name in [("v", "video"), ("a:0", "ja"), ("a:1", "en")]:
        ff("-i", "dual.mp4", "-map", "0:" + track, "-c", "copy", "-f", "hls",
           "-hls_segment_type", "fmp4", "-hls_fmp4_init_filename", name + "-init.mp4",
           "-hls_playlist_type", "vod", "-hls_time", "1", name + ".m3u8")
    for flag, name in [("single_file", "ranges"), ("independent_segments", "transport")]:
        ff("-i", "dual.mp4", "-map", "0:v", "-map", "0:a:0", "-c", "copy",
           "-f", "hls", "-hls_time", "1", "-hls_flags", flag,
           "-hls_playlist_type", "vod", name + ".m3u8")
    # The source clock really returns to zero at the two-second boundary.
    # Both video and separate audio must shift by the same amount.
    for name, stem, ext in [("reset-ts", "transport", "ts"), ("reset-picture", "video", "m4s"),
                            ("reset-sound", "en", "m4s")]:
        init = f'#EXT-X-MAP:URI="{stem}-init.mp4"\n' if ext == "m4s" else ""
        run = "".join(f"#EXTINF:1,\n{stem}{i}.{ext}\n" for i in range(2))
        Path(name+".m3u8").write_text("#EXTM3U\n#EXT-X-TARGETDURATION:1\n" +
                                     init + run + "#EXT-X-DISCONTINUITY\n" + init + run +
                                     "#EXT-X-ENDLIST\n")
    Path("reset.m3u8").write_text(
        '#EXTM3U\n'
        '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",LANGUAGE="en",DEFAULT=YES,URI="reset-sound.m3u8"\n'
        f'#EXT-X-STREAM-INF:BANDWIDTH=450000,RESOLUTION={resolution},CODECS="avc1.64000D,mp4a.40.2",AUDIO="a"\nreset-picture.m3u8\n')
    Path("c1.vtt").write_text("WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:90000\n\n"
                              "00:00:00.150 --> 00:00:01.200\nStay still.\n")
    Path("c2.vtt").write_text("WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:270000\n\n"
                              "00:00:00.200 --> 00:00:01.500\nNow move.\n")
    Path("subs.m3u8").write_text("#EXTM3U\n#EXT-X-TARGETDURATION:2\n#EXTINF:2,\n"
                                 "c1.vtt\n#EXTINF:2,\nc2.vtt\n#EXT-X-ENDLIST\n")
    Path("main.m3u8").write_text(
        '#EXTM3U\n'
        '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",LANGUAGE="ja",DEFAULT=YES,URI="ja.m3u8"\n'
        '#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="a",LANGUAGE="en",DEFAULT=NO,URI="en.m3u8"\n'
        '#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID="s",LANGUAGE="en",URI="subs.m3u8"\n'
        f'#EXT-X-STREAM-INF:BANDWIDTH=1200000,RESOLUTION={2*width}x{2*height},CODECS="unsupported",AUDIO="a",SUBTITLES="s"\nskip.m3u8\n'
        f'#EXT-X-STREAM-INF:BANDWIDTH=450000,RESOLUTION={resolution},CODECS="avc1.64000D,mp4a.40.2",AUDIO="a",SUBTITLES="s"\nvideo.m3u8\n')
    ff("-i", "dual.mp4", "-map", "0:v", "-map", "0:a", "-c", "copy", "-f",
       "dash", "-seg_duration", "1", "-use_timeline", "1", "show.mpd")
    Path("lists").mkdir()
    ff("-i", "dual.mp4", "-map", "0:v", "-map", "0:a:0", "-c", "copy",
       "-f", "dash", "-seg_duration", "1", "-single_file", "1", "-use_template", "0",
       "-use_timeline", "0", "lists/show.mpd")
    ff("-i", "en.srt", "captions.vtt")
    xml = Path("show.mpd").read_text()
    Path("show.mpd").write_text(xml.replace(
        "</Period>", '<AdaptationSet contentType="text" lang="en"><Representation '
        'id="sub" mimeType="text/vtt"><BaseURL>captions.vtt</BaseURL>'
        '</Representation></AdaptationSet></Period>'))


class Driver:
    def __init__(self, binary, height, fixture=False):
        self.height = height
        self.bin = binary
        self.prefix = 'loopback' if fixture else 'local'
        info = json.loads(call(binary, "--info"))
        assert info["format"] == "pawket.episode/1" and info["fixture"] is fixture
        self.checks = 0
        self.num = 0
        self.stats = {}

    def request(self, source, *, action="inspect", error=None, authorized=True, **opts):
        self.checks += 1
        q = dict(source=str(source), action=action, authorized=authorized, **opts)
        run = subprocess.run([self.bin], input=json.dumps(q).encode(),
                             capture_output=True, timeout=60)
        result = json.loads(run.stdout)
        if error:
            assert run.returncode == 1 and not result["ok"] and result["code"] == error, (error, source, result)
            assert str(source) not in run.stdout.decode()
        else:
            assert run.returncode == 0 and result["ok"], (source, result)
        return result

    def save(self, source, *, error=None, cache="cache", revision=None, **opts):
        self.num += 1
        out = Path(f"{self.prefix}-out-{self.num}").absolute()
        if revision is None:
            revision = self.request(source)["revision"]
        reply = self.request(source, action="acquire", out=str(out),
                             cache=str(Path(cache).absolute()), revision=revision,
                             error=error, **opts)
        if error:
            assert not out.exists()
            return reply
        movie = Path(reply["movie"])
        assert movie.parent == out and movie.stat().st_size == reply["bytes"]
        assert hashlib.sha256(movie.read_bytes()).hexdigest() == reply["sha256"]
        meta = json.loads(call("ffprobe", "-v", "error", "-show_entries",
                               "stream=codec_name,nb_frames,codec_type,height:stream_tags=language:format=duration",
                               "-of", "json", movie))
        streams = meta["streams"]
        assert [s["codec_name"] for s in streams] == ["h264", "aac"], streams
        assert streams[0]["height"] == self.height and int(streams[0]["nb_frames"]) == 96
        assert abs(float(meta["format"]["duration"]) - 4) < 0.2, meta
        if opts.get("audio"):
            expected = "eng" if opts["audio"] in ("eng", "en") else "jpn"
            assert reply["selectedAudio"] in (("eng", "en") if expected == "eng" else ("jpn", "ja"))
            assert streams[1]["tags"]["language"] == expected
            data = ff("-i", movie, "-map", "0:a", "-ar", "8000", "-ac", "1", "-f", "s16le", "-")
            pcm = array("h", data)[4000:12000]
            hz = sum(a < 0 <= b for a, b in zip(pcm, pcm[1:]))
            assert abs(hz - (880 if opts["audio"] in ("en", "eng") else 330)) < 5, hz
        if opts.get("subtitle"):
            path = Path(reply["subtitles"])
            assert path.parent == out and path.suffix == ".vtt"
            sub = path.read_text()
            if opts["subtitle"] == "es":
                assert "Espera." in sub and "Now move." not in sub
            else:
                assert "Stay still." in sub and "Now move." in sub and "00:02.200" in sub, sub
        else:
            assert "subtitles" not in reply
        return reply

    def report(self, key, row):
        s = row["stats"]
        self.stats.setdefault(key, []).append(s)
        print(key, json.dumps(s, sort_keys=True), flush=True)


def local(d, rounds):
    direct = Path("dual.mp4").resolve()
    info = d.request(direct)
    assert info["tracks"]["audio"] == ["eng", "jpn"]
    assert info["tracks"]["subtitles"] == ["eng", "spa"]
    assert info["kind"] == "file"
    d.request(direct, authorized=False, error="permission")
    d.request(direct, action="acquire", error="invalid")
    d.request(direct, action="acquire", out=str(Path.cwd()), error="exists")
    d.request("https://anime.nexus/watch/episode", error="offer_required")
    for url in ("https://127.0.0.1/ep.mp4", "https://example.com/v.mp4?token=private",
                "https://user@example.com/v.mp4", "http://example.com/v.mp4"):
        d.request(url, error="blocked")
    d.request("https://example.com/file.mp4", action="acquire", out=str(Path.cwd()), error="changed")
    d.request(direct, revision="0" * 64, error="changed")
    same = str(Path("invalid-out").absolute())
    d.request(direct, action="acquire", out=same, cache=same, error="invalid")
    assert not Path(same).exists()
    d.save(direct, error="integrity", expectedSha256="0" * 64, cache="bad")
    d.save(direct, error="selection", audio="de")
    d.save(direct, error="selection", subtitle="de")
    d.save(direct, error="selection", height=144)
    d.save(direct, audio="ja", subtitle="es")
    assert d.save(direct, subtitle="en")["selectedAudio"] == "jpn"
    # Manifest declares English but points to an explicitly tagged Japanese rendition.
    misleading = Path("misleading.m3u8").resolve()
    misleading.write_text(Path("main.m3u8").read_text().replace('URI="en.m3u8"', 'URI="ja.m3u8"'))
    d.save(misleading, audio="en", error="selection")
    for name in ("dual.mp4", "main.m3u8", "ranges.m3u8", "transport.m3u8",
                 "show.mpd", "av1.webm", "hevc.mp4"):
        source = Path(name).resolve()
        opts = dict(audio="eng", subtitle="en") if name in ("dual.mp4", "main.m3u8", "show.mpd") else {}
        for n in range(rounds):
            result = d.save(source, cache=f"round-{n}", **opts)
            d.report(name, result)
        if name == "main.m3u8":
            assert result["stats"]["fallback"] and result["stats"]["peakParallel"] > 1
            warm = d.save(source, cache=f"round-{n}", expectedSha256=result["sha256"], **opts)
            assert warm["stats"]["parts"] == warm["stats"]["cacheHits"]
            d.report("warm", warm)
            directory = Path(f"round-{n}") / ("pawket-" + result["revision"])
            part = next(directory.glob("*.part"))
            data = part.read_bytes()
            part.write_bytes(bytes([data[0] ^ 1]) + data[1:])
            recovered = d.save(source, cache=f"round-{n}", **opts)
            assert recovered["sha256"] == warm["sha256"]
            assert recovered["stats"]["cacheHits"] == recovered["stats"]["parts"] - 1
    d.save(Path("lists/show.mpd").resolve(), audio="ja")
    for name, lang in [("reset-ts.m3u8", None), ("reset.m3u8", "en")]:
        reset = d.save(Path(name).resolve(), audio=lang)
        checksums = ff("-i", reset["movie"], "-map", "0:v", "-f", "framemd5", "-")
        frames = [line.split(b",")[-1].strip() for line in checksums.splitlines()
                  if not line.startswith(b"#")]
        assert len(frames) == 96 and frames[:48] == frames[48:], name
    split = Path("split-clock.m3u8").resolve()
    split.write_text(Path("reset.m3u8").read_text().replace("reset-sound.m3u8", "en.m3u8"))
    d.request(split, error="unsupported")
    Path("locked.m3u8").write_text('#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI="secret"\n#EXT-X-ENDLIST\n')
    Path("locked.mpd").write_text('<MPD type="static"><Period><ContentProtection/></Period></MPD>')
    Path("locked.mp4").write_bytes(b"\x00\x00\x00\x08pssh")
    for suffix in ("mp4", "mpd", "m3u8"):
        d.request(Path("locked." + suffix).resolve(), error="protected")
    # A playable fragment alone is insufficient when the manifest promises more.
    short = Path("short.m3u8").resolve()
    short.write_text("#EXTM3U\n#EXTINF:4,\ntransport0.ts\n#EXT-X-ENDLIST\n")
    d.save(short, error="integrity")
    # The picture is intact. One playable AAC segment accounts for only
    # the first second, despite claiming to cover the complete rendition.
    truncated = Path("audio-truncated.m3u8").resolve()
    truncated.write_text('#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXT-X-MAP:URI="en-init.mp4"\n'
                         '#EXTINF:4,\nen0.m4s\n#EXT-X-ENDLIST\n')
    wrong_sound = Path("bad-sound.m3u8").resolve()
    wrong_sound.write_text(Path("main.m3u8").read_text().replace('URI="en.m3u8"', 'URI="audio-truncated.m3u8"'))
    d.save(wrong_sound, audio="en", error="integrity")
    truncated.write_text(truncated.read_text().replace("EXTINF:4", "EXTINF:1"))
    d.request(wrong_sound, audio="en", error="timing")
    # Moving just the first picture timestamp is never a legal way to
    # shorten the presentation. Both rendition clocks must be preserved.
    shifted = Path("shifted.mpd").resolve()
    shifted.write_text(Path("show.mpd").read_text().replace('<S t="0"', '<S t="36789"', 1))
    d.request(shifted, error="timing")
    Path("child").mkdir()
    Path("child/link.ts").symlink_to(Path("transport0.ts").resolve())
    for link in ("../transport0.ts", "link.ts", "https://example.com/file.ts"):
        bad = Path("child/escape.m3u8").resolve()
        bad.write_text("#EXTM3U\n#EXTINF:1,\n" + link + "\n#EXT-X-ENDLIST\n")
        d.request(bad, error="blocked")


def main():
    p = argparse.ArgumentParser()
    p.add_argument("--binary", type=Path, default=ROOT / "target/release/pawket-episode")
    p.add_argument("--fixture-binary", type=Path)
    p.add_argument("--rounds", type=int, default=1)
    p.add_argument("--hd", action="store_true", help="generate and verify full 1920x1080 frames")
    args = p.parse_args()
    assert 1 <= args.rounds <= 10
    binary = args.binary.resolve()
    bench = args.fixture_binary.resolve() if args.fixture_binary else None
    started = time.monotonic()
    with tempfile.TemporaryDirectory(prefix="pawket-episode-check-") as td:
        os.chdir(Path(td).resolve())
        height = 1080 if args.hd else 180
        fixtures(height)
        d = Driver(binary, height)
        local(d, args.rounds)
        if bench:
            from episode_loopback import verify
            net = Driver(bench, height, fixture=True)
            verify(net)
            d.checks += net.checks
        for name, rows in d.stats.items():
            print(name, "median ms", statistics.median(r["elapsedMs"] for r in rows))
        print("PASS", d.checks, "requests", f"{height}p", platform.machine(), platform.system(),
              f"{time.monotonic()-started:.2f}s")


if __name__ == "__main__":
    main()
