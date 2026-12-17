#!/usr/bin/env python3
"""Measure what Pawket costs to run, next to yt-dlp doing the same job.

Figures: binary size, startup time, the time, CPU (the steadiest stand-in
for energy) and peak memory to look up and to save a link, and the memory,
CPU and energy impact of a server left idle. results.json also keeps the
instructions macOS counts, for the measured program alone. Runs are interleaved and the
median is reported. Writes results.json and resources.md to --output.

    python3 scripts/resources/run.py --pawket target/release/pawket \\
        --yt-dlp "$(command -v yt-dlp)" --output /tmp/pawket-resources
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, str(Path(__file__).resolve().parent))
import measure  # noqa: E402

LINKS = {
    "direct-mp3": "https://www.w3schools.com/html/horse.mp3",
    "x-video": "https://x.com/elonmusk/status/1585341984679469056",
    "youtube": "https://www.youtube.com/watch?v=jNQXAC9IVRw",
}
RUN_TIMEOUT_S = 300
IDLE_SETTLE_S = 5
READY = re.compile(r"Pawket is ready at (http://127\.0\.0\.1:\d+)")


def time_command() -> list[str]:
    if platform.system() == "Darwin":
        return ["/usr/bin/time", "-l"]
    if Path("/usr/bin/time").exists():
        return ["/usr/bin/time", "-v"]
    raise SystemExit("Needs /usr/bin/time (on Debian/Ubuntu: apt install time).")


def timed(command: list[str], workdir: Path) -> tuple[measure.Usage, int]:
    """Run once under /usr/bin/time; the report is the end of stderr."""
    result = subprocess.run([*time_command(), *command], cwd=workdir, capture_output=True,
                            text=True, timeout=RUN_TIMEOUT_S, stdin=subprocess.DEVNULL)
    return measure.parse_time(result.stderr), result.returncode


class Tools:
    def __init__(self, args: argparse.Namespace):
        self.pawket = str(Path(args.pawket).resolve())
        self.ytdlp = args.yt_dlp
        self.ffmpeg = args.ffmpeg

    def pawket_base(self) -> list[str]:
        return [self.pawket, "--no-detect", "--no-yt-dlp-update", "--yt-dlp", self.ytdlp,
                "--ffmpeg", self.ffmpeg]

    def ytdlp_base(self) -> list[str]:
        return [self.ytdlp, "--ignore-config", "--no-warnings", "--no-playlist",
                "--ffmpeg-location", self.ffmpeg]

    def startup(self, tool: str) -> list[str]:
        return [self.pawket, "--version"] if tool == "pawket" else [self.ytdlp, "--version"]

    def look_up(self, tool: str, link: str) -> list[str]:
        if tool == "pawket":
            return [*self.pawket_base(), "inspect", link]
        return [*self.ytdlp_base(), "-J", link]

    def save(self, tool: str, link: str, folder: Path) -> list[str]:
        if tool == "pawket":
            return [*self.pawket_base(), "get", link, "-o", str(folder)]
        return [*self.ytdlp_base(), "-o", str(folder / "%(title).80B.%(ext)s"), link]


def folder_bytes(folder: Path) -> int:
    return sum(path.stat().st_size for path in folder.rglob("*") if path.is_file())


def measure_runs(tools: Tools, runs: int, work: Path) -> dict:
    """Every job, `runs` times, alternating which tool goes first."""
    jobs = [("startup", None)] + [(kind, name) for name in LINKS for kind in ("look-up", "save")]
    samples: dict[str, dict[str, list]] = {}
    for round_number in range(runs):
        order = ["pawket", "yt-dlp"] if round_number % 2 == 0 else ["yt-dlp", "pawket"]
        for kind, name in jobs:
            key = kind if name is None else f"{kind}:{name}"
            for tool in order:
                entry = samples.setdefault(key, {}).setdefault(tool, [])
                entry.append(run_job(tools, tool, kind, name, work))
                print(f"{key} {tool} round {round_number + 1}: {entry[-1]['status']}", flush=True)
    return {key: {tool: summarise(results) for tool, results in by_tool.items()}
            for key, by_tool in samples.items()}


def job_command(tools: Tools, tool: str, kind: str, name: str | None, folder: Path) -> list[str]:
    if kind == "startup" or name is None:
        return tools.startup(tool)
    if kind == "look-up":
        return tools.look_up(tool, LINKS[name])
    return tools.save(tool, LINKS[name], folder)


def run_job(tools: Tools, tool: str, kind: str, name: str | None, work: Path) -> dict:
    folder = Path(tempfile.mkdtemp(prefix=f"{tool}-", dir=work))
    try:
        command = job_command(tools, tool, kind, name, folder)
        usage, code = timed(command, folder)
        saved = folder_bytes(folder) if kind == "save" else None
        ok = code == 0 and (kind != "save" or bool(saved))
        return {"status": "ok" if ok else f"failed ({code})", "usage": usage, "bytes": saved}
    except subprocess.TimeoutExpired:
        return {"status": "timed out", "usage": None, "bytes": None}
    finally:
        # Disk is often tight: keep only the figures.
        shutil.rmtree(folder, ignore_errors=True)


def summarise(results: list[dict]) -> dict:
    good = [result for result in results if result["status"] == "ok"]
    summary = {"runs": len(results), "succeeded": len(good),
               "failures": sorted({r["status"] for r in results if r["status"] != "ok"})}
    if good:
        summary["median"] = measure.median_usage([r["usage"] for r in good]).to_json()
        sizes = [r["bytes"] for r in good if r["bytes"]]
        if sizes:
            summary["bytes"] = max(sizes)
    return summary


def idle_server(tools: Tools, seconds: float, work: Path) -> dict:
    """Start `pawket serve`, wait until ready, then watch it do nothing."""
    output = Path(tempfile.mkdtemp(prefix="idle-", dir=work))
    started = time.monotonic()
    server = subprocess.Popen([*tools.pawket_base(), "serve", "--port", "0", "--output", str(output)],
                              stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    try:
        ready_s = wait_until_ready(server, started)
        time.sleep(IDLE_SETTLE_S)
        first = ps_sample(server.pid)
        energy = watch_energy(server.pid, seconds)
        last = ps_sample(server.pid)
        idle = measure.idle_from_samples(first, last, seconds, energy)
        return {"ready_s": round(ready_s, 3), **idle.to_json()}
    finally:
        server.terminate()
        try:
            server.wait(timeout=10)
        except subprocess.TimeoutExpired:
            server.kill()
        shutil.rmtree(output, ignore_errors=True)


def watch_energy(pid: int, seconds: float) -> float | None:
    """Wait `seconds`; on macOS, read the energy impact over that time, the
    figure Activity Monitor shows. Elsewhere there's no such figure."""
    if platform.system() != "Darwin":
        time.sleep(seconds)
        return None
    report = subprocess.run(["top", "-l", "2", "-s", str(max(int(seconds), 1)), "-pid", str(pid),
                             "-stats", "pid,power"], capture_output=True, text=True,
                            timeout=seconds + 60).stdout
    return measure.parse_top_power(report, pid)


def wait_until_ready(server: subprocess.Popen, started: float) -> float:
    assert server.stdout is not None
    for line in server.stdout:
        if READY.search(line):
            return time.monotonic() - started
    raise RuntimeError("pawket serve stopped before it was ready")


def ps_sample(pid: int) -> str:
    return subprocess.run(["ps", "-o", "rss=,time=", "-p", str(pid)], capture_output=True,
                          text=True, check=True).stdout.strip()


def tool_details(tools: Tools) -> dict:
    def version(command: list[str]) -> str:
        result = subprocess.run(command, capture_output=True, text=True, timeout=60)
        return (result.stdout or result.stderr).strip().splitlines()[0]

    return {
        "pawket": {"version": version([tools.pawket, "--version"]),
                   "binary_bytes": os.path.getsize(tools.pawket)},
        "yt-dlp": {"version": version([tools.ytdlp, "--version"]),
                   "binary_bytes": os.path.getsize(shutil.which(tools.ytdlp) or tools.ytdlp)},
        "host": {"system": platform.system(), "machine": platform.machine(),
                 "release": platform.release()},
    }


def table(results: dict) -> str:
    """A Markdown table of the medians, Pawket next to yt-dlp."""
    details = results["tools"]
    lines = [
        f"Pawket {details['pawket']['version']} and yt-dlp {details['yt-dlp']['version']} "
        f"on {details['host']['system']} {details['host']['machine']}, {results['network']}. "
        f"Median of {results['runs']} interleaved runs. Peak memory is the largest single "
        "process in the job, which can be yt-dlp or FFmpeg working for Pawket.",
        "",
        "| Job | Measure | Pawket | yt-dlp | Pawket uses |",
        "| --- | --- | --- | --- | --- |",
        f"| Binary | Size | {measure.megabytes(details['pawket']['binary_bytes'])} | "
        f"{measure.megabytes(details['yt-dlp']['binary_bytes'])} | "
        f"{measure.ratio(details['pawket']['binary_bytes'], details['yt-dlp']['binary_bytes'])} |",
    ]
    for job, by_tool in results["jobs"].items():
        ours = by_tool.get("pawket", {}).get("median")
        theirs = by_tool.get("yt-dlp", {}).get("median")
        for label, field, show in [("Time", "wall_s", measure.seconds),
                                   ("CPU", "cpu_s", measure.seconds),
                                   ("Peak memory", "peak_rss_bytes", measure.megabytes)]:
            a = ours.get(field) if ours else None
            b = theirs.get(field) if theirs else None
            lines.append(f"| {job} | {label} | {show(a) if a is not None else '–'} | "
                         f"{show(b) if b is not None else '–'} | {measure.ratio(a, b)} |")
    idle = results.get("idle")
    if idle:
        energy = idle.get("energy_impact")
        energy_text = "" if energy is None else f", energy impact {energy:.1f}"
        lines += ["", f"Idle server: ready in {measure.seconds(idle['ready_s'])}, "
                      f"{measure.megabytes(idle['rss_bytes'])} resident, "
                      f"{idle['cpu_percent']:.2f}% CPU over {idle['seconds']:.0f} s{energy_text}. "
                      "yt-dlp has no server to compare."]
    failures = [f"{job} {tool}: {', '.join(summary['failures'])}"
                for job, by_tool in results["jobs"].items()
                for tool, summary in by_tool.items() if summary["failures"]]
    if failures:
        lines += ["", "Failures (not in the medians): " + "; ".join(failures) + "."]
    return "\n".join(lines) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pawket", required=True)
    parser.add_argument("--yt-dlp", required=True, dest="yt_dlp")
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--idle-seconds", type=float, default=30)
    parser.add_argument("--network", default="unnamed network")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--report-only", action="store_true",
                        help="Rewrite resources.md from the results.json in --output.")
    args = parser.parse_args()
    if args.report_only:
        results = json.loads((args.output / "results.json").read_text())
        (args.output / "resources.md").write_text(table(results))
        print(table(results))
        return
    if not args.ffmpeg:
        raise SystemExit("Needs FFmpeg: pass --ffmpeg.")
    tools = Tools(args)
    args.output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="pawket-resources-") as scratch:
        work = Path(scratch)
        results = {"network": args.network, "runs": args.runs, "tools": tool_details(tools),
                   "jobs": measure_runs(tools, args.runs, work),
                   "idle": idle_server(tools, args.idle_seconds, work)}
    (args.output / "results.json").write_text(json.dumps(results, indent=2, default=str) + "\n")
    report = table(results)
    (args.output / "resources.md").write_text(report)
    print(report)


if __name__ == "__main__":
    main()
