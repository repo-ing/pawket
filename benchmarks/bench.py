#!/usr/bin/env python3
"""Compare Pawket with yt-dlp on the same machine, with the same helpers.

    python3 benchmarks/bench.py --local --build     # offline: generated media on 127.0.0.1
    python3 benchmarks/bench.py --live              # public Creative Commons links

Measures program size, startup (`--version`, `--help`), looking a link up
without saving it, saving 128 kbps MP3 and saving 1080p MP4, each with wall
time, CPU and peak memory. yt-dlp also runs with `--downloader aria2c` when
aria2c is installed. Writes results.json, results.md and results.csv to
--output.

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
import shlex
import shutil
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


def local_cases(origin: str, media: dict[str, Any]) -> list[Case]:
    video_s, audio_s = media["video_seconds"], media["audio_seconds"]
    clip_mib = media["files"]["clip-1080p.mp4"]["bytes"] / measure.MIB
    return [
        Case("inspect-file", "Look up a 1080p MP4 file", "inspect", f"{origin}/clip-1080p.mp4"),
        Case("inspect-hls", "Look up a 1080p HLS stream", "inspect", f"{origin}/hls/master.m3u8"),
        Case("mp3", f"MP3 {MP3_KBPS} kbps from {audio_s // 60}:{audio_s % 60:02d} of AAC", "mp3",
             f"{origin}/song.m4a", f"original-as-mp3-{MP3_KBPS}", audio_s),
        Case("mp3-quick", f"MP3 {MP3_KBPS} kbps, Pawket's quick MP3 (`--format mp3`)", "mp3",
             f"{origin}/song.m4a", "mp3", audio_s),
        Case("mp4-file", f"1080p MP4 file ({clip_mib:.0f} MiB)", "mp4", f"{origin}/clip-1080p.mp4",
             "original", video_s, ()),
        Case("mp4-hls", "1080p MP4 from HLS, video and audio joined", "mp4",
             f"{origin}/hls/master.m3u8", "ytdlp-1080p", video_s),
    ]


# Blender's Caminandes 3: Llamigos on YouTube, and its Sintel trailer as a
# plain file from Blender's own server (both CC BY, Blender Foundation).
YOUTUBE = "https://www.youtube.com/watch?v=SkVqJ1SGeL0"
FILE = "https://download.blender.org/durian/trailer/sintel_trailer-1080p.mp4"
LIVE_CASES = [
    Case("inspect-youtube", "Look up a YouTube video", "inspect", YOUTUBE),
    Case("inspect-file", "Look up a 1080p MP4 file", "inspect", FILE),
    Case("mp3-youtube", f"YouTube to MP3 {MP3_KBPS} kbps (2:30)", "mp3", YOUTUBE,
         f"ytdlp-mp3-{MP3_KBPS}", 150),
    Case("mp3-youtube-quick", f"YouTube to MP3 {MP3_KBPS} kbps, Pawket's quick MP3 (`--format mp3`)", "mp3",
         YOUTUBE, "mp3", 150),
    Case("mp4-youtube", "YouTube to 1080p MP4 (2:30, ~38 MiB)", "mp4", YOUTUBE, "ytdlp-1080p", 150),
    Case("mp4-file", "1080p MP4 file (0:52, 14 MiB)", "mp4", FILE, "original", 52, ()),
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


TOOLS = ["pawket", "pawket-before", "yt-dlp", "yt-dlp+aria2c"]


def command(setup: Setup, tool: str, case: Case, folder: Path) -> list[str]:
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
    # aria2c only changes how files download, so it sits out look-ups.
    skip = set()
    if setup.aria2c is None or case.kind == "inspect":
        skip.add("yt-dlp+aria2c")
    # `--format mp3` is new, so an earlier Pawket can't run that job.
    if setup.jobs_before is None or case.pawket_format == "mp3":
        skip.add("pawket-before")
    return [tool for tool in TOOLS if tool not in skip]


# --- Running and checking jobs ---------------------------------------------


def run_job(setup: Setup, tool: str, case: Case, work: Path, logs: Path, tag: str) -> dict[str, Any]:
    folder = Path(tempfile.mkdtemp(prefix=f"{tool}-", dir=work))
    try:
        argv = command(setup, tool, case, folder)
        time_argv = measure_prefix()
        started = time.perf_counter()
        done = subprocess.run([*time_argv, *argv], cwd=folder, env=setup.env, stdin=subprocess.DEVNULL,
                              capture_output=True, timeout=RUN_TIMEOUT_S, start_new_session=True)
        wall = time.perf_counter() - started
        stderr = done.stderr.decode(errors="replace")
        usage = measure.parse_time(stderr)
        result: dict[str, Any] = {"wall_s": round(wall, 4), "cpu_s": round(usage.cpu_s, 4),
                                  "peak_rss_bytes": usage.peak_rss_bytes}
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
    """The one saved file must be the media that was asked for."""
    if len(saved) != 1:
        return f"saved {len(saved)} files"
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


def measure_jobs(setup: Setup, cases: list[Case], runs: int, warmup: int, work: Path, logs: Path,
                 progress: Callable[[str], None]) -> dict[str, dict[str, Any]]:
    """Every case with every tool, `warmup` discarded rounds then `runs`
    measured ones. Each round rotates which tool goes first."""
    collected: dict[str, dict[str, list[dict[str, Any]]]] = {}
    for round_number in range(warmup + runs):
        measured = round_number >= warmup
        tag = f"round{round_number - warmup + 1}" if measured else f"warmup{round_number + 1}"
        for case in cases:
            order = tools_for(case, setup)
            shift = round_number % len(order)
            for tool in order[shift:] + order[:shift]:
                result = run_job(setup, tool, case, work, logs, tag)
                progress(f"{case.name:<16} {tool:<14} {tag:<8} {result['status']:<10} "
                         f"{result.get('wall_s', float('nan')):8.3f} s")
                if measured:
                    collected.setdefault(case.name, {}).setdefault(tool, []).append(result)
    return {case.name: {"label": case.label, "kind": case.kind, "url": case.url,
                        "pawket_format": case.pawket_format,
                        "tools": {tool: summarise(found) for tool, found in collected.get(case.name, {}).items()}}
            for case in cases}


def summarise(results: list[dict[str, Any]]) -> dict[str, Any]:
    good = [result for result in results if result.get("status") == "ok"]
    summary: dict[str, Any] = {"runs": len(results), "succeeded": len(good),
                               "failures": sorted({r["status"] for r in results if r.get("status") != "ok"}),
                               "samples": [r.get("wall_s") for r in good]}
    if good:
        for key in ("wall_s", "cpu_s", "peak_rss_bytes", "output_bytes"):
            values = [r[key] for r in good if r.get(key) is not None]
            if values:
                summary[f"median_{key}"] = statistics.median(values)
        walls = [r["wall_s"] for r in good]
        summary["min_wall_s"], summary["max_wall_s"] = min(walls), max(walls)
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
        + (f", {tools['aria2c']['version']}" if has_aria2c else "") + ". "
        f"Jobs: median of {settings['runs']} runs after {settings['warmup']} warm-up round(s), "
        "tools interleaved; "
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
        ours, theirs = job["tools"].get("pawket"), job["tools"].get("yt-dlp")
        lines.append(f"| {job['label']} | {job_cell(ours, 'median_peak_rss_bytes', measure.mebibytes)} | "
                     f"{job_cell(theirs, 'median_peak_rss_bytes', measure.mebibytes)} | "
                     f"{job_cell(ours, 'median_cpu_s', cpu)} | {job_cell(theirs, 'median_cpu_s', cpu)} |")
    return "\n".join(lines) + "\n"


# --- Entry point -------------------------------------------------------------


CSV_COLUMNS = ["mode", "measured_at", "measurement", "label", "kind", "url", "tool", "runs", "succeeded",
               "median_s", "mean_s", "stddev_s", "min_s", "max_s", "cpu_s", "peak_rss_bytes", "bytes",
               "samples_s", "failures"]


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
    parser.add_argument("--no-aria2c", action="store_true", help="Leave out yt-dlp + aria2c.")
    parser.add_argument("--hyperfine", help="Default: hyperfine on PATH, when installed.")
    parser.add_argument("--runs", type=int, default=5, help="Measured runs per job (default 5).")
    parser.add_argument("--warmup", type=int, default=1, help="Discarded warm-up rounds (default 1).")
    parser.add_argument("--startup-runs", type=int, default=20)
    parser.add_argument("--startup-warmup", type=int, default=3)
    parser.add_argument("--only", help="Comma-separated job names to run, e.g. mp3,mp4-hls.")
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
    aria2c = None if args.no_aria2c else find("aria2c", args.aria2c)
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
        if args.pawket_before:
            setup.before = str(Path(args.pawket_before).resolve())
            setup.jobs_before = str(Path(args.pawket_fixtures_before or args.pawket_before).resolve())
        results: dict[str, Any] = {
            "mode": mode, "measured_at": datetime.datetime.now(datetime.timezone.utc).isoformat(timespec="seconds"),
            "host": host(), "tools": tool_versions(setup),
            "settings": {"runs": args.runs, "warmup": args.warmup, "startup_runs": args.startup_runs,
                         "startup_warmup": args.startup_warmup, "smoke": args.smoke,
                         "pawket_flags": ["--no-detect", "--no-yt-dlp-update", "--yt-dlp-dir <scratch>"],
                         "ytdlp_flags": ["--ignore-config", "--no-warnings", "--no-playlist", "--no-progress"]},
        }
        print(f"Startup: {results['tools'].get('hyperfine', {}).get('version', 'bench.py timer')}", flush=True)
        results["startup"] = startup(setup, args.startup_runs, args.startup_warmup, work)
        server = None
        try:
            if args.local:
                media = fixtures.ensure(args.fixtures, setup.ffmpeg, fixtures.SMOKE if args.smoke else fixtures.FULL)
                server = fixtures.FixtureServer(Path(media["folder"])).__enter__()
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
    if failed:
        print(f"Some runs failed: {', '.join(failed)}. Logs are in {logs}.", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
