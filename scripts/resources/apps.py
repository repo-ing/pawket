#!/usr/bin/env python3
"""What desktop download apps cost while open and idle, next to Pawket.

Each app opens in the background, gets time to settle, and is then watched
doing nothing: memory across every process it keeps running, CPU, and
macOS's energy impact. Then it is asked to quit. Nothing is downloaded:
these apps are driven by clicks, and this script never clicks. Pawket's
row is `pawket serve` as its desktop app runs it, with what it starts.

    python3 scripts/resources/apps.py --pawket target/release/pawket \\
        --yt-dlp "$(command -v yt-dlp)" --pawket-app /Applications/Pawket.app \\
        --app "/Applications/Downie 4.app" --output /tmp/pawket-apps
"""
from __future__ import annotations

import argparse
import json
import os
import plistlib
import shutil
import signal
import subprocess
import sys
import tempfile
import time
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

sys.path.insert(0, str(Path(__file__).resolve().parent))
import family  # noqa: E402
import measure  # noqa: E402
import run  # noqa: E402

SETTLE_S = 20
QUIT_TIMEOUT_S = 20


@dataclass(frozen=True)
class Bundle:
    path: str
    name: str
    version: str
    identifier: str
    size_bytes: int

    @classmethod
    def read(cls, app: Path) -> Bundle:
        info = plistlib.loads((app / "Contents/Info.plist").read_bytes())
        return cls(path=str(app), name=app.stem,
                   version=info.get("CFBundleShortVersionString", "?"),
                   identifier=info.get("CFBundleIdentifier", ""), size_bytes=tree_size(app))


def tree_size(folder: Path) -> int:
    """Bytes in every file under `folder`, counting links as links. A link to
    a folder is listed among the folders, which os.walk doesn't enter."""
    total = 0
    for root, folders, names in os.walk(folder):
        links = [name for name in folders if (Path(root) / name).is_symlink()]
        total += sum(os.lstat(Path(root) / name).st_size for name in [*names, *links])
    return total


def watch_app(bundle: Bundle, seconds: int) -> dict[str, Any]:
    """Open the app without bringing it forward, watch it, then quit it.
    System helpers that started with it count as its own only if they end
    when it quits; any that outlive it are left out and counted."""
    before = family.snapshot()
    subprocess.run(["open", "-g", "-a", bundle.path], check=True)
    try:
        time.sleep(SETTLE_S)
        helpers = family.new_system_helpers(before, family.snapshot())
        watched = family.watch(lambda table: family.inside(table, bundle.path) | helpers, seconds)
    except (RuntimeError, OSError, subprocess.SubprocessError) as error:
        quit_app(bundle)
        return {"error": str(error)}
    quit_app(bundle)
    outlived = helpers & family.snapshot().keys()
    idle = watched.idle(leave_out=outlived).to_json()
    return {**idle, "system_helpers": len(helpers - outlived), "helpers_left_out": len(outlived)}


def quit_app(bundle: Bundle) -> None:
    """Ask the app to quit; stop whatever of it is still running after that."""
    if bundle.identifier:
        subprocess.run(["osascript", "-e", f'tell application id "{bundle.identifier}" to quit'],
                       capture_output=True, timeout=QUIT_TIMEOUT_S)
    deadline = time.monotonic() + QUIT_TIMEOUT_S
    while True:
        table = family.snapshot()
        left = family.family(table, family.inside(table, bundle.path))
        if not left or time.monotonic() >= deadline:
            break
        time.sleep(1)
    for pid in left:
        try:
            os.kill(pid, signal.SIGTERM)
        except (ProcessLookupError, PermissionError):
            pass


def row(app: dict[str, Any]) -> str:
    name = f"{app['name']} {app['version']}"
    idle = app["idle"]
    if "rss_bytes" not in idle:
        return (f"| {name} | {measure.mebibytes(app['size_bytes'])} | "
                f"not measured: {idle.get('error', 'no result')} | – | – | – |")
    energy = idle.get("energy_impact")
    return (f"| {name} | {measure.mebibytes(app['size_bytes'])} | "
            f"{measure.mebibytes(idle['rss_bytes'])} in {idle['processes']} | "
            f"{measure.mebibytes(idle['largest_rss_bytes'])} | {idle['cpu_s'] * 1000:.0f} ms | "
            f"{'–' if energy is None else f'{energy:.1f}'} |")


def table(results: dict[str, Any]) -> str:
    lines = [
        f"Measured {results['measured']} on {results['host']}. Each app opened in the background, "
        f"settled for {SETTLE_S} s, then was watched for {results['seconds']} s. Memory is resident "
        "memory added up across every process the app kept running.",
        "",
        "| App | Size on disk | Idle memory, processes | Largest process | CPU while idle | Energy impact |",
        "| --- | --- | --- | --- | --- | --- |",
        *(row(app) for app in results["apps"]),
    ]
    return "\n".join(lines) + "\n"


def pawket_row(args: argparse.Namespace, seconds: int) -> dict[str, Any]:
    bundle = Bundle.read(args.pawket_app)
    engine = subprocess.run([str(args.pawket), "--version"], capture_output=True, text=True,
                            check=True).stdout.split()[-1]
    if engine != bundle.version:
        raise SystemExit(f"Pawket.app is {bundle.version} but the engine is {engine}: "
                         "give the app of the same release")
    tools = run.Tools(str(args.pawket), str(args.yt_dlp), str(args.ffmpeg))
    with tempfile.TemporaryDirectory() as work:
        idle = run.idle_server(tools, seconds, Path(work))
    return {**asdict(bundle), "name": "Pawket", "idle": idle}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pawket", type=Path, required=True)
    parser.add_argument("--yt-dlp", dest="yt_dlp", type=Path, required=True)
    parser.add_argument("--ffmpeg", type=Path, default=shutil.which("ffmpeg"))
    parser.add_argument("--pawket-app", type=Path, required=True,
                        help="an installed Pawket.app, for its size only")
    parser.add_argument("--app", type=Path, action="append", default=[])
    parser.add_argument("--seconds", type=int, default=30)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    if sys.platform != "darwin":
        raise SystemExit("This compares macOS apps.")
    results: dict[str, Any] = {
        "measured": time.strftime("%Y-%m-%d"), "seconds": args.seconds,
        "host": f"macOS {subprocess.run(['sw_vers', '-productVersion'], capture_output=True, text=True).stdout.strip()}",
        "apps": [pawket_row(args, args.seconds)],
    }
    for app in args.app:
        bundle = Bundle.read(app)
        print(f"{bundle.name}: watching", flush=True)
        results["apps"].append({**asdict(bundle), "idle": watch_app(bundle, args.seconds)})
    args.output.mkdir(parents=True, exist_ok=True)
    (args.output / "apps.json").write_text(json.dumps(results, indent=2) + "\n")
    text = table(results)
    (args.output / "apps.md").write_text(text)
    print(text)


if __name__ == "__main__":
    main()
