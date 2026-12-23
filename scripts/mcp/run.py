#!/usr/bin/env python3
"""Live check of Pawket's agent tools through a real MCP client session.

Starts `pawket mcp` over stdio, as an agent client does, and checks:
  - the nine tools and the limits pawket_capabilities reports;
  - pawket_download with want=video|audio|image on real public links, and
    that each returned artifact matches the saved file (size, SHA-256, and
    length, picture and sound measured independently with ffprobe);
  - pawket_download_batch: results in order, one bad link not stopping the
    others;
  - pawket_ingest: a captioned link as text alone, then read again from its
    manifest; pictures of a link without captions; and, with --whisper and
    --whisper-model, speech written down on this computer;
  - a cancelled download: it stops, its save is given back and its bytes count;
  - limits set on the command line: allowed sites, read-only, saves per
    session and links per batch.

Saved files go to a temporary folder that is removed afterwards.
Exit codes: 0 all passed, 1 a check failed, 2 the run couldn't start.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any, Callable

PROTOCOL = "2025-11-25"
VIDEO = "https://x.com/elonmusk/status/1585341984679469056"
PHOTO = "https://x.com/NASAWebb/status/1546621080298835970"
DIRECT_VIDEO = "https://www.w3schools.com/html/mov_bbb.mp4"
DIRECT_AUDIO = "https://www.w3schools.com/html/horse.mp3"
NO_MEDIA = "https://www.iana.org/help/example-domains"
# Redirects to upload.wikimedia.org, which isn't commons.wikimedia.org.
REDIRECT = "https://commons.wikimedia.org/wiki/Special:FilePath/Example.ogg"
TOOLS = ["pawket_capabilities", "pawket_clip", "pawket_download", "pawket_download_batch",
         "pawket_frame", "pawket_ingest", "pawket_inspect", "pawket_thumbnail", "pawket_transcript"]
# "Me at the zoo": uploaded English and German captions.
CAPTIONED = "https://www.youtube.com/watch?v=jNQXAC9IVRw"
# 11 seconds of a 1961 speech, without captions.
SPEECH = "https://raw.githubusercontent.com/ggml-org/whisper.cpp/master/samples/jfk.wav"
# Films of 372 and 256 MB, far from saved when the check cancels them. Pawket
# downloads the first itself and leaves the second to yt-dlp.
LARGE = "https://download.blender.org/demo/movies/ToS/tears_of_steel_720p.mov"
LARGE_YTDLP = "https://archive.org/download/DuckandC1951/DuckandC1951.mpeg"
CALL_TIMEOUT = 180.0


class McpSession:
    """A minimal MCP client over a child process's stdin and stdout."""

    def __init__(self, command: list[str]) -> None:
        self.process = subprocess.Popen(
            command, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE
        )
        self.next_id = 0
        reply = self.request("initialize", {
            "protocolVersion": PROTOCOL,
            "capabilities": {},
            "clientInfo": {"name": "pawket-mcp-check", "version": "1"},
        })
        if reply.get("protocolVersion") != PROTOCOL:
            raise RuntimeError(f"unexpected protocol: {reply}")
        self.send({"jsonrpc": "2.0", "method": "notifications/initialized"})

    def send(self, message: dict[str, Any]) -> None:
        assert self.process.stdin is not None
        self.process.stdin.write((json.dumps(message) + "\n").encode())
        self.process.stdin.flush()

    def request(self, method: str, params: dict[str, Any]) -> dict[str, Any]:
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": method, "params": params})
        assert self.process.stdout is not None
        while True:
            line = self.process.stdout.readline()
            if not line:
                raise RuntimeError(f"pawket mcp closed the session: {self.stderr()}")
            message = json.loads(line)
            if message.get("id") == self.next_id:
                if "error" in message:
                    raise RuntimeError(f"{method} failed: {message['error']}")
                return message["result"]

    def call(self, tool: str, arguments: dict[str, Any]) -> tuple[bool, dict[str, Any]]:
        """Call a tool; returns (is_error, structured content)."""
        result = self.request("tools/call", {"name": tool, "arguments": arguments})
        return bool(result.get("isError")), result.get("structuredContent") or {}

    def start(self, tool: str, arguments: dict[str, Any]) -> int:
        """Call a tool without waiting for its answer."""
        self.next_id += 1
        self.send({"jsonrpc": "2.0", "id": self.next_id, "method": "tools/call",
                   "params": {"name": tool, "arguments": arguments}})
        return self.next_id

    def cancel(self, call: int) -> None:
        self.send({"jsonrpc": "2.0", "method": "notifications/cancelled", "params": {"requestId": call}})

    def stderr(self) -> str:
        if self.process.poll() is None:
            return ""
        assert self.process.stderr is not None
        return self.process.stderr.read().decode(errors="replace")[-2000:]

    def close(self) -> int:
        if self.process.stdin:
            self.process.stdin.close()
        try:
            return self.process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            return self.process.wait()


def probe(ffprobe: str, path: str) -> dict[str, Any]:
    output = subprocess.check_output([
        ffprobe, "-v", "error", "-of", "json", "-show_entries",
        "format=duration:stream=codec_type,width,height:stream_disposition=attached_pic", path,
    ], timeout=60)
    data = json.loads(output)
    streams = data.get("streams", [])
    picture = next((s for s in streams if s.get("codec_type") == "video"
                    and not s.get("disposition", {}).get("attached_pic")), {})
    duration = data.get("format", {}).get("duration")
    return {
        "width": picture.get("width"),
        "height": picture.get("height"),
        "has_audio": any(s.get("codec_type") == "audio" for s in streams),
        "duration_ms": round(float(duration) * 1000) if duration not in (None, "N/A") else None,
    }


def artifact_problems(artifact: dict[str, Any], kind: str, ffprobe: str) -> list[str]:
    """Differences between an artifact and the file it describes."""
    path = Path(artifact["path"])
    if not path.is_file():
        return [f"no file at {path}"]
    problems = []
    data = path.read_bytes()
    if artifact["bytes"] != len(data):
        problems.append(f"bytes {artifact['bytes']} but the file has {len(data)}")
    if artifact["sha256"] != hashlib.sha256(data).hexdigest():
        problems.append("sha256 does not match the file")
    if artifact["kind"] != kind:
        problems.append(f"kind {artifact['kind']}, expected {kind}")
    if not artifact.get("measured"):
        problems.append("not measured, though ffprobe is available")
    actual = probe(ffprobe, str(path))
    for field in ("width", "height", "has_audio"):
        if artifact.get(field) != actual[field]:
            problems.append(f"{field} {artifact.get(field)!r}, ffprobe says {actual[field]!r}")
    if actual["duration_ms"] and abs((artifact.get("duration_ms") or 0) - actual["duration_ms"]) > 50:
        problems.append(f"duration_ms {artifact.get('duration_ms')}, ffprobe says {actual['duration_ms']}")
    return problems


class Checks:
    def __init__(self) -> None:
        self.results: list[tuple[str, bool, str]] = []

    def check(self, name: str, run: Callable[[], list[str]]) -> None:
        try:
            problems = run()
        except Exception as error:  # A crashed check is a failed check, not a lost run.
            problems = [f"{type(error).__name__}: {error}"]
        self.results.append((name, not problems, "; ".join(problems)))
        print(f"{'pass' if not problems else 'FAIL'}: {name}" + (f" ({'; '.join(problems)})" if problems else ""),
              flush=True)

    def failed(self) -> int:
        return sum(not ok for _, ok, _ in self.results)


def expect_error(session: McpSession, tool: str, arguments: dict[str, Any], code: str) -> list[str]:
    is_error, content = session.call(tool, arguments)
    actual = content.get("error", {}).get("code")
    return [] if is_error and actual == code else [f"expected error {code}, got {actual or content}"]


def run_checks(args: argparse.Namespace, output: Path) -> Checks:
    base = [args.pawket, "--no-detect", "--ffmpeg", args.ffmpeg]
    if args.yt_dlp:
        base += ["--yt-dlp", args.yt_dlp]
    if args.whisper:
        base += ["--whisper", args.whisper, "--whisper-model", args.whisper_model]
    checks = Checks()
    session = McpSession([*base, "mcp", "--output", str(output / "open")])
    try:
        open_checks(checks, session, args.ffprobe, bool(args.yt_dlp))
        ingest_checks(checks, session, output / "open", bool(args.yt_dlp), bool(args.whisper))
    finally:
        session.close()
    limits = ["--allow-site", "x.com", "--allow-site", "w3schools.com", "--allow-site", "commons.wikimedia.org",
              "--max-saves", "1", "--max-batch", "2"]
    limited = McpSession([*base, "mcp", "--output", str(output / "limited"), *limits])
    try:
        limited_checks(checks, limited)
    finally:
        limited.close()
    cancelling = McpSession([*base, "mcp", "--output", str(output / "cancelled")])
    try:
        checks.check("A cancelled download stops, gives back its save and counts its bytes",
                     lambda: cancelled_download(cancelling, output / "cancelled", LARGE))
        if args.yt_dlp:
            checks.check("So does one that yt-dlp works on",
                         lambda: cancelled_download(cancelling, output / "cancelled", LARGE_YTDLP))
    finally:
        cancelling.close()
    checks.check("A site setting that isn't a site name stops startup", lambda: bad_site_stops(base, output))
    read_only = McpSession([*base, "mcp", "--output", str(output / "read-only"), "--read-only"])
    try:
        checks.check("Read-only server refuses saves", lambda: expect_error(
            read_only, "pawket_download", {"url": DIRECT_AUDIO}, "read_only"))
        checks.check("Read-only server refuses to ingest a link", lambda: expect_error(
            read_only, "pawket_ingest", {"url": DIRECT_VIDEO}, "read_only"))
        checks.check("Read-only server still inspects", lambda: [] if not read_only.call(
            "pawket_inspect", {"url": DIRECT_AUDIO})[0] else ["inspect failed"])
        if args.yt_dlp:
            checks.check("Read-only server still reads transcripts", lambda: [] if not read_only.call(
                "pawket_transcript", {"url": CAPTIONED})[0] else ["transcript failed"])
    finally:
        read_only.close()
    return checks


def cancelled_download(session: McpSession, output: Path, url: str) -> list[str]:
    def used() -> dict[str, int]:
        return session.call("pawket_capabilities", {})[1]["limits"]["used"]

    def on_disk() -> int:
        """Bytes in the folder and in the hidden folders yt-dlp works in."""
        total = 0
        for path in output.rglob("*"):
            try:
                total += path.stat().st_blocks * 512
            except FileNotFoundError:
                pass
        return total

    before, there = used(), on_disk()
    call = session.start("pawket_download", {"url": url})
    deadline = time.monotonic() + 30
    while on_disk() < there + 8_000_000:
        if time.monotonic() > deadline:
            return ["nothing was downloaded in 30 seconds"]
        time.sleep(0.05)
    session.cancel(call)
    time.sleep(1)
    counted, size = used(), on_disk()
    time.sleep(1)
    problems = [] if on_disk() == size else ["it went on downloading"]
    if counted["saves"] != 0 or counted["bytes"] < before["bytes"] + 1_000_000:
        problems.append(f"counted {counted} after {before}, with {size} bytes on disk")
    shown = [path.name for path in output.iterdir() if not path.name.startswith(".")]
    return problems + ([f"left {shown}"] if shown else [])


def bad_site_stops(base: list[str], output: Path) -> list[str]:
    finished = subprocess.run([*base, "mcp", "--output", str(output / "bad"), "--allow-site", "*."],
                              stdin=subprocess.DEVNULL, capture_output=True, timeout=30, check=False)
    if finished.returncode == 0 or b"not a site name" not in finished.stderr:
        return [f"exit {finished.returncode}: {finished.stderr.decode(errors='replace')[-200:]}"]
    return []


def open_checks(checks: Checks, session: McpSession, ffprobe: str, has_ytdlp: bool) -> None:
    def tools() -> list[str]:
        names = sorted(tool["name"] for tool in session.request("tools/list", {})["tools"])
        return [] if names == TOOLS else [f"tools are {names}"]

    def capabilities() -> list[str]:
        _, report = session.call("pawket_capabilities", {})
        limits = report.get("limits", {})
        expected = {"allowed_sites": [], "read_only": False, "max_batch": 10,
                    "used": {"saves": 0, "bytes": 0}, "can_measure_files": True}
        return [f"{key} is {limits.get(key)!r}" for key, value in expected.items() if limits.get(key) != value]

    saved: dict[str, dict[str, Any]] = {}

    def want(url: str, wanted: str) -> list[str]:
        is_error, content = session.call("pawket_download", {"url": url, "want": wanted})
        if is_error:
            return [f"save failed: {content}"]
        saved[url] = content
        return artifact_problems(content, wanted, ffprobe)

    def batch() -> list[str]:
        items = [{"url": DIRECT_VIDEO, "want": "video"}, {"url": NO_MEDIA}, {"url": DIRECT_AUDIO}]
        is_error, content = session.call("pawket_download_batch", {"items": items})
        if is_error:
            return [f"batch failed: {content}"]
        problems = []
        if (content.get("saved"), content.get("failed")) != (2, 1):
            problems.append(f"saved {content.get('saved')}, failed {content.get('failed')}")
        results = content.get("results", [])
        if [item.get("url") for item in results] != [item["url"] for item in items]:
            problems.append("results are not in the order given")
        if len(results) == 3:
            problems += artifact_problems(results[0]["artifact"], "video", ffprobe)
            problems += artifact_problems(results[2]["artifact"], "audio", ffprobe)
            if results[1].get("ok") or not results[1].get("error", {}).get("code"):
                problems.append(f"the page without media was not a coded error: {results[1]}")
        return problems

    def used() -> list[str]:
        _, report = session.call("pawket_capabilities", {})
        saves = report.get("limits", {}).get("used", {}).get("saves")
        return [] if saves == 5 else [f"used saves is {saves}, expected 5"]

    checks.check("Nine tools are listed", tools)
    checks.check("Capabilities report the default limits", capabilities)
    checks.check("want=video on an X post saves a measured video with sound", lambda: want(VIDEO, "video"))
    checks.check("want=image on an X post saves the photo", lambda: want(PHOTO, "image"))
    checks.check("want=audio on a direct MP3 saves measured audio", lambda: want(DIRECT_AUDIO, "audio"))
    checks.check("A batch saves in order and reports the bad link", batch)
    checks.check("Capabilities count the session's saves", used)
    edit_checks(checks, session, ffprobe, saved)
    if has_ytdlp:
        transcript_checks(checks, session)


def transcript_checks(checks: Checks, session: McpSession) -> None:
    def english() -> list[str]:
        is_error, content = session.call("pawket_transcript", {"url": CAPTIONED, "lang": "en", "timed": True})
        if is_error:
            return [f"transcript failed: {content}"]
        problems = []
        if "elephants" not in content.get("text", "") or "really long trunks" not in content.get("text", ""):
            problems.append(f"unexpected text: {content.get('text', '')[:120]!r}")
        if len(content.get("segments", [])) < 4 or content.get("automatic") is not False:
            problems.append(f"{len(content.get('segments', []))} segments, automatic={content.get('automatic')}")
        if not {"en", "de"} <= {track.get("lang") for track in content.get("available", [])}:
            problems.append(f"available is {content.get('available')}")
        first = (content.get("segments") or [{}])[0]
        if first.get("start_ms") != 1200:
            problems.append(f"first segment starts at {first.get('start_ms')}, expected 1200")
        return problems

    def later_page() -> list[str]:
        is_error, content = session.call("pawket_transcript", {"url": CAPTIONED, "from_ms": 7000, "timed": True})
        if is_error:
            return [f"transcript failed: {content}"]
        starts = [segment["start_ms"] for segment in content.get("segments", [])]
        problems = [] if starts and min(starts) >= 7000 else [f"segments start at {starts[:3]}"]
        if "elephants" in content.get("text", ""):
            problems.append("text from before 7000 ms came back")
        plain, _ = session.call("pawket_transcript", {"url": CAPTIONED})[1], None
        # YouTube doesn't say which language is spoken in this one.
        if plain.get("lang") != "en":
            problems.append(f"the default captions are {plain.get('lang')}, not English")
        if "segments" in plain:
            problems.append("segments came back without timed")
        return problems

    def missing_language() -> list[str]:
        is_error, content = session.call("pawket_transcript", {"url": CAPTIONED, "lang": "ja"})
        message = content.get("error", {}).get("message", "")
        if not is_error or content["error"].get("code") != "no_captions" or "en" not in message:
            return [f"expected no_captions naming the available languages, got {content}"]
        return []

    checks.check("A YouTube transcript has the uploaded English captions", english)
    checks.check("A transcript can start later and leaves out timings unless asked", later_page)
    checks.check("A missing language lists the available ones", missing_language)
    checks.check("A file without captions says so", lambda: expect_error(
        session, "pawket_transcript", {"url": DIRECT_AUDIO}, "no_captions"))


def ingest_checks(checks: Checks, session: McpSession, output: Path, has_ytdlp: bool, has_whisper: bool) -> None:
    def words(content: dict[str, Any]) -> str:
        return " ".join(chunk["text"] for chunk in content.get("chunks", []))

    def codes(content: dict[str, Any]) -> list[str]:
        return [warning["code"] for warning in content.get("warnings", [])]

    def captions() -> list[str]:
        before = {path.name for path in output.iterdir()}
        is_error, content = session.call("pawket_ingest", {"url": CAPTIONED, "lang": "en", "max_frames": 0})
        if is_error:
            return [f"ingest failed: {content}"]
        problems = []
        if "elephants" not in words(content) or "really long trunks" not in words(content):
            problems.append(f"unexpected text: {words(content)[:120]!r}")
        if content["transcript"] != {"origin": "captions", "lang": "en", "model": None}:
            problems.append(f"transcript is {content['transcript']}")
        new = {path.name for path in output.iterdir()} - before
        if new != {content["manifest"]}:
            problems.append(f"new files are {sorted(new)}")
        is_error, again = session.call("pawket_ingest", {"manifest": content["manifest"]})
        if is_error or again != content:
            problems.append(f"the manifest reads as {again}")
        return problems

    def pictures() -> list[str]:
        is_error, content = session.call("pawket_ingest", {"url": DIRECT_VIDEO, "max_frames": 4})
        if is_error:
            return [f"ingest failed: {content}"]
        problems = []
        times = [frame["at_ms"] for frame in content["frames"]]
        if len(times) != 4 or times[0] != 0 or min(b - a for a, b in zip(times, times[1:])) < 2000:
            problems.append(f"pictures are at {times}")
        for frame in content["frames"]:
            if not (output / frame["filename"]).read_bytes().startswith(b"\xff\xd8\xff"):
                problems.append(f"{frame['filename']} is not a JPEG")
        # The clip has birdsong and music, and nobody speaks.
        expected = {"no_speech"} if has_whisper else {"speech_unavailable"}
        if content["transcript"] is None and set(codes(content)) != expected:
            problems.append(f"warnings are {codes(content)}")
        if list(output.glob(".pawket-part-*")):
            problems.append("temporary files were left behind")
        return problems

    def speech() -> list[str]:
        if not has_whisper:
            return expect_error(session, "pawket_ingest", {"url": SPEECH}, "speech_unavailable")
        is_error, content = session.call("pawket_ingest", {"url": SPEECH})
        if is_error:
            return [f"ingest failed: {content}"]
        problems = [] if "country can do for you" in words(content) else [f"unexpected text: {words(content)!r}"]
        if (content.get("transcript") or {}).get("origin") != "speech":
            problems.append(f"transcript is {content.get('transcript')}")
        return problems

    if has_ytdlp:
        checks.check("Ingest gives a captioned video as text, downloads no media, and reads it again", captions)
    checks.check("Ingest takes pictures of a video without captions", pictures)
    checks.check("Ingest writes down speech" if has_whisper else "Ingest says what speech needs", speech)


def edit_checks(checks: Checks, session: McpSession, ffprobe: str, saved: dict[str, dict[str, Any]]) -> None:
    def made(tool: str, arguments: dict[str, Any], kind: str, length_ms: int | None = None) -> list[str]:
        is_error, content = session.call(tool, arguments)
        if is_error:
            return [f"{tool} failed: {content}"]
        problems = artifact_problems(content, kind, ffprobe)
        duration = probe(ffprobe, content["path"])["duration_ms"]
        if length_ms is not None and (duration is None or abs(duration - length_ms) > 150):
            problems.append(f"the clip is {duration} ms long, expected {length_ms}")
        if "file" in arguments and (content.get("derived_from") or {}).get("file") != arguments["file"]:
            problems.append(f"derived_from is {content.get('derived_from')}")
        return problems

    def from_saved(url: str) -> str:
        if url not in saved:
            raise RuntimeError("the save this check needs failed earlier")
        return saved[url]["filename"]

    checks.check("A thumbnail of an X video is a measured picture", lambda: made(
        "pawket_thumbnail", {"url": VIDEO}, "image"))
    checks.check("A frame of a saved video is a JPEG of the same size", lambda: made(
        "pawket_frame", {"file": from_saved(VIDEO), "at_ms": 3000}, "image"))
    checks.check("A clip of a saved video is a 2-second video with sound", lambda: made(
        "pawket_clip", {"file": from_saved(VIDEO), "start_ms": 1000, "end_ms": 3000}, "video", 2000))
    # The MP3 is 1.55 s long.
    checks.check("A clip of a saved MP3 is a 1-second MP3", lambda: made(
        "pawket_clip", {"file": from_saved(DIRECT_AUDIO), "start_ms": 200, "end_ms": 1200}, "audio", 1000))
    checks.check("A frame past the end is refused", lambda: expect_error(
        session, "pawket_frame", {"file": from_saved(VIDEO), "at_ms": 3_600_000}, "invalid_request"))
    checks.check("A file outside the output folder is refused", lambda: expect_error(
        session, "pawket_clip", {"file": "../../etc/passwd", "start_ms": 0, "end_ms": 1000}, "file_not_found"))


def limited_checks(checks: Checks, session: McpSession) -> None:
    checks.check("A site outside the list is refused", lambda: expect_error(
        session, "pawket_inspect", {"url": NO_MEDIA}, "site_not_allowed"))
    checks.check("A redirect to a site outside the list is refused", lambda: expect_error(
        session, "pawket_inspect", {"url": REDIRECT}, "site_not_allowed"))
    checks.check("A batch over the limit is refused", lambda: expect_error(
        session, "pawket_download_batch", {"items": [{"url": DIRECT_AUDIO}] * 3}, "batch_too_large"))

    def budget() -> list[str]:
        is_error, content = session.call("pawket_download", {"url": DIRECT_AUDIO})
        if is_error:
            return [f"first save failed: {content}"]
        return expect_error(session, "pawket_download", {"url": DIRECT_VIDEO}, "budget_exhausted")

    checks.check("The session stops at its save limit", budget)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pawket", default="target/release/pawket")
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--yt-dlp", default="", help="optional; the checks don't need it")
    parser.add_argument("--whisper", default="", help="optional: whisper-cli, to check speech; needs --whisper-model")
    parser.add_argument("--whisper-model", default="", help="a whisper.cpp model file")
    args = parser.parse_args()
    if bool(args.whisper) != bool(args.whisper_model):
        parser.error("--whisper and --whisper-model go together")
    # Pawket takes tool paths, not names to look up.
    for tool in ("pawket", "ffmpeg", "ffprobe", "yt_dlp", "whisper"):
        value = getattr(args, tool)
        if value:
            found = shutil.which(value)
            if not found:
                print(f"The MCP check could not run: {value} was not found", file=sys.stderr)
                return 2
            setattr(args, tool, str(Path(found).resolve()))
    try:
        with tempfile.TemporaryDirectory(prefix="pawket-mcp-") as directory:
            checks = run_checks(args, Path(directory))
    except (OSError, RuntimeError) as error:
        print(f"The MCP check could not run: {error}", file=sys.stderr)
        return 2
    total = len(checks.results)
    print(f"{total - checks.failed()} of {total} checks passed.")
    return 1 if checks.failed() else 0


if __name__ == "__main__":
    sys.exit(main())
