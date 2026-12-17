#!/usr/bin/env python3
"""Measure what Pawket costs to run, next to yt-dlp doing the same jobs.

Each tool looks up and saves three kinds of link and starts once; Pawket
also runs without yt-dlp on the links it handles itself. Figures: program
size, time, CPU (the steadiest stand-in for energy), peak memory, and what
each job produced; then an idle server's memory, CPU and, on macOS, energy
impact. One warm-up round is discarded; the order alternates each round.
Writes results.json after every round, and resources.md at the end.

    python3 scripts/resources/run.py --pawket target/release/pawket \\
        --yt-dlp "$(command -v yt-dlp)" --network "home broadband" --output /tmp/pawket-resources
"""
from __future__ import annotations

import argparse
from collections.abc import Callable
from dataclasses import dataclass
import datetime
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure  # noqa: E402
import report  # noqa: E402

LINKS = {
    "direct-mp3": "https://www.w3schools.com/html/horse.mp3",
    "x-video": "https://x.com/elonmusk/status/1585341984679469056",
    "youtube": "https://www.youtube.com/watch?v=jNQXAC9IVRw",
}
# What Pawket saves from YouTube by default (H.264 and AAC in MP4, at the
# highest resolution); yt-dlp is asked for the same so both save one file.
SAME_FORMAT = {"youtube": ["-f", "bv*+ba/b", "-S", "res,vcodec:h264,acodec:aac",
                           "--merge-output-format", "mp4"]}
STARTUP: tuple[str, str | None] = ("startup", None)
JOBS: list[tuple[str, str | None]] = [STARTUP, *(
    (kind, name) for name in LINKS for kind in ("look-up", "save"))]
# Links Pawket handles itself, measured again with no yt-dlp configured.
ALONE = {"direct-mp3"}
RUN_TIMEOUT_S = 300
READY_TIMEOUT_S = 60
IDLE_SETTLE_S = 5
READY = re.compile(r"Pawket is ready at http://127\.0\.0\.1:\d+")
Summaries = dict[str, dict[str, dict[str, Any]]]


@dataclass(frozen=True)
class Tools:
    pawket: str
    ytdlp: str
    ffmpeg: str
    # Pawket's own folder, as a normal install has one: it remembers that
    # yt-dlp ran, so one-off commands needn't ask its version each time.
    state: str = ""

    def pawket_base(self, with_ytdlp: bool = True) -> list[str]:
        base = [self.pawket, "--no-detect", "--no-yt-dlp-update", "--ffmpeg", self.ffmpeg]
        if self.state:
            base += ["--yt-dlp-dir", self.state]
        return [*base, "--yt-dlp", self.ytdlp] if with_ytdlp else base

    def command(self, tool: str, kind: str, name: str | None, folder: Path) -> list[str]:
        if kind == "startup" or name is None:
            return [self.ytdlp if tool == "yt-dlp" else self.pawket, "--version"]
        link = LINKS[name]
        if tool == "yt-dlp":
            base = [self.ytdlp, "--ignore-config", "--no-warnings", "--no-playlist",
                    "--ffmpeg-location", self.ffmpeg]
            if kind == "look-up":
                return [*base, "-J", link]
            return [*base, *SAME_FORMAT.get(name, []),
                    "-o", str(folder / "%(title).80B.%(ext)s"), link]
        base = self.pawket_base(with_ytdlp=tool == "pawket")
        if kind == "look-up":
            return [*base, "inspect", link]
        return [*base, "get", link, "-o", str(folder)]


def time_command() -> list[str]:
    if platform.system() == "Darwin":
        return ["/usr/bin/time", "-l"]
    if Path("/usr/bin/time").exists():
        return ["/usr/bin/time", "-v"]
    raise SystemExit("Needs /usr/bin/time (on Debian/Ubuntu: apt install time).")


def timed(command: list[str], workdir: Path) -> tuple[measure.Usage, int, int]:
    """Run once under /usr/bin/time, in a process group of its own so that
    nothing it started outlives it. Returns usage, exit code and the bytes
    it printed."""
    process = subprocess.Popen([*time_command(), *command], cwd=workdir, stdin=subprocess.DEVNULL,
                               stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True)
    try:
        printed, report_text = process.communicate(timeout=RUN_TIMEOUT_S)
    finally:
        stop_group(process)
    usage = measure.parse_time(report_text.decode(errors="replace"))
    return usage, process.returncode, len(printed)


def stop_group(process: subprocess.Popen[bytes]) -> None:
    """Kill whatever is left in the run's process group, then reap it."""
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass
    if process.returncode is None:
        process.communicate()


def run_job(tools: Tools, tool: str, kind: str, name: str | None, work: Path) -> measure.JobResult:
    folder = Path(tempfile.mkdtemp(prefix=f"{tool}-", dir=work))
    try:
        usage, code, printed = timed(tools.command(tool, kind, name, folder), folder)
        produced = folder_bytes(folder) if kind == "save" else printed
        return measure.JobResult(measure.job_status(code, produced), usage, produced)
    except subprocess.TimeoutExpired:
        return measure.JobResult("timed out")
    except (ValueError, OSError) as error:
        return measure.JobResult(f"not measured ({error})")
    finally:
        # Disk is often tight: keep only the figures.
        shutil.rmtree(folder, ignore_errors=True)


def folder_bytes(folder: Path) -> int:
    return sum(path.stat().st_size for path in folder.rglob("*") if path.is_file())


def tools_for(name: str | None) -> list[str]:
    return ["pawket", "yt-dlp"] + (["pawket-alone"] if name in ALONE else [])


def job_key(kind: str, name: str | None) -> str:
    return kind if name is None else f"{kind}:{name}"


def measure_runs(tools: Tools, runs: int, work: Path,
                 checkpoint: Callable[[Summaries], None]) -> Summaries:
    """Every job, `runs` times after a warm-up round, with the order of the
    tools reversed every other round."""
    collected: dict[str, dict[str, list[measure.JobResult]]] = {}
    for round_number in range(runs + 1):
        for kind, name in JOBS:
            order = tools_for(name)
            for tool in order if round_number % 2 else order[::-1]:
                result = run_job(tools, tool, kind, name, work)
                label = "warm-up" if round_number == 0 else f"round {round_number}"
                print(f"{job_key(kind, name)} {tool} {label}: {result.status}", flush=True)
                if round_number:
                    collected.setdefault(job_key(kind, name), {}).setdefault(tool, []).append(result)
        if round_number:
            checkpoint(summarise_all(collected))
    return summarise_all(collected)


def summarise_all(collected: dict[str, dict[str, list[measure.JobResult]]]) -> Summaries:
    return {job: {tool: measure.summarise(results) for tool, results in by_tool.items()}
            for job, by_tool in collected.items()}


def idle_server(tools: Tools, seconds: int, work: Path) -> dict[str, Any]:
    """Start `pawket serve` as the desktop app does, wait until it is
    ready, then watch it do nothing."""
    output = Path(tempfile.mkdtemp(prefix="idle-", dir=work))
    log = work / "serve.log"
    started = time.monotonic()
    with log.open("wb") as sink:
        server = subprocess.Popen([*tools.pawket_base(), "serve", "--port", "0", "--output", str(output)],
                                  stdin=subprocess.DEVNULL, stdout=sink, stderr=subprocess.STDOUT,
                                  start_new_session=True)
    try:
        ready_s = wait_until_ready(server, log, started)
        time.sleep(IDLE_SETTLE_S)
        first = ps_sample(server.pid)
        watch_started = time.monotonic()
        energy = watch_energy(server.pid, seconds)
        last = ps_sample(server.pid)
        idle = measure.idle_from_samples(first, last, time.monotonic() - watch_started, energy)
        return {"ready_s": round(ready_s, 3), **idle.to_json()}
    except (RuntimeError, ValueError, OSError, subprocess.SubprocessError) as error:
        return {"error": str(error)}
    finally:
        stop_server(server)
        shutil.rmtree(output, ignore_errors=True)


def wait_until_ready(server: subprocess.Popen[bytes], log: Path, started: float) -> float:
    while time.monotonic() - started < READY_TIMEOUT_S:
        if READY.search(log.read_text(errors="replace")):
            return time.monotonic() - started
        if server.poll() is not None:
            raise RuntimeError("pawket serve stopped before it was ready")
        time.sleep(0.01)
    raise RuntimeError(f"pawket serve wasn't ready within {READY_TIMEOUT_S} s")


def stop_server(server: subprocess.Popen[bytes]) -> None:
    server.terminate()
    try:
        server.wait(timeout=10)
    except subprocess.TimeoutExpired:
        pass
    stop_group(server)


def ps_sample(pid: int) -> str:
    return subprocess.run(["ps", "-o", "rss=,time=", "-p", str(pid)], capture_output=True,
                          text=True, check=True).stdout.strip()


def watch_energy(pid: int, seconds: int) -> float | None:
    """Wait `seconds`; on macOS, read the energy impact over that time, the
    figure Activity Monitor shows. Elsewhere there's no such figure."""
    if platform.system() != "Darwin":
        time.sleep(seconds)
        return None
    try:
        done = subprocess.run(["top", "-l", "2", "-s", str(seconds), "-pid", str(pid),
                               "-stats", "pid,power"], capture_output=True, text=True,
                              errors="replace", timeout=seconds + 60)
    except (subprocess.TimeoutExpired, OSError):
        return None
    return measure.parse_top_power(done.stdout, pid) if done.returncode == 0 else None


def tool_details(tools: Tools) -> dict[str, Any]:
    def version(command: list[str], prefix: str = "") -> str:
        done = subprocess.run(command, capture_output=True, text=True, timeout=60)
        line = (done.stdout or done.stderr).strip().splitlines()[0]
        return line.removeprefix(prefix)

    ytdlp = Path(shutil.which(tools.ytdlp) or tools.ytdlp).resolve()
    script = ytdlp.read_bytes()[:2] == b"#!"
    return {
        "pawket": {"version": version([tools.pawket, "--version"], "pawket "),
                   "binary_bytes": os.path.getsize(tools.pawket)},
        "yt-dlp": {"version": version([str(ytdlp), "--version"]),
                   "binary_bytes": ytdlp.stat().st_size,
                   "kind": "script run by Python" if script else "standalone program"},
        "host": {"system": platform.system(), "machine": platform.machine(),
                 "release": platform.release()},
    }


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pawket")
    parser.add_argument("--yt-dlp", dest="yt_dlp")
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--runs", type=int, default=4,
                        help="Runs per job, after a warm-up round. Even, so each tool goes first equally.")
    parser.add_argument("--idle-seconds", type=int, default=30)
    parser.add_argument("--network", default="unnamed network")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--report-only", action="store_true",
                        help="Rewrite resources.md from the results.json in --output.")
    args = parser.parse_args()
    if not args.report_only:
        if not (args.pawket and args.yt_dlp and args.ffmpeg):
            parser.error("--pawket, --yt-dlp and --ffmpeg (or FFmpeg on PATH) are needed")
        if args.runs < 2 or args.runs % 2:
            parser.error("--runs must be an even number, 2 or more")
    return args


def main() -> None:
    args = parse_args()
    results_file = args.output / "results.json"
    if args.report_only:
        print(report.table(json.loads(results_file.read_text())))
        return
    args.output.mkdir(parents=True, exist_ok=True)
    base = {"measured": datetime.date.today().isoformat(), "network": args.network,
            "runs": args.runs}

    def write(results: dict[str, Any]) -> None:
        results_file.write_text(json.dumps(results, indent=2) + "\n")

    with tempfile.TemporaryDirectory(prefix="pawket-resources-") as scratch:
        work = Path(scratch)
        tools = Tools(str(Path(args.pawket).resolve()), args.yt_dlp, args.ffmpeg,
                      str(work / "pawket-state"))
        base = {**base, "tools": tool_details(tools)}
        jobs = measure_runs(tools, args.runs, work, lambda partial: write({**base, "jobs": partial}))
        results = {**base, "jobs": jobs, "idle": idle_server(tools, args.idle_seconds, work)}
    write(results)
    text = report.table(results)
    (args.output / "resources.md").write_text(text)
    print(text)


if __name__ == "__main__":
    main()
