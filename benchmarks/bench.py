#!/usr/bin/env python3
"""Compare Pawket with yt-dlp on the same machine, with the same helpers.

    python3 benchmarks/bench.py --local --build     # offline: generated media on 127.0.0.1
    python3 benchmarks/bench.py --live              # public Creative Commons links

Measures program size, startup (`--version`, `--help`), looking a link up
without saving it, saving 128 kbps MP3 and saving 1080p MP4, each with wall
time, CPU and peak memory, and MiB/s for downloads. yt-dlp also runs with
`--downloader aria2c` when aria2c is installed. Other downloaders join the
jobs they can do when installed: aria2c alone, curl (one connection, the
baseline) and lux for plain files; vsd and N_m3u8DL-RE for HLS. Writes
results.json, results.md and results.csv to --output.

`--local` adds a large plain file (1 GiB) served at 50 and 500 Mbit/s per
connection and uncapped, and a kill-and-resume test: each tool is stopped
with Ctrl+C (SIGINT to its process group) once half the file has been
sent, started again in the same folder, and its file checked against the
file's SHA-256. `--live` adds the time until each tool has a playable
YouTube stream: until the first bytes of the 1080p video arrive.

`--local` needs no network. It generates its media with FFmpeg's test
sources and serves it from 127.0.0.1 with Range support. Pawket refuses
loopback addresses by design, so downloads use a build with the
`bench-fixtures` feature, which lets exactly that origin through (see
crates/pawket-core/src/fixture.rs); size and startup use the normal release
build. `--build` makes both.

Python 3.10+, standard library only. Live runs need macOS or Linux.
"""
from __future__ import annotations

import argparse
import csv
from dataclasses import dataclass, field
import datetime
import io
import json
import os
from pathlib import Path
import platform
import re
import shlex
import shutil
import signal
import statistics
import subprocess
import sys
import tempfile
import time
from typing import Any, Callable

HERE = Path(__file__).resolve().parent
ROOT = HERE.parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(ROOT / "scripts" / "resources"))
import fixtures  # noqa: E402
import measure  # noqa: E402

RUN_TIMEOUT_S = 900
# What a `bench-fixtures` build reads; see crates/pawket-core/src/fixture.rs.
FIXTURE_VARIABLE = "PAWKET_BENCH_FIXTURE_ORIGIN"
# A difference smaller than this is reported as a tie.
TIE = 0.15
MP3_KBPS = 128
# The selection Pawket's own `ytdlp-1080p` choice passes to yt-dlp, so both
# tools fetch the same streams.
YTDLP_1080P = ["-f", "bv*[height<=1080]+ba/b[height<=1080]", "-S", "res,vcodec:h264,acodec:aac",
               "--merge-output-format", "mp4"]
YTDLP_MP3 = ["-f", "ba/b", "-x", "--audio-format", "mp3", "--audio-quality", f"{MP3_KBPS}K"]


@dataclass(frozen=True)
class Case:
    """One job: look a link up, or save it as MP3 or 1080p MP4."""
    name: str
    label: str
    kind: str  # "inspect", "mp3" or "mp4"
    url: str
    pawket_format: str | None = None
    seconds: float | None = None  # The media's length, to check saved files.
    # yt-dlp's selection; None means the one matching `kind`. A plain file
    # has no height for yt-dlp to filter on, so it takes the default.
    ytdlp_args: tuple[str, ...] | None = None
    # "file" for a plain media file, "hls" for a playlist: which other
    # downloaders can take the job.
    transport: str = ""
    # A plain file saved as it is must match this exactly.
    sha256: str | None = None
    # Fewer measured runs, or warm-ups, than the rest of the suite.
    runs: int | None = None
    warmup: int | None = None


# Per-connection limits for the large file, in Mbit/s; None is uncapped.
BIG_RATES = (50, 500, None)


def size_text(count: int) -> str:
    return f"{count / measure.MIB / 1024:.0f} GiB" if count >= 1024 * measure.MIB else measure.mebibytes(count)


def big_cases(origin: str, media: dict[str, Any]) -> list[Case]:
    """The large file at each rate. A run at 50 Mbit/s on one connection takes
    about three minutes, so that job has 3 runs and no warm-up."""
    big = media["files"]["big.mp4"]
    cases = []
    for rate in BIG_RATES:
        name = f"big-{rate}mbit" if rate else "big-uncapped"
        where = f"{rate} Mbit/s per connection" if rate else "uncapped"
        cases.append(Case(name, f"{size_text(big['bytes'])} MP4 file, {where}", "mp4",
                          f"{origin}{f'/{rate}mbit' if rate else ''}/big.mp4", "original", media["big_seconds"], (),
                          transport="file", sha256=big["sha256"],
                          **({"runs": 3, "warmup": 0} if rate == 50 else {})))
    return cases


def local_cases(origin: str, media: dict[str, Any]) -> list[Case]:
    video_s, audio_s = media["video_seconds"], media["audio_seconds"]
    clip = media["files"]["clip-1080p.mp4"]
    clip_mib = clip["bytes"] / measure.MIB
    return [
        Case("inspect-file", "Look up a 1080p MP4 file", "inspect", f"{origin}/clip-1080p.mp4"),
        Case("inspect-hls", "Look up a 1080p HLS stream", "inspect", f"{origin}/hls/master.m3u8"),
        Case("mp3", f"MP3 {MP3_KBPS} kbps from {audio_s // 60}:{audio_s % 60:02d} of AAC", "mp3",
             f"{origin}/song.m4a", f"original-as-mp3-{MP3_KBPS}", audio_s),
        Case("mp3-quick", f"MP3 {MP3_KBPS} kbps, Pawket's quick MP3 (`--format mp3`)", "mp3",
             f"{origin}/song.m4a", "mp3", audio_s),
        Case("mp4-file", f"1080p MP4 file ({clip_mib:.0f} MiB)", "mp4", f"{origin}/clip-1080p.mp4",
             "original", video_s, (), transport="file", sha256=clip["sha256"]),
        Case("mp4-hls", "1080p MP4 from HLS, video and audio joined", "mp4",
             f"{origin}/hls/master.m3u8", "ytdlp-1080p", video_s, transport="hls"),
        *big_cases(origin, media),
    ]


# Blender's Caminandes 3: Llamigos on YouTube, and its Sintel trailer as a
# plain file from Blender's own server (both CC BY, Blender Foundation).
YOUTUBE = "https://www.youtube.com/watch?v=SkVqJ1SGeL0"
FILE = "https://download.blender.org/durian/trailer/sintel_trailer-1080p.mp4"
LIVE_CASES = [
    # Not equal work: Pawket reads the public player for a catalogue of
    # choices; `yt-dlp -J` also resolves every stream URL.
    Case("inspect-youtube", "YouTube catalogue look-up (Pawket lists choices, resolves no stream URL)",
         "inspect", YOUTUBE),
    # Equal work: both resolve a playable 1080p stream and start fetching it.
    Case("stream-youtube", "YouTube: until a playable 1080p stream is resolved (its first bytes arrive)",
         "stream", YOUTUBE, "ytdlp-1080p"),
    Case("inspect-file", "Look up a 1080p MP4 file", "inspect", FILE),
    Case("mp3-youtube", f"YouTube to MP3 {MP3_KBPS} kbps (2:30)", "mp3", YOUTUBE,
         f"ytdlp-mp3-{MP3_KBPS}", 150),
    Case("mp3-youtube-quick", f"YouTube to MP3 {MP3_KBPS} kbps, Pawket's quick MP3 (`--format mp3`)", "mp3",
         YOUTUBE, "mp3", 150),
    Case("mp4-youtube", "YouTube to 1080p MP4 (2:30, ~38 MiB)", "mp4", YOUTUBE, "ytdlp-1080p", 150),
    Case("mp4-file", "1080p MP4 file (0:52, 14 MiB)", "mp4", FILE, "original", 52, (), transport="file"),
]


@dataclass
class Setup:
    pawket: str  # The release build: size, startup and live jobs.
    jobs_pawket: str  # The build that runs jobs: the fixtures build with --local.
    ytdlp: str
    ffmpeg: str
    ffprobe: str
    aria2c: str | None
    hyperfine: str | None
    work: Path
    env: dict[str, str] = field(default_factory=dict)
    # An earlier Pawket, measured in the same rounds for a fair before/after.
    before: str | None = None
    jobs_before: str | None = None
    # Other downloaders, each left out when not installed.
    curl: str | None = None
    lux: str | None = None
    vsd: str | None = None
    nre: str | None = None
    # The --local fixture server, for connection and byte counts.
    server: Any = None


TOOLS = ["pawket", "pawket-before", "yt-dlp", "yt-dlp+aria2c", "aria2c", "curl", "lux", "vsd", "N_m3u8DL-RE"]
OTHER_TOOLS = ["aria2c", "curl", "lux", "vsd", "N_m3u8DL-RE"]
# What yt-dlp 2026.12.12 passes aria2c (yt_dlp/downloader/external.py), so
# aria2c alone does what it does under yt-dlp.
ARIA2C_FLAGS = ["--no-conf", "--auto-save-interval=10", "--console-log-level=warn", "--summary-interval=0",
                "--download-result=hide", "--http-accept-gzip=true", "--file-allocation=none", "-x16", "-j16",
                "-s16", "--min-split-size", "1M", "--allow-overwrite=true", "--always-resume=false",
                "--auto-file-renaming=false"]
# lux's documented way to fetch one file over several connections.
LUX_FLAGS = ["-m"]


def command(setup: Setup, tool: str, case: Case, folder: Path, resume: bool = False) -> list[str]:
    """`resume` asks a tool that can carry on from a partial file to do so;
    of these only curl needs asking."""
    name = case.url.rstrip("/").rsplit("/", 1)[-1]
    if tool == "curl":
        return [str(setup.curl), "-sS", "--fail", *(["-C", "-"] if resume else []), "-o", str(folder / name),
                case.url]
    if tool == "aria2c":
        return [str(setup.aria2c), *ARIA2C_FLAGS, "--dir", str(folder), "--out", name, "--", case.url]
    if tool == "lux":
        return [str(setup.lux), *LUX_FLAGS, "-o", str(folder), "-O", Path(name).stem, case.url]
    if tool == "vsd":
        # vsd joins the streams with the FFmpeg on PATH.
        return [str(setup.vsd), "save", case.url, "-o", str(folder / "video.mp4"), "-d", str(folder / ".streams"),
                "--color", "never", "-q"]
    if tool == "N_m3u8DL-RE":
        return [str(setup.nre), case.url, "--save-dir", str(folder), "--save-name", "video", "--tmp-dir",
                str(folder / ".tmp"), "--auto-select", "-M", "format=mp4", "--ffmpeg-binary-path", setup.ffmpeg,
                "--no-log", "--disable-update-check", "--no-ansi-color", "--log-level", "ERROR"]
    if tool in ("pawket", "pawket-before"):
        executable = setup.jobs_pawket if tool == "pawket" else str(setup.jobs_before)
        # Each Pawket keeps its own state folder, as an install has one.
        base = [executable, "--no-detect", "--no-yt-dlp-update", "--yt-dlp", setup.ytdlp,
                "--ffmpeg", setup.ffmpeg, "--yt-dlp-dir", str(setup.work / f"state-{tool}")]
        if case.kind == "inspect":
            return [*base, "inspect", case.url]
        return [*base, "get", case.url, "--format", str(case.pawket_format), "--output", str(folder)]
    base = [setup.ytdlp, "--ignore-config", "--no-warnings", "--no-playlist", "--no-progress",
            "--ffmpeg-location", setup.ffmpeg]
    if tool == "yt-dlp+aria2c":
        base += ["--downloader", str(setup.aria2c)]
    if case.kind == "inspect":
        return [*base, "-J", case.url]
    choice = case.ytdlp_args
    if choice is None:
        choice = tuple(YTDLP_MP3 if case.kind == "mp3" else YTDLP_1080P)
    return [*base, *choice, "-o", str(folder / "%(title).80B.%(ext)s"), case.url]


def tools_for(case: Case, setup: Setup) -> list[str]:
    """The tools that are installed and can do `case`."""
    installed = {"pawket-before": setup.jobs_before, "yt-dlp+aria2c": setup.aria2c, "aria2c": setup.aria2c,
                 "curl": setup.curl, "lux": setup.lux, "vsd": setup.vsd, "N_m3u8DL-RE": setup.nre}
    saves = case.kind in ("mp3", "mp4")
    plain_file = case.kind == "mp4" and case.transport == "file"
    playlist = case.kind == "mp4" and case.transport == "hls"
    fits = {"pawket": True, "yt-dlp": True,
            # `--format mp3` is new, so an earlier Pawket can't run that job.
            "pawket-before": case.pawket_format != "mp3",
            # aria2c only changes how files download, so it sits out look-ups.
            "yt-dlp+aria2c": saves, "aria2c": plain_file, "curl": plain_file, "lux": plain_file,
            "vsd": playlist, "N_m3u8DL-RE": playlist}
    return [tool for tool in TOOLS if fits[tool] and installed.get(tool, True)]


# --- Running and checking jobs ---------------------------------------------


def served(setup: Setup) -> tuple[int, int]:
    """Connections and body bytes the fixture server has handed out."""
    return setup.server.counts() if setup.server else (0, 0)


def run_job(setup: Setup, tool: str, case: Case, work: Path, logs: Path, tag: str,
            folder: Path | None = None, resume: bool = False) -> dict[str, Any]:
    """One timed run of `tool` on `case`, its output checked. `folder` is
    one the run should carry on in, and is removed afterwards all the same."""
    folder = folder or Path(tempfile.mkdtemp(prefix=f"{tool}-", dir=work))
    try:
        argv = command(setup, tool, case, folder, resume)
        time_argv = measure_prefix()
        connections, sent = served(setup)
        started = time.perf_counter()
        done = subprocess.run([*time_argv, *argv], cwd=folder, env=setup.env, stdin=subprocess.DEVNULL,
                              capture_output=True, timeout=RUN_TIMEOUT_S, start_new_session=True)
        wall = time.perf_counter() - started
        stderr = done.stderr.decode(errors="replace")
        usage = measure.parse_time(stderr)
        result: dict[str, Any] = {"wall_s": round(wall, 4), "cpu_s": round(usage.cpu_s, 4),
                                  "peak_rss_bytes": usage.peak_rss_bytes}
        if setup.server:
            now_connections, now_sent = served(setup)
            result["connections"], result["served_bytes"] = now_connections - connections, now_sent - sent
        problem = None
        if done.returncode != 0:
            problem = f"exit {done.returncode}"
        elif case.kind == "inspect":
            problem = check_answer(done.stdout)
            result["output_bytes"] = len(done.stdout)
        else:
            saved = [path for path in folder.rglob("*") if path.is_file()]
            problem = check_saved(setup.ffprobe, case, saved)
            result["output_bytes"] = sum(path.stat().st_size for path in saved)
        result["status"] = problem or "ok"
        if problem:
            log = logs / f"{case.name}-{tool}-{tag}.log"
            log.write_text(f"$ {shlex.join(argv)}\n\n{done.stdout.decode(errors='replace')[-4000:]}\n{stderr[-8000:]}")
            result["log"] = str(log)
        return result
    except subprocess.TimeoutExpired:
        return {"status": "timed out"}
    except (OSError, ValueError) as error:
        return {"status": f"not measured ({error})"}
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def measure_prefix() -> list[str]:
    if platform.system() == "Darwin":
        return ["/usr/bin/time", "-l"]
    if Path("/usr/bin/time").exists():
        return ["/usr/bin/time", "-v"]
    raise SystemExit("Needs /usr/bin/time (Debian/Ubuntu: apt install time).")


def check_answer(stdout: bytes) -> str | None:
    try:
        answer = json.loads(stdout)
    except ValueError:
        return "printed no JSON"
    return None if answer else "printed an empty answer"


def check_saved(ffprobe: str, case: Case, saved: list[Path]) -> str | None:
    """The one saved file must be the media that was asked for: the very
    same bytes, when they are known."""
    if len(saved) != 1:
        return f"saved {len(saved)} files"
    if case.sha256:
        return None if fixtures.sha256(saved[0]) == case.sha256 else "SHA-256 differs"
    try:
        probe = json.loads(subprocess.run(
            [ffprobe, "-v", "error", "-show_format", "-show_streams", "-of", "json", str(saved[0])],
            capture_output=True, check=True, timeout=60).stdout)
    except (subprocess.SubprocessError, ValueError):
        return "ffprobe couldn't read the file"
    return check_probe(case, probe)


def check_probe(case: Case, probe: dict[str, Any]) -> str | None:
    streams = probe.get("streams") or []
    container = probe.get("format") or {}
    audio = [s for s in streams if s.get("codec_type") == "audio"]
    video = [s for s in streams if s.get("codec_type") == "video"]
    try:
        duration = float(container.get("duration", "nan"))
    except ValueError:
        duration = float("nan")
    if case.seconds and not abs(duration - case.seconds) <= max(1.0, case.seconds * 0.02):
        return f"lasts {duration:.2f} s, expected {case.seconds} s"
    if case.kind == "mp3":
        if [s.get("codec_name") for s in audio] != ["mp3"] or video:
            return "not an MP3"
        kbps = float(audio[0].get("bit_rate") or container.get("bit_rate") or 0) / 1000
        if not abs(kbps - MP3_KBPS) <= MP3_KBPS * 0.1:
            return f"{kbps:.0f} kbps, expected {MP3_KBPS}"
        return None
    if "mp4" not in container.get("format_name", ""):
        return f"container {container.get('format_name')}, expected MP4"
    if [s.get("height") for s in video] != [1080] or not audio:
        return "expected one 1080p video track with sound"
    return None


def rounds_for(case: Case, runs: int, warmup: int) -> tuple[int, int]:
    """A case's own measured runs and warm-ups, never more than the suite's."""
    return (min(case.runs, runs) if case.runs else runs,
            warmup if case.warmup is None else min(case.warmup, warmup))


def measure_jobs(setup: Setup, cases: list[Case], runs: int, warmup: int, work: Path, logs: Path,
                 progress: Callable[[str], None]) -> dict[str, dict[str, Any]]:
    """Every case with every tool, `warmup` discarded rounds then `runs`
    measured ones (fewer where a case asks). Each round rotates which tool
    goes first."""
    collected: dict[str, dict[str, list[dict[str, Any]]]] = {}
    for round_number in range(warmup + runs):
        for case in cases:
            case_runs, case_warmup = rounds_for(case, runs, warmup)
            if round_number >= case_warmup + case_runs:
                continue
            measured = round_number >= case_warmup
            tag = f"round{round_number - case_warmup + 1}" if measured else f"warmup{round_number + 1}"
            order = tools_for(case, setup)
            shift = round_number % len(order)
            for tool in order[shift:] + order[:shift]:
                run = run_until_stream if case.kind == "stream" else run_job
                result = run(setup, tool, case, work, logs, tag)
                progress(f"{case.name:<16} {tool:<14} {tag:<8} {result['status']:<10} "
                         f"{result.get('wall_s', float('nan')):8.3f} s")
                if measured:
                    collected.setdefault(case.name, {}).setdefault(tool, []).append(result)
    return {case.name: {"label": case.label, "kind": case.kind, "url": case.url,
                        "pawket_format": case.pawket_format, "transport": case.transport,
                        "runs": rounds_for(case, runs, warmup)[0], "warmup": rounds_for(case, runs, warmup)[1],
                        "tools": {tool: summarise(found) for tool, found in collected.get(case.name, {}).items()}}
            for case in cases}


def stop(process: subprocess.Popen, grace: float = 15) -> None:
    """Ctrl+C for a run started in its own session: SIGINT to its whole
    process group, then SIGKILL if it hasn't gone in `grace` seconds."""
    for sent in (signal.SIGINT, signal.SIGKILL):
        try:
            os.killpg(process.pid, sent)
        except ProcessLookupError:
            pass
        try:
            process.wait(timeout=grace)
        except subprocess.TimeoutExpired:
            continue
        # Children that outlive the leader still hold the folder open.
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
        return


def first_media(folder: Path) -> Path | None:
    for path in folder.rglob("*"):
        try:
            if path.is_file() and path.stat().st_size > 0:
                return path
        except OSError:
            continue
    return None


def run_until_stream(setup: Setup, tool: str, case: Case, work: Path, logs: Path, tag: str) -> dict[str, Any]:
    """The time from starting a 1080p save until a file of media bytes
    appears: the tool has resolved a stream URL the site will serve. The run
    is then stopped. No CPU or memory: the run is cut short."""
    folder = Path(tempfile.mkdtemp(prefix=f"{tool}-", dir=work))
    log = logs / f"{case.name}-{tool}-{tag}.log"
    argv = command(setup, tool, case, folder)
    try:
        with log.open("wb") as errors:
            errors.write(f"$ {shlex.join(argv)}\n\n".encode())
            errors.flush()
            started = time.perf_counter()
            process = subprocess.Popen(argv, cwd=folder, env=setup.env, stdin=subprocess.DEVNULL,
                                       stdout=subprocess.DEVNULL, stderr=errors, start_new_session=True)
            found = None
            while found is None and process.poll() is None and time.perf_counter() - started < RUN_TIMEOUT_S:
                found = first_media(folder)
                if found is None:
                    time.sleep(0.01)
            wall = time.perf_counter() - started
            found = found or first_media(folder)
            exit_code = process.poll()
            stop(process)
        if found:
            log.unlink()
            return {"wall_s": round(wall, 4), "status": "ok", "first_file": found.name}
        status = "timed out" if exit_code is None else f"exit {exit_code}"
        return {"status": status, "log": str(log)}
    except OSError as error:
        return {"status": f"not measured ({error})"}
    finally:
        shutil.rmtree(folder, ignore_errors=True)


def resume_runs(setup: Setup, case: Case, size: int, rounds: int, work: Path, logs: Path,
                progress: Callable[[str], None]) -> dict[str, Any]:
    """Each tool stopped with Ctrl+C once half of `case`'s file has been
    sent, then run again in the same folder: the second run is timed and its
    file checked like any job, and the bytes sent across both runs show how
    much was fetched again."""
    collected: dict[str, list[dict[str, Any]]] = {}
    for round_number in range(rounds):
        order = tools_for(case, setup)
        shift = round_number % len(order)
        for tool in order[shift:] + order[:shift]:
            result = resume_once(setup, tool, case, size, work, logs, f"resume{round_number + 1}")
            share = result.get("fetched_bytes", 0) / size
            progress(f"{'resume':<16} {tool:<14} {round_number + 1:<8} {result['status']:<10} "
                     f"{result.get('wall_s', float('nan')):8.3f} s, {share:.2f}× the file sent")
            collected.setdefault(tool, []).append(result)
    tools = {}
    for tool, results in collected.items():
        summary = summarise(results)
        good = [r for r in results if r.get("status") == "ok"]
        if good:
            summary["median_fetched_bytes"] = statistics.median(r["fetched_bytes"] for r in good)
            summary["median_stopped_at_bytes"] = statistics.median(r["stopped_at_bytes"] for r in good)
        tools[tool] = summary
    return {"label": f"Stopped at half of the {case.label}, then run again", "url": case.url, "bytes": size,
            "signal": "SIGINT to the process group (Ctrl+C)", "runs": rounds, "tools": tools}


def resume_once(setup: Setup, tool: str, case: Case, size: int, work: Path, logs: Path,
                tag: str) -> dict[str, Any]:
    folder = Path(tempfile.mkdtemp(prefix=f"{tool}-", dir=work))
    argv = command(setup, tool, case, folder, resume=True)
    _, before = served(setup)
    try:
        process = subprocess.Popen(argv, cwd=folder, env=setup.env, stdin=subprocess.DEVNULL,
                                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, start_new_session=True)
    except OSError as error:
        shutil.rmtree(folder, ignore_errors=True)
        return {"status": f"not measured ({error})"}
    started = time.perf_counter()
    while process.poll() is None and served(setup)[1] - before < size // 2:
        if time.perf_counter() - started > RUN_TIMEOUT_S:
            break
        time.sleep(0.002)
    finished = process.poll() is not None
    stopped_at = served(setup)[1] - before
    stop(process)
    if finished:
        shutil.rmtree(folder, ignore_errors=True)
        return {"status": "ended before it was stopped"}
    result = run_job(setup, tool, case, work, logs, tag, folder=folder, resume=True)
    result["stopped_at_bytes"] = stopped_at
    result["fetched_bytes"] = served(setup)[1] - before
    return result


def summarise(results: list[dict[str, Any]]) -> dict[str, Any]:
    good = [result for result in results if result.get("status") == "ok"]
    summary: dict[str, Any] = {"runs": len(results), "succeeded": len(good),
                               "failures": sorted({r["status"] for r in results if r.get("status") != "ok"}),
                               "samples": [r.get("wall_s") for r in good]}
    if good:
        for key in ("wall_s", "cpu_s", "peak_rss_bytes", "output_bytes", "connections", "served_bytes"):
            values = [r[key] for r in good if r.get(key) is not None]
            if values:
                summary[f"median_{key}"] = statistics.median(values)
        walls = [r["wall_s"] for r in good]
        summary["min_wall_s"], summary["max_wall_s"] = min(walls), max(walls)
        if summary.get("median_output_bytes") and summary["median_wall_s"]:
            summary["mib_per_s"] = summary["median_output_bytes"] / measure.MIB / summary["median_wall_s"]
    logs = [r["log"] for r in results if r.get("log")]
    if logs:
        summary["logs"] = logs
    return summary


# --- Startup and size ------------------------------------------------------


def startup(setup: Setup, runs: int, warmup: int, work: Path) -> dict[str, Any]:
    """`--version` and `--help` for each program, with hyperfine when it is
    installed, then each one's peak memory for `--version`."""
    programs = {"pawket": setup.pawket, **({"pawket-before": setup.before} if setup.before else {}),
                "yt-dlp": setup.ytdlp}
    commands = {flag.strip("-"): {tool: [str(path), flag] for tool, path in programs.items()}
                for flag in ("--version", "--help")}
    found: dict[str, Any] = {"timer": "hyperfine" if setup.hyperfine else "bench.py"}
    for name, pair in commands.items():
        found[name] = (hyperfine(setup.hyperfine, pair, runs, warmup, work) if setup.hyperfine
                       else timed_loop(pair, runs, warmup))
    memory: dict[str, Any] = {}
    for tool, argv in commands["version"].items():
        peaks = []
        for _ in range(5):
            done = subprocess.run([*measure_prefix(), *argv], capture_output=True, timeout=60)
            peaks.append(measure.parse_time(done.stderr.decode(errors="replace")).peak_rss_bytes)
        memory[tool] = statistics.median(peaks)
    found["peak_rss_bytes"] = memory
    return found


def hyperfine(executable: str, pair: dict[str, list[str]], runs: int, warmup: int, work: Path) -> dict[str, Any]:
    export = work / "hyperfine.json"
    subprocess.run([executable, "--shell=none", "--style", "none", "--warmup", str(warmup), "--runs", str(runs),
                    "--export-json", str(export), *(shlex.join(argv) for argv in pair.values())],
                   check=True, stdout=subprocess.DEVNULL, timeout=600)
    rows = json.loads(export.read_text())["results"]
    return {tool: {key: row[key] for key in ("mean", "stddev", "median", "min", "max")}
            for tool, row in zip(pair, rows)}


def timed_loop(pair: dict[str, list[str]], runs: int, warmup: int) -> dict[str, Any]:
    """hyperfine's figures without hyperfine: each command run directly,
    output discarded, alternating which goes first."""
    samples: dict[str, list[float]] = {tool: [] for tool in pair}
    for round_number in range(warmup + runs):
        order = list(pair) if round_number % 2 else list(pair)[::-1]
        for tool in order:
            started = time.perf_counter()
            subprocess.run(pair[tool], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=True, timeout=60)
            if round_number >= warmup:
                samples[tool].append(time.perf_counter() - started)
    return {tool: {"mean": statistics.mean(values), "stddev": statistics.stdev(values) if len(values) > 1 else 0.0,
                   "median": statistics.median(values), "min": min(values), "max": max(values)}
            for tool, values in samples.items()}


def footprint(executable: str) -> dict[str, Any]:
    """What a program occupies on disk. A PyInstaller folder build counts
    its whole folder; a Python zipapp counts itself and notes Python."""
    path = Path(executable).resolve()
    if (path.parent / "_internal").is_dir():
        total = sum(p.stat().st_size for p in path.parent.rglob("*") if p.is_file())
        return {"bytes": total, "kind": "standalone build, Python included"}
    head = path.read_bytes()[:64]
    if head.startswith(b"#!") and b"python" in head:
        return {"bytes": path.stat().st_size, "kind": "Python zipapp, needs Python"}
    return {"bytes": path.stat().st_size, "kind": "single executable"}


# --- Describing the machine and tools ----------------------------------------


def first_line(argv: list[str]) -> str:
    try:
        done = subprocess.run(argv, capture_output=True, text=True, timeout=60)
    except (OSError, subprocess.SubprocessError):
        return "unknown"
    return ((done.stdout or done.stderr).strip().splitlines() or ["unknown"])[0]


def host() -> dict[str, Any]:
    described = {"os": platform.system(), "release": platform.release(), "machine": platform.machine(),
                 "cpu": platform.processor() or "unknown", "cores": os.cpu_count(), "python": platform.python_version()}
    if platform.system() == "Darwin":
        described["os_version"] = first_line(["sw_vers", "-productVersion"])
        described["cpu"] = first_line(["sysctl", "-n", "machdep.cpu.brand_string"])
        described["model"] = first_line(["sysctl", "-n", "hw.model"])
        memory = first_line(["sysctl", "-n", "hw.memsize"])
    else:
        memory = ""
        try:
            for line in Path("/proc/cpuinfo").read_text().splitlines():
                if line.startswith("model name"):
                    described["cpu"] = line.split(":", 1)[1].strip()
                    break
            for line in Path("/proc/meminfo").read_text().splitlines():
                if line.startswith("MemTotal:"):
                    memory = str(int(line.split()[1]) * 1024)
                    break
        except OSError:
            pass
    if memory.isdigit():
        described["memory_bytes"] = int(memory)
    return described


def tool_versions(setup: Setup) -> dict[str, Any]:
    versions: dict[str, Any] = {
        "pawket": {"version": first_line([setup.pawket, "--version"]), "path": setup.pawket,
                   **footprint(setup.pawket)},
        "yt-dlp": {"version": first_line([setup.ytdlp, "--version"]), "path": setup.ytdlp,
                   **footprint(setup.ytdlp)},
        "ffmpeg": {"version": first_line([setup.ffmpeg, "-version"]), "path": setup.ffmpeg},
    }
    if setup.before:
        versions["pawket-before"] = {"version": first_line([setup.before, "--version"]), "path": setup.before,
                                     **footprint(setup.before)}
    if setup.jobs_pawket != setup.pawket:
        versions["pawket-fixtures"] = {"version": first_line([setup.jobs_pawket, "--version"]),
                                       "path": setup.jobs_pawket, "features": ["bench-fixtures"]}
    if setup.aria2c:
        versions["aria2c"] = {"version": first_line([setup.aria2c, "--version"]), "path": setup.aria2c}
    for name, path in (("curl", setup.curl), ("lux", setup.lux), ("vsd", setup.vsd), ("N_m3u8DL-RE", setup.nre)):
        if path:
            versions[name] = {"version": first_line([path, "--version"]), "path": path}
    if setup.hyperfine:
        versions["hyperfine"] = {"version": first_line([setup.hyperfine, "--version"]), "path": setup.hyperfine}
    return versions


# --- Reports -----------------------------------------------------------------


def speed_ratio(ours: float | None, theirs: float | None) -> float | None:
    """How many times faster Pawket was: theirs / ours."""
    if not ours or not theirs:
        return None
    return theirs / ours


def verdict(ratio: float | None, less: str = "faster", more: str = "slower") -> str:
    if ratio is None:
        return "–"
    if ratio >= 1 + TIE:
        return f"**{ratio:.1f}× {less}**" if ratio >= 1.95 else f"**{ratio:.2f}× {less}**"
    if ratio <= 1 / (1 + TIE):
        return f"{1 / ratio:.2f}× {more}"
    return f"tie ({ratio:.2f}×)"


def gibibytes(count: int | None) -> str:
    return "unknown" if not count else f"{count / measure.MIB / 1024:.0f} GiB"


def ms(value: float | None) -> str:
    if value is None:
        return "–"
    return f"{value * 1000:.1f} ms" if value < 1 else f"{value:.2f} s"


def cpu(value: float | None) -> str:
    # /usr/bin/time counts CPU time in 10 ms steps.
    return "under 10 ms" if value == 0 else ms(value)


def version_number(line: str) -> str:
    """`8.7.1` from `curl 8.7.1 (x86_64-apple-darwin25.0) libcurl/8.7.1 …`."""
    found = re.search(r"\d+\.\d+(?:\.\d+)?", line)
    return found.group(0) if found else line


def rate_cell(summary: dict[str, Any]) -> str:
    rate = summary.get("mib_per_s")
    if not rate:
        return "–"
    return f"{rate:.1f}" if rate < 100 else f"{rate:.0f}"


def spread_cell(summary: dict[str, Any], fastest: float | None) -> str:
    """The median wall time with the fastest and slowest runs, in bold when
    it is the fastest median."""
    if not summary.get("succeeded"):
        return job_cell(summary)
    cell = f"{ms(summary['median_wall_s'])} ({ms(summary['min_wall_s'])}–{ms(summary['max_wall_s'])})"
    return f"**{cell}**" if summary["median_wall_s"] == fastest else cell


def every_tool_table(results: dict[str, Any]) -> list[str]:
    downloads = [job for job in results["jobs"].values() if job.get("kind") == "mp4" and job.get("transport")]
    if not downloads:
        return []
    lines = ["", "Every tool on the downloads it can do. Wall time is the median (fastest–slowest run); MiB/s is "
             "the saved file's size over that median. Connections are those the local server accepted in a "
             "median run. **Bold** is the fastest median in each job:", "",
             "| Job | Tool | Wall time | MiB/s | CPU | Peak memory | Connections | Runs ok |",
             "| --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |"]
    for job in downloads:
        fastest = min((summary["median_wall_s"] for summary in job["tools"].values() if summary.get("succeeded")),
                      default=None)
        for tool, summary in job["tools"].items():
            connections = summary.get("median_connections")
            lines.append(f"| {job['label']} | {tool} | {spread_cell(summary, fastest)} | {rate_cell(summary)} | "
                         f"{job_cell(summary, 'median_cpu_s', cpu)} | "
                         f"{job_cell(summary, 'median_peak_rss_bytes', measure.mebibytes)} | "
                         f"{'–' if connections is None else f'{connections:g}'} | "
                         f"{summary['succeeded']}/{summary['runs']} |")
    return lines


def resume_table(resume: dict[str, Any] | None) -> list[str]:
    if not resume:
        return []
    size = resume["bytes"]
    lines = ["", f"Kill and resume, {size_text(size)} file at {resume['url'].split('/')[-2]}: each tool got "
             f"{resume['signal']} once half the file had been sent, then ran again in the same folder, and the "
             "file it saved was checked against the original's SHA-256. *Sent in all* counts the body bytes the "
             "server sent across both runs: 1.00× means nothing was fetched twice, 1.50× that the second run "
             f"started again from zero. Medians of {resume['runs']} rounds:", "",
             "| Tool | Stopped at | Sent in all | Second run | SHA-256 matched |",
             "| --- | ---: | ---: | ---: | --- |"]
    for tool, summary in resume["tools"].items():
        ok = summary.get("succeeded")
        stopped = f"{summary['median_stopped_at_bytes'] / size:.0%}" if ok else "–"
        sent = f"{summary['median_fetched_bytes'] / size:.2f}×" if ok else "–"
        failures = summary.get("failures") or []
        matched = f"{summary['succeeded']}/{summary['runs']}" + (f" ({', '.join(failures)})" if failures else "")
        lines.append(f"| {tool} | {stopped} | {sent} | {ms(summary.get('median_wall_s')) if ok else '–'} | "
                     f"{matched} |")
    return lines


def startup_cell(row: dict[str, Any] | None) -> str:
    if not row:
        return "–"
    return f"{ms(row['mean'])} ± {ms(row['stddev'])}"


def job_cell(summary: dict[str, Any] | None, key: str = "median_wall_s", fmt: Callable = ms) -> str:
    if not summary:
        return "–"
    if not summary.get("succeeded"):
        return f"failed ({', '.join(summary.get('failures') or ['no runs'])})"
    cell = fmt(summary.get(key))
    if summary["succeeded"] < summary["runs"]:
        cell += f" ({summary['succeeded']}/{summary['runs']} ok)"
    return cell


def report(results: dict[str, Any], baseline: dict[str, Any] | None = None) -> str:
    """The Markdown results table. An earlier Pawket measured in the same
    rounds (`--pawket-before`), or a `baseline` results.json, adds a
    "pawket before" column."""
    tools, machine = results["tools"], results["host"]
    has_aria2c = "aria2c" in tools
    if baseline is not None:
        old_tools, old_start = baseline["tools"].get("pawket", {}), baseline.get("startup", {})
        old_jobs = {name: job["tools"].get("pawket") for name, job in baseline.get("jobs", {}).items()}
        old_name = "pawket"
    else:
        old_tools, old_start = tools.get("pawket-before", {}), results.get("startup", {})
        old_jobs = {name: job["tools"].get("pawket-before") for name, job in results["jobs"].items()}
        old_name = "pawket-before"
    before = bool(old_tools)
    columns = ["Measurement", *(["pawket before"] if before else []), "pawket", "yt-dlp",
               *(["yt-dlp + aria2c"] if has_aria2c else []), "pawket vs yt-dlp"]
    versions = f"{tools['pawket']['version']}" + (f" (before: {old_tools['version']})" if before else "")
    settings = results["settings"]
    lines = [
        f"**{results['mode']}** run, {results['measured_at'][:10]}. "
        f"{machine.get('model', machine['machine'])}, {machine['cpu']}, {machine['cores']} cores, "
        f"{gibibytes(machine.get('memory_bytes'))} RAM, "
        f"{'macOS' if machine['os'] == 'Darwin' else machine['os']} {machine.get('os_version', machine['release'])}. "
        f"{versions}, yt-dlp {tools['yt-dlp']['version']} ({tools['yt-dlp']['kind']}), "
        f"{tools['ffmpeg']['version'].split(' Copyright')[0]}"
        + (f", {tools['aria2c']['version']}" if has_aria2c else "")
        + "".join(f", {name} {version_number(tools[name]['version'])}" for name in OTHER_TOOLS
                  if name in tools and name != "aria2c") + ". "
        f"Jobs: median of {settings['runs']} runs after {settings['warmup']} warm-up round(s), "
        "tools interleaved, unless a row says otherwise; "
        f"startup: {results['startup']['timer']}, {settings['startup_runs']} runs after "
        f"{settings['startup_warmup']} warm-ups (mean ± σ).",
        "",
        "| " + " | ".join(columns) + " |",
        "| " + " | ".join(["---"] + ["---:"] * (len(columns) - 2) + ["---"]) + " |",
    ]

    def row(label: str, ours: str, theirs: str, aria: str, compare: str, old: str = "–") -> None:
        cells = [label, *([old] if before else []), ours, theirs, *([aria] if has_aria2c else []), compare]
        lines.append("| " + " | ".join(cells) + " |")

    size_p, size_y = tools["pawket"]["bytes"], tools["yt-dlp"]["bytes"]
    row("Program on disk", measure.mebibytes(size_p), measure.mebibytes(size_y), "–",
        verdict(speed_ratio(size_p, size_y), "smaller", "larger"), measure.mebibytes(old_tools.get("bytes")))
    start = results["startup"]
    for name, label in (("version", "Start: `--version`"), ("help", "Start: `--help`")):
        timed = start.get(name, {})
        row(label, startup_cell(timed.get("pawket")), startup_cell(timed.get("yt-dlp")), "–",
            verdict(speed_ratio((timed.get("pawket") or {}).get("mean"), (timed.get("yt-dlp") or {}).get("mean"))),
            startup_cell((old_start.get(name) or {}).get(old_name)))
    peaks = start.get("peak_rss_bytes", {})
    row("Peak memory: `--version`", measure.mebibytes(peaks.get("pawket")), measure.mebibytes(peaks.get("yt-dlp")),
        "–", verdict(speed_ratio(peaks.get("pawket"), peaks.get("yt-dlp")), "less", "more"),
        measure.mebibytes((old_start.get("peak_rss_bytes") or {}).get(old_name)))
    for name, job in results["jobs"].items():
        by_tool = job["tools"]
        ours, theirs = by_tool.get("pawket"), by_tool.get("yt-dlp")
        row(job["label"], job_cell(ours), job_cell(theirs), job_cell(by_tool.get("yt-dlp+aria2c")),
            verdict(speed_ratio((ours or {}).get("median_wall_s"), (theirs or {}).get("median_wall_s"))),
            job_cell(old_jobs.get(name)))
    lines += ["", "Peak memory is the largest single process in each job (for Pawket, often the yt-dlp "
              "or FFmpeg it runs); CPU covers the whole process tree:", "",
              "| Job | pawket memory | yt-dlp memory | pawket CPU | yt-dlp CPU |",
              "| --- | ---: | ---: | ---: | ---: |"]
    for job in results["jobs"].values():
        if job.get("kind") == "stream":
            continue  # Those runs are cut short.
        ours, theirs = job["tools"].get("pawket"), job["tools"].get("yt-dlp")
        lines.append(f"| {job['label']} | {job_cell(ours, 'median_peak_rss_bytes', measure.mebibytes)} | "
                     f"{job_cell(theirs, 'median_peak_rss_bytes', measure.mebibytes)} | "
                     f"{job_cell(ours, 'median_cpu_s', cpu)} | {job_cell(theirs, 'median_cpu_s', cpu)} |")
    lines += every_tool_table(results) + resume_table(results.get("resume"))
    return "\n".join(lines) + "\n"


# --- Entry point -------------------------------------------------------------


CSV_COLUMNS = ["mode", "measured_at", "measurement", "label", "kind", "url", "tool", "runs", "succeeded",
               "median_s", "mean_s", "stddev_s", "min_s", "max_s", "cpu_s", "peak_rss_bytes", "bytes",
               "samples_s", "failures", "mib_per_s", "connections", "served_bytes", "stopped_at_bytes",
               "fetched_bytes"]


def csv_text(results: dict[str, Any]) -> str:
    """Every figure in a results.json, one row per measurement and tool.

    Program size and startup rows come first, then each job: its median
    wall time, CPU and peak memory, the median size of what it printed or
    saved (`bytes`), and every measured run's wall time in `samples_s`.
    Times are seconds, sizes bytes; an empty cell was not measured.
    """
    out = io.StringIO()
    writer = csv.DictWriter(out, CSV_COLUMNS, lineterminator="\n")
    writer.writeheader()
    base = {"mode": results.get("mode", ""), "measured_at": results.get("measured_at", "")}
    tools = results.get("tools", {})
    for tool, details in tools.items():
        if "bytes" in details:
            writer.writerow({**base, "measurement": "program-size", "label": "Program on disk",
                             "kind": "footprint", "tool": tool, "bytes": details["bytes"]})
    startup_rows = results.get("startup", {})
    for command, label in (("version", "Start: --version"), ("help", "Start: --help")):
        for tool, row in startup_rows.get(command, {}).items():
            writer.writerow({**base, "measurement": f"startup-{command}", "label": label, "kind": "startup",
                             "tool": tool, "median_s": row.get("median"), "mean_s": row.get("mean"),
                             "stddev_s": row.get("stddev"), "min_s": row.get("min"), "max_s": row.get("max")})
    for tool, peak in startup_rows.get("peak_rss_bytes", {}).items():
        writer.writerow({**base, "measurement": "startup-version-memory", "label": "Peak memory: --version",
                         "kind": "startup", "tool": tool, "peak_rss_bytes": peak})
    for name, job in results.get("jobs", {}).items():
        for tool, summary in job.get("tools", {}).items():
            writer.writerow({
                **base, "measurement": name, "label": job.get("label", ""), "kind": job.get("kind", ""),
                "url": job.get("url", ""), "tool": tool, "runs": summary.get("runs"),
                "succeeded": summary.get("succeeded"), "median_s": summary.get("median_wall_s"),
                "min_s": summary.get("min_wall_s"), "max_s": summary.get("max_wall_s"),
                "cpu_s": summary.get("median_cpu_s"), "peak_rss_bytes": summary.get("median_peak_rss_bytes"),
                "bytes": summary.get("median_output_bytes"),
                "samples_s": " ".join(str(sample) for sample in summary.get("samples", [])),
                "failures": " | ".join(str(failure) for failure in summary.get("failures", [])),
                "mib_per_s": summary.get("mib_per_s"), "connections": summary.get("median_connections"),
                "served_bytes": summary.get("median_served_bytes"),
            })
    resume = results.get("resume")
    for tool, summary in (resume or {}).get("tools", {}).items():
        writer.writerow({
            **base, "measurement": "resume", "label": resume.get("label", ""), "kind": "resume",
            "url": resume.get("url", ""), "tool": tool, "runs": summary.get("runs"),
            "succeeded": summary.get("succeeded"), "median_s": summary.get("median_wall_s"),
            "min_s": summary.get("min_wall_s"), "max_s": summary.get("max_wall_s"),
            "cpu_s": summary.get("median_cpu_s"), "peak_rss_bytes": summary.get("median_peak_rss_bytes"),
            "bytes": resume.get("bytes"),
            "samples_s": " ".join(str(sample) for sample in summary.get("samples", [])),
            "failures": " | ".join(str(failure) for failure in summary.get("failures", [])),
            "stopped_at_bytes": summary.get("median_stopped_at_bytes"),
            "fetched_bytes": summary.get("median_fetched_bytes"),
        })
    return out.getvalue()


def build(features: bool) -> str:
    argv = ["cargo", "build", "--release", "--locked", "-p", "pawket"]
    target = ROOT / "target"
    if features:
        target = ROOT / "target" / "bench"
        argv += ["--features", "bench-fixtures", "--target-dir", str(target)]
    print("$", shlex.join(argv), flush=True)
    subprocess.run(argv, cwd=ROOT, check=True)
    return str(target / "release" / ("pawket.exe" if os.name == "nt" else "pawket"))


def find(name: str, given: str | None) -> str | None:
    found = shutil.which(given or name)
    return str(Path(found).resolve()) if found else None


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--local", action="store_true", help="Offline: generated media served from 127.0.0.1.")
    mode.add_argument("--live", action="store_true", help="Public Creative Commons links.")
    mode.add_argument("--report", type=Path, metavar="RESULTS", help="Print the table for a results.json.")
    mode.add_argument("--csv", type=Path, metavar="RESULTS", help="Print a results.json as CSV.")
    parser.add_argument("--baseline", type=Path, metavar="RESULTS",
                        help="An earlier results.json to show as a 'pawket before' column.")
    parser.add_argument("--build", action="store_true", help="Build the release (and fixtures) binaries first.")
    parser.add_argument("--pawket", help="Release build. Default: target/release/pawket.")
    parser.add_argument("--pawket-fixtures", help="--local job build. Default: target/bench/release/pawket.")
    parser.add_argument("--pawket-before", help="An earlier release build to measure in the same rounds.")
    parser.add_argument("--pawket-fixtures-before", help="Its bench-fixtures build, for --local.")
    parser.add_argument("--yt-dlp", dest="ytdlp", help="Default: yt-dlp on PATH.")
    parser.add_argument("--ffmpeg", help="Default: ffmpeg on PATH. Both tools use it.")
    parser.add_argument("--ffprobe", help="Default: ffprobe beside FFmpeg, else on PATH.")
    parser.add_argument("--aria2c", help="Default: aria2c on PATH, when installed.")
    parser.add_argument("--no-aria2c", action="store_true", help="Leave out aria2c, alone and under yt-dlp.")
    parser.add_argument("--curl", help="Default: curl on PATH.")
    parser.add_argument("--lux", help="Default: lux on PATH, when installed.")
    parser.add_argument("--vsd", help="Default: vsd on PATH, when installed.")
    parser.add_argument("--n-m3u8dl-re", dest="nre", help="Default: N_m3u8DL-RE on PATH, when installed.")
    parser.add_argument("--leave-out", default="", metavar="TOOLS",
                        help=f"Comma-separated tools to leave out: {', '.join(OTHER_TOOLS)}.")
    parser.add_argument("--hyperfine", help="Default: hyperfine on PATH, when installed.")
    parser.add_argument("--runs", type=int, default=5, help="Measured runs per job (default 5).")
    parser.add_argument("--warmup", type=int, default=1, help="Discarded warm-up rounds (default 1).")
    parser.add_argument("--startup-runs", type=int, default=20)
    parser.add_argument("--startup-warmup", type=int, default=3)
    parser.add_argument("--only", help="Comma-separated job names to run, e.g. mp3,mp4-hls; `resume` is the "
                                       "kill-and-resume test.")
    parser.add_argument("--smoke", action="store_true",
                        help="Seconds-long media and one run of everything, to check the harness (CI).")
    parser.add_argument("--fixtures", type=Path, default=HERE / ".fixtures", help="Where --local media is kept.")
    parser.add_argument("--output", type=Path, help="Default: benchmarks/out/<mode>-<time>.")
    args = parser.parse_args(argv)
    if not (args.local or args.live or args.report or args.csv):
        parser.error("choose --local, --live, --report or --csv")
    if args.smoke:
        args.runs, args.warmup, args.startup_runs, args.startup_warmup = 1, 0, 3, 1
    if args.runs < 1 or args.warmup < 0 or args.startup_runs < 2:
        parser.error("--runs must be 1 or more, --warmup 0 or more and --startup-runs 2 or more")
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.report:
        baseline = json.loads(args.baseline.read_text()) if args.baseline else None
        print(report(json.loads(args.report.read_text()), baseline), end="")
        return 0
    if args.csv:
        print(csv_text(json.loads(args.csv.read_text())), end="")
        return 0
    if os.name == "nt":
        raise SystemExit("bench.py measures with /usr/bin/time; run it on macOS or Linux.")
    mode = "local" if args.local else "live"
    pawket = args.pawket or (build(False) if args.build else str(ROOT / "target/release/pawket"))
    jobs_pawket = pawket
    if args.local:
        jobs_pawket = args.pawket_fixtures or (build(True) if args.build else str(ROOT / "target/bench/release/pawket"))
    ffmpeg = find("ffmpeg", args.ffmpeg)
    ffprobe = find("ffprobe", args.ffprobe or (str(Path(ffmpeg).with_name("ffprobe")) if ffmpeg else None))
    ytdlp = find("yt-dlp", args.ytdlp)
    missing = [name for name, path in (("pawket", pawket), ("pawket fixtures build", jobs_pawket))
               if not Path(path).is_file()]
    missing += [name for name, path in (("ffmpeg", ffmpeg), ("ffprobe", ffprobe), ("yt-dlp", ytdlp)) if not path]
    if missing:
        raise SystemExit(f"Missing: {', '.join(missing)}. Add --build to build Pawket; install FFmpeg and yt-dlp.")
    left_out = set(filter(None, args.leave_out.split(",")))
    unknown = left_out - set(OTHER_TOOLS)
    if unknown:
        raise SystemExit(f"--leave-out: unknown {', '.join(sorted(unknown))}")
    aria2c = None if args.no_aria2c or "aria2c" in left_out else find("aria2c", args.aria2c)
    others = {name: None if name in left_out else find(name, given)
              for name, given in (("curl", args.curl), ("lux", args.lux), ("vsd", args.vsd),
                                  ("N_m3u8DL-RE", args.nre))}
    hyperfine_path = find("hyperfine", args.hyperfine)
    output = args.output or HERE / "out" / f"{mode}-{datetime.datetime.now():%Y%m%d-%H%M%S}"
    output.mkdir(parents=True, exist_ok=True)
    logs = output / "logs"
    logs.mkdir(exist_ok=True)

    with tempfile.TemporaryDirectory(prefix="pawket-bench-") as scratch:
        work = Path(scratch)
        env = {key: value for key, value in os.environ.items() if not key.startswith("PAWKET_")}
        setup = Setup(str(Path(pawket).resolve()), str(Path(jobs_pawket).resolve()), str(ytdlp), str(ffmpeg),
                      str(ffprobe), aria2c, hyperfine_path, work, env)
        setup.curl, setup.lux, setup.vsd, setup.nre = (others["curl"], others["lux"], others["vsd"],
                                                       others["N_m3u8DL-RE"])
        if args.pawket_before:
            setup.before = str(Path(args.pawket_before).resolve())
            setup.jobs_before = str(Path(args.pawket_fixtures_before or args.pawket_before).resolve())
        results: dict[str, Any] = {
            "mode": mode, "measured_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
            "host": host(), "tools": tool_versions(setup),
            "settings": {"runs": args.runs, "warmup": args.warmup, "startup_runs": args.startup_runs,
                         "startup_warmup": args.startup_warmup, "smoke": args.smoke,
                         "pawket_flags": ["--no-detect", "--no-yt-dlp-update", "--yt-dlp-dir <scratch>"],
                         "ytdlp_flags": ["--ignore-config", "--no-warnings", "--no-playlist", "--no-progress"],
                         "other_flags": {"aria2c": ARIA2C_FLAGS, "curl": ["-sS", "--fail"], "lux": LUX_FLAGS,
                                         "vsd": ["save", "-o <file>", "-d <folder>"],
                                         "N_m3u8DL-RE": ["--auto-select", "-M", "format=mp4"]}},
        }
        print(f"Startup: {results['tools'].get('hyperfine', {}).get('version', 'bench.py timer')}", flush=True)
        results["startup"] = startup(setup, args.startup_runs, args.startup_warmup, work)
        server = None
        try:
            if args.local:
                media = fixtures.ensure(args.fixtures, setup.ffmpeg, fixtures.SMOKE if args.smoke else fixtures.FULL)
                server = fixtures.FixtureServer(Path(media["folder"])).__enter__()
                setup.server = server
                setup.env[FIXTURE_VARIABLE] = server.origin
                results["fixtures"] = {key: value for key, value in media.items() if key != "folder"}
                cases = local_cases(server.origin, media)
            else:
                cases = LIVE_CASES
            if args.only:
                wanted = set(args.only.split(","))
                cases = [case for case in cases if case.name in wanted]
            results["jobs"] = measure_jobs(setup, cases, args.runs, args.warmup, work, logs,
                                           lambda line: print(line, flush=True))
            if args.local and (not args.only or "resume" in args.only.split(",")):
                # 50 Mbit/s for the seconds-long smoke file, so there is a half to stop at.
                wanted = "big-50mbit" if args.smoke else "big-500mbit"
                case = next(case for case in big_cases(server.origin, media) if case.name == wanted)
                results["resume"] = resume_runs(setup, case, media["files"]["big.mp4"]["bytes"], min(3, args.runs),
                                                work, logs, lambda line: print(line, flush=True))
        finally:
            if server:
                server.__exit__(None, None, None)
    (output / "results.json").write_text(json.dumps(results, indent=2) + "\n")
    text = report(results)
    (output / "results.md").write_text(text)
    (output / "results.csv").write_text(csv_text(results))
    print(f"\n{text}\nWrote {output / 'results.json'}, results.md and results.csv")
    failed = [f"{name}/{tool}" for name, job in results["jobs"].items()
              for tool, summary in job["tools"].items() if summary["succeeded"] < summary["runs"]]
    failed += [f"resume/{tool}" for tool, summary in results.get("resume", {}).get("tools", {}).items()
               if summary["succeeded"] < summary["runs"]]
    if failed:
        print(f"Some runs failed: {', '.join(failed)}. Logs are in {logs}.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
