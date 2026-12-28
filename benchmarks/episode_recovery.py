#!/usr/bin/env python3
"""Generated 24-minute HLS, process cancellation, descriptor races and spooling."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def wait_for(condition, job):
    timeout = time.monotonic() + 15
    while time.monotonic() < timeout:
        if condition():
            return
        if job.poll() is not None:
            break
        time.sleep(0.002)
    raise AssertionError("expected a live transfer")


def generate():
    # Protect the developer's disk. Small frames, over 34,000 timestamps,
    # one test tone and 144 media segments exercise episode-length state.
    subprocess.run([
        "ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i",
        "testsrc2=duration=1440:size=160x90:rate=24", "-f", "lavfi", "-i",
        "sine=duration=1440:sample_rate=16000:frequency=713",
        "-c:v", "libx264", "-threads:v", "2", "-preset", "veryfast",
        "-b:v", "80k", "-maxrate", "100k", "-bufsize", "200k",
        "-g", "240", "-sc_threshold", "0", "-c:a", "aac", "-b:a", "24k",
        "-f", "hls", "-hls_time", "10", "-hls_segment_type", "fmp4",
        "-hls_playlist_type", "vod", "long.m3u8",
    ], check=True, timeout=120)


def verify(binary):
    generate()
    root = Path.cwd()
    source = root / "long.m3u8"
    folder, cache = root / "episode", root / "cache"
    def stages():
        return list(root.glob(".pawket-episode-*"))

    def launch(out=folder, persistent=cache):
        q = {"action": "acquire", "authorized": True, "source": str(source), "out": str(out)}
        if persistent:
            q["cache"] = str(persistent)
        job = subprocess.Popen([binary], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        job.stdin.write(json.dumps(q).encode())
        job.stdin.close()
        return job

    def result(proc, expected=None):
        proc.wait(timeout=90)
        body = json.loads(proc.stdout.read())
        if expected:
            assert proc.returncode == 1 and body.get("code") == expected, body
        else:
            assert proc.returncode == 0 and body.get("ok"), body
        return body

    # Pause a real transfer with a few completed objects. Neither another
    # writer to its destination nor a competing writer to its cache can win.
    first = launch()
    try:
        wait_for(lambda: len(list(cache.glob("*/[0-9a-f]*.json"))) >= 4, first)
        first.send_signal(signal.SIGSTOP)
        result(launch(folder, None), "busy")
        result(launch(root / "other", cache), "busy")
        assert len(stages()) == 1 and not folder.exists()
        first.send_signal(signal.SIGTERM)
        first.send_signal(signal.SIGCONT)
        result(first, "cancelled")
        assert not stages() and not folder.exists()
    finally:
        if first.poll() is None:
            first.kill()
            first.wait()

    # A hard kill bypasses every destructor. Only the next job for this
    # destination may reclaim its abandoned workspace under an exclusive lock.
    second = launch()
    try:
        wait_for(lambda: any(p.stat().st_size > 500_000 for p in root.glob(
            ".pawket-episode-*/work/Video.mp4")), second)
    finally:
        if second.poll() is None:
            second.kill()
        second.wait()
    assert len(stages()) == 1 and not folder.exists()
    recovered = result(launch())
    assert recovered["stats"]["resumed"] and recovered["stats"]["cacheHits"] >= 4
    assert not stages() and not list(cache.glob("*/.pawket-*-*"))
    decoded = json.loads(subprocess.check_output([
        "ffprobe", "-v", "error", "-select_streams", "v:0", "-show_entries",
        "stream=duration,nb_frames", "-of", "json", recovered["movie"]]))["streams"][0]
    assert int(decoded["nb_frames"]) == 24*1440 and abs(float(decoded["duration"])-1440) < 0.1, decoded

    # Record observable high-water marks of a cache-free transfer. The first
    # period samples pending files. wait4 supplies a process high-water mark.
    transient = launch(root / "temporary", None)
    high_water = 0
    started = time.monotonic()
    while True:
        pid, status, usage = os.wait4(transient.pid, os.WNOHANG)
        if pid:
            transient.returncode = os.waitstatus_to_exitcode(status)
            break
        if time.monotonic() - started > 90:
            transient.kill()
            transient.wait()
            raise TimeoutError("spool test")
        high_water = max(high_water, len(list(root.glob(".pawket-episode-*/work/*/*.part"))))
        time.sleep(.005)
    done = result(transient)
    assert done["stats"]["cacheHits"] == 0 and not stages()
    assert 0 < high_water <= 8, high_water
    assert hashlib.sha256(Path(done["movie"]).read_bytes()).hexdigest() == recovered["sha256"]
    print(json.dumps({
        "frames": int(decoded["nb_frames"]), "seconds": float(decoded["duration"]),
        "mediaBytes": done["stats"]["transferredBytes"], "parts": done["stats"]["parts"],
        "sampledPendingPartsPeak": high_water, "resumedParts": recovered["stats"]["cacheHits"],
        "maxRssMiB": round(usage.ru_maxrss / (1024*1024 if sys.platform == "darwin" else 1024), 2),
        "elapsedMs": done["stats"]["elapsedMs"], "racesAndCancellation": "pass",
    }, sort_keys=True))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/release/pawket-episode")
    args = parser.parse_args()
    executable = args.binary.resolve()
    with tempfile.TemporaryDirectory(prefix="pawket-recovery-") as tmp:
        os.chdir(tmp)
        verify(executable)
