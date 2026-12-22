#!/usr/bin/env python3
"""HLS over the internet: Pawket, vsd and N_m3u8DL-RE, each held to the same
number of media requests at once.

    python3 benchmarks/internet_hls.py --pawket PINNED --requests 8 --output 8.json

Three public test streams, one quality each, chosen so that every tool
fetches the same bytes. Tools are interleaved and take turns going first.
Every file's length, tracks, and video and audio packets are compared: one
distinct value of each per stream means all the tools saved the same thing.

Pawket changes how many requests it makes while it runs. To hold it to a
number, build it with the patch in
docs/benchmarks/2026-12-22-hls-internet/pinned-requests.patch, which reads
PAWKET_PIN. Without the patch, PAWKET_PIN does nothing and Pawket adapts.

`--connections` counts the connections each tool opens, with lsof. That
slows the tools, so don't quote times from such a run.

A round of all three streams downloads about 0.9 GiB. Python 3.10+, standard
library only; macOS and Linux.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import statistics
import subprocess
import tempfile
import threading
import time
from pathlib import Path

MUX = "https://test-streams.mux.dev/x36xhzz/url_0/193039199_mp4_h264_aac_hd_7.m3u8"
JW = "https://playertest.longtailvideo.com/adaptive/oceans_aes/oceans_aes-audio=65000-video=2042000.m3u8"
APPLE = "https://devstreaming-cdn.apple.com/videos/streaming/examples/img_bipbop_adv_example_fmp4/master.m3u8"

# Each stream, and how each tool is told which quality to take.
STREAMS = {
    "mux": {"url": MUX, "pawket": "hls-best", "vsd": [], "nre": ["--auto-select"]},
    "jw": {"url": JW, "pawket": "hls-best", "vsd": [], "nre": ["--auto-select"]},
    "apple": {"url": APPLE, "pawket": "hls-432p", "vsd": ["-f", "21+33"],
              "nre": ["-sv", "res=768x432:bwMax=1280:for=best", "-sa", "channel=2:for=best"]},
}
# N_m3u8DL-RE-mt fetches video and sound together, half the requests for each.
TOOLS = ["pawket", "vsd", "N_m3u8DL-RE", "N_m3u8DL-RE-mt"]


def command(args: argparse.Namespace, tool: str, stream: str, folder: Path) -> list[str]:
    choice = STREAMS[stream]
    if tool == "pawket":
        return [args.pawket, "--no-detect", "--no-yt-dlp-update", "--ffmpeg", args.ffmpeg, "get", choice["url"],
                "--format", choice["pawket"], "--output", str(folder)]
    if tool == "vsd":
        return [args.vsd, "save", choice["url"], *choice["vsd"], "-t", str(args.requests),
                "-o", str(folder / "video.mp4"), "-d", str(folder / ".streams"), "--color", "never", "-q"]
    threads = (["-mt", "--thread-count", str(max(1, args.requests // 2))] if tool.endswith("-mt")
               else ["--thread-count", str(args.requests)])
    return [args.nre, choice["url"], *choice["nre"], *threads, "--save-dir", str(folder), "--save-name", "video",
            "--tmp-dir", str(folder / ".tmp"), "-M", "format=mp4", "--ffmpeg-binary-path", args.ffmpeg,
            "--no-log", "--disable-update-check", "--no-ansi-color", "--log-level", "ERROR"]


def describe(args: argparse.Namespace, folder: Path) -> dict:
    """What was saved, and a hash of its video and audio packets."""
    files = [path for path in folder.iterdir() if path.is_file() and not path.name.startswith(".")]
    if len(files) != 1:
        return {"error": f"saved {len(files)} files"}
    probe = json.loads(subprocess.run(
        [args.ffprobe, "-v", "error", "-show_entries", "stream=codec_type,codec_name,height:format=duration,size",
         "-of", "json", str(files[0])], capture_output=True, text=True).stdout)

    def packets(*choice: str) -> str:
        done = subprocess.run([args.ffmpeg, "-v", "error", "-i", str(files[0]), *choice, "-c", "copy",
                               "-f", "hash", "-hash", "md5", "-"], capture_output=True, text=True)
        return done.stdout.strip()[-32:] or done.stderr[-120:]

    return {
        "length": round(float(probe["format"]["duration"]), 2),
        "bytes": int(probe["format"]["size"]),
        "tracks": str(sorted((s["codec_type"], s["codec_name"], s.get("height")) for s in probe["streams"])),
        # Parameter sets and delimiters are left out: a joiner may move them.
        "video": packets("-map", "0:v:0", "-bsf:v", "filter_units=remove_types=6|7|8|9"),
        "audio": packets("-map", "0:a:0"),
    }


def watch_connections(pid: int, stop: threading.Event, found: dict) -> None:
    seen: set[str] = set()
    while not stop.is_set():
        listed = subprocess.run(["lsof", "-nP", "-a", "-p", str(pid), "-iTCP", "-sTCP:ESTABLISHED", "-Fn"],
                                capture_output=True, text=True).stdout
        now = set(re.findall(r"^n\S*?:(\d+)->\S+:443$", listed, re.M))
        seen |= now
        found["connections_at_once"] = max(found.get("connections_at_once", 0), len(now))
        found["connections_in_all"] = len(seen)
        time.sleep(0.05)


def run(args: argparse.Namespace, tool: str, stream: str, work: Path) -> dict:
    folder = work / "save"
    shutil.rmtree(folder, ignore_errors=True)
    folder.mkdir()
    # vsd joins with the FFmpeg on PATH.
    env = dict(os.environ, PAWKET_PIN=str(args.requests),
               PATH=f"{Path(args.ffmpeg).parent}{os.pathsep}{os.environ['PATH']}")
    found: dict = {}
    stop = threading.Event()
    started = time.perf_counter()
    process = subprocess.Popen(command(args, tool, stream, folder), cwd=folder, env=env,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
    watcher = threading.Thread(target=watch_connections, args=(process.pid, stop, found))
    if args.connections:
        watcher.start()
    text = process.stdout.read().decode(errors="replace")
    _, status, usage = os.wait4(process.pid, 0)
    wall = time.perf_counter() - started
    process.returncode = os.waitstatus_to_exitcode(status)
    if args.connections:
        stop.set()
        watcher.join()
    rss_unit = 1048576 if os.uname().sysname == "Darwin" else 1024
    result = {"tool": tool, "stream": stream, "n": args.requests, "exit": process.returncode,
              "wall": round(wall, 3), "rss_mib": round(usage.ru_maxrss / rss_unit, 1),
              "cpu": round(usage.ru_utime + usage.ru_stime, 2), **found}
    if process.returncode:
        result["output"] = text[-400:]
    result.update(describe(args, folder))
    return result


def report(results: list[dict], streams: list[str], tools: list[str]) -> bool:
    good = True
    for stream in streams:
        mine = [result for result in results if result["stream"] == stream]
        distinct = {key: len({result.get(key) for result in mine}) for key in ("length", "tracks", "video", "audio")}
        same = max(distinct.values()) == 1 and not any(result["exit"] or "error" in result for result in mine)
        good &= same
        print(f"\n{stream}: {'every file holds the same' if same else f'FILES DIFFER OR FAILED {distinct}'}")
        for tool in tools:
            runs = [result for result in mine if result["tool"] == tool and not result["exit"]]
            if runs:
                walls = [result["wall"] for result in runs]
                print(f"  {tool:<15} median {statistics.median(walls):6.2f} s ({min(walls):.2f}-{max(walls):.2f}), "
                      f"{len(runs)} runs, {statistics.median(result['rss_mib'] for result in runs):.0f} MiB memory")
    return good


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pawket", required=True, help="Pawket built with the patch named above.")
    parser.add_argument("--vsd", default=shutil.which("vsd"))
    parser.add_argument("--n-m3u8dl-re", dest="nre", default=shutil.which("N_m3u8DL-RE"))
    parser.add_argument("--ffmpeg", default=shutil.which("ffmpeg"))
    parser.add_argument("--ffprobe", default=shutil.which("ffprobe"))
    parser.add_argument("--requests", type=int, default=8, help="Media requests at once, for every tool.")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--streams", default=",".join(STREAMS))
    parser.add_argument("--tools", default="pawket,vsd,N_m3u8DL-RE", help=f"Any of {', '.join(TOOLS)}.")
    parser.add_argument("--connections", action="store_true", help="Count connections instead of timing.")
    parser.add_argument("--output", type=Path, required=True, help="Where to write every sample, as JSON.")
    args = parser.parse_args()
    streams, tools = args.streams.split(","), args.tools.split(",")
    if set(streams) - set(STREAMS) or set(tools) - set(TOOLS):
        parser.error("unknown stream or tool")
    needed = {"--ffmpeg": args.ffmpeg, "--ffprobe": args.ffprobe,
              "--vsd": args.vsd if "vsd" in tools else "-",
              "--n-m3u8dl-re": args.nre if any(tool.startswith("N_") for tool in tools) else "-"}
    if missing := [flag for flag, path in needed.items() if not path]:
        parser.error(f"not found on PATH: give {', '.join(missing)}")
    # Each save runs in a folder of its own, so relative paths wouldn't hold.
    args.pawket, args.ffmpeg, args.ffprobe = (os.path.abspath(p) for p in (args.pawket, args.ffmpeg, args.ffprobe))
    args.vsd, args.nre = (os.path.abspath(p) if p else p for p in (args.vsd, args.nre))

    results: list[dict] = []
    with tempfile.TemporaryDirectory(prefix="pawket-internet-") as work:
        for number in range(args.runs):
            for at, stream in enumerate(streams):
                first = (number + at) % len(tools)
                for tool in tools[first:] + tools[:first]:
                    result = {**run(args, tool, stream, Path(work)), "round": number + 1}
                    results.append(result)
                    args.output.write_text(json.dumps(results, indent=1) + "\n")
                    seen = f", {result['connections_at_once']} connections" if args.connections else ""
                    print(f"{number + 1} {stream:<6} {tool:<15} {result['wall']:6.2f} s{seen} "
                          f"{result.get('error') or result.get('output') or ''}", flush=True)
    return 0 if report(results, streams, tools) else 1


if __name__ == "__main__":
    raise SystemExit(main())
