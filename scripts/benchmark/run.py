#!/usr/bin/env python3
"""Compare an open Pawket app's quick MP3 workflow with a fresh yt-dlp CLI.

Python 3.10+, standard library only; live measurements on Linux and macOS.
This compares workflows with explicitly different extraction/encoding presets,
not equal-quality encoders. Dry-run and accounting helpers are portable.
"""

import argparse
from collections import Counter, defaultdict
import csv
from datetime import datetime, timezone
import hashlib
from html.parser import HTMLParser
import json
import math
import os
from pathlib import Path
import platform
import random
import re
import shutil
import signal
import statistics
import subprocess
import sys
import time
from urllib.error import HTTPError
from urllib.parse import urlsplit
from urllib.request import ProxyHandler, Request, build_opener


TERMINAL = {"done", "failed", "cancelled", "interrupted"}
PRESETS = {
    "pawket": "POST /v1/jobs, format_id=quick-mp3; persistent app/yt-dlp worker; "
              "public YouTube audio fast path with fallbacks; 128 kbps MP3; "
              "fast path LAME effort 7, parallel chunks with reservoir disabled",
    "yt_dlp": "Fresh CLI; --ignore-config --no-playlist -f bestaudio/best -x "
              "--audio-format mp3 --audio-quality 128K; default extractor/encoder settings",
    "equivalent_source_or_audio_quality": False,
}


def positive(value):
    number = float(value)
    if not math.isfinite(number) or number <= 0:
        raise argparse.ArgumentTypeError("must be a finite positive number")
    return number


def parse_args(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pawket", default="target/release/pawket")
    parser.add_argument("--yt-dlp", default="yt-dlp", dest="yt_dlp")
    parser.add_argument("--ffmpeg", default="ffmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--cases", type=Path, default=Path(__file__).with_name("youtube.csv"))
    parser.add_argument("--output", type=Path, required=True, help="new directory; never overwritten")
    parser.add_argument("--repeats", type=int, default=3, help="measured rounds per case")
    parser.add_argument("--warmup-rounds", type=int, default=1, help="recorded, excluded from summary")
    parser.add_argument("--seed", type=int, default=20261128)
    parser.add_argument("--timeout", type=positive, default=180.0, help="seconds per download")
    parser.add_argument("--startup-timeout", type=positive, default=30.0)
    parser.add_argument("--poll-interval", type=positive, default=0.05)
    parser.add_argument("--full-decode", action="store_true", help="also decode outputs after timing")
    parser.add_argument("--dry-run", action="store_true", help="print plan; no processes or network")
    args = parser.parse_args(argv)
    if args.repeats < 1 or args.warmup_rounds < 0:
        parser.error("--repeats must be at least 1 and --warmup-rounds nonnegative")
    return args


def load_cases(path):
    cases, ids = [], set()
    with path.open(newline="", encoding="utf-8") as source:
        for row in csv.DictReader(source):
            case_id, url = row.get("id", ""), row.get("url", "")
            parsed = urlsplit(url)
            if not re.fullmatch(r"[A-Za-z0-9_-]{1,64}", case_id) or case_id in ids:
                raise ValueError("Case IDs must be unique letters, digits, underscores or hyphens")
            if parsed.scheme != "https" or not parsed.hostname or parsed.username or parsed.password:
                raise ValueError(f"{case_id}: use a public HTTPS URL without credentials")
            try:
                expected = positive(row["duration_seconds"]) if row.get("duration_seconds") else None
            except (ValueError, argparse.ArgumentTypeError):
                raise ValueError(f"{case_id}: duration_seconds must be a finite positive number") from None
            cases.append({"case_id": case_id, "url": url, "expected_duration_seconds": expected})
            ids.add(case_id)
    if not cases:
        raise ValueError("The case CSV is empty; columns: id,url,duration_seconds (optional)")
    return cases


def schedule(cases, repeats, warmups, seed):
    rng, plan = random.Random(seed), []
    for phase, count in [("warmup", warmups), ("measured", repeats)]:
        for repeat in range(1, count + 1):
            order = list(cases)
            rng.shuffle(order)
            for case in order:
                tools = ["pawket", "yt_dlp"]
                rng.shuffle(tools)
                for position, tool in enumerate(tools, 1):
                    plan.append(dict(case, phase=phase, repeat=repeat, tool=tool,
                                     order_in_pair=position, run_id=len(plan) + 1))
    return plan


def median(values):
    return statistics.median(values) if values else None


def duration_agrees(a, b):
    return abs(a - b) <= max(0.5, max(a, b) * 0.001)


def summarize(rows, expected_pairs):
    measured = [row for row in rows if row["phase"] == "measured"]
    by_tool = {}
    for tool in ("pawket", "yt_dlp"):
        attempts = [row for row in measured if row["tool"] == tool]
        good = [row["elapsed_seconds"] for row in attempts if row["status"] == "ok"]
        by_tool[tool] = {"attempts": len(attempts), "successes": len(good),
                         "outcomes": dict(Counter(row["status"] for row in attempts)),
                         "median_seconds_successful": median(good)}
    pairs = defaultdict(dict)
    for row in measured:
        pairs[(row["repeat"], row["case_id"])][row["tool"]] = row
    matched, outcomes = [], Counter()
    for pair in pairs.values():
        if len(pair) != 2:
            outcomes["incomplete"] += 1
        elif any(row["status"] != "ok" for row in pair.values()):
            outcomes["not_both_successful"] += 1
        elif not duration_agrees(pair["pawket"]["duration_seconds"], pair["yt_dlp"]["duration_seconds"]):
            outcomes["duration_mismatch"] += 1
        else:
            outcomes["matched"] += 1
            matched.append((pair["pawket"]["elapsed_seconds"], pair["yt_dlp"]["elapsed_seconds"]))
    p, y = [a for a, _ in matched], [b for _, b in matched]
    return {
        "tools": by_tool, "planned_measured_pairs": expected_pairs,
        "observed_pair_outcomes": dict(outcomes), "unstarted_pairs": expected_pairs - len(pairs),
        "matched_pairs": len(matched),
        "median_paired_speedup_yt_dlp_over_pawket": median([b / a for a, b in matched]),
        "ratio_of_matched_medians_yt_dlp_over_pawket": median(y) / median(p) if matched else None,
        "warmup_attempts_recorded": sum(row["phase"] == "warmup" for row in rows),
        "note": "Only successful, duration-matched measured pairs enter speedup metrics. "
                "Failures and missing pairs remain counted. These presets do not establish equal audio quality.",
    }


def write_json(path, value):
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(value, indent=2, allow_nan=False) + "\n", encoding="utf-8")
    temporary.replace(path)


def save_reports(directory, rows, expected_pairs):
    write_json(directory / "summary.json", summarize(rows, expected_pairs))
    fields = ["run_id", "phase", "repeat", "case_id", "url", "tool", "order_in_pair", "status",
              "elapsed_seconds", "copy_seconds", "validation_seconds", "duration_seconds", "bit_rate",
              "bytes", "artifact", "error"]
    with (directory / "runs.csv").open("w", newline="", encoding="utf-8") as stream:
        writer = csv.DictWriter(stream, fieldnames=fields, extrasaction="ignore")
        writer.writeheader()
        writer.writerows(rows)


def stop_process(process, graceful=False):
    if process.poll() is not None:
        return
    if graceful and os.name != "nt":
        process.send_signal(signal.SIGINT)
        try:
            process.wait(timeout=5)
            return
        except subprocess.TimeoutExpired:
            pass
    if os.name == "nt":
        subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                       stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10, check=False)
    else:
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait(timeout=5)


def start_process(command, **kwargs):
    return subprocess.Popen(command, stdin=subprocess.DEVNULL,
                            start_new_session=os.name != "nt", **kwargs)


def execute(command, timeout, log_path):
    with log_path.open("wb") as log:
        process = start_process(command, stdout=log, stderr=subprocess.STDOUT)
        try:
            return process.wait(timeout=timeout)
        finally:
            stop_process(process)


class PairingCode(HTMLParser):
    token = None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "meta" and attrs.get("name") == "pawket-token":
            self.token = attrs.get("content")


class ApiError(RuntimeError):
    """An explicit rejection, distinct from an unacknowledged submission."""


class Pawket:
    def __init__(self, args, directory):
        self.args, self.directory = args, directory
        self.base, self.token, self.process = None, None, None
        self.opener = build_opener(ProxyHandler({}))  # Loopback must never traverse a proxy.
        self.log = None

    def request(self, path, data=None, timeout=10):
        request = Request(self.base + path, headers={"X-Pawket-Token": self.token or ""})
        if data is not None:
            request.data = json.dumps(data).encode()
            request.add_header("Content-Type", "application/json")
        with self.opener.open(request, timeout=timeout) as response:
            return response.read()

    def api(self, path, data=None, timeout=10):
        try:
            return json.loads(self.request(path, data, timeout))
        except HTTPError as error:
            body = error.read(4096).decode(errors="replace")
            raise ApiError(f"HTTP {error.code}: {body}") from None

    def start(self):
        log_path = self.directory / "pawket.log"
        self.log = log_path.open("wb")
        env = {key: value for key, value in os.environ.items() if not key.startswith("PAWKET_")}
        command = [self.args.pawket, "--no-detect", "--ffmpeg", self.args.ffmpeg,
                   "--yt-dlp", self.args.yt_dlp, "serve", "--port", "0", "--output",
                   str(self.directory / "state")]
        started = time.monotonic()
        self.process = start_process(command, stdout=self.log, stderr=subprocess.STDOUT, env=env)
        while time.monotonic() - started < self.args.startup_timeout:
            if self.process.poll() is not None:
                raise RuntimeError("Pawket exited during startup; see pawket.log")
            match = re.search(r"Pawket is ready at (http://127\.0\.0\.1:\d+)",
                              log_path.read_text(encoding="utf-8", errors="replace"))
            if match:
                self.base = match[1]
                if self.api("/health")["status"] != "ok":
                    raise RuntimeError("Pawket health check failed")
                parser = PairingCode()
                parser.feed(self.request("/").decode())
                if not parser.token:
                    raise RuntimeError("Pawket did not provide a pairing code")
                self.token = parser.token
                return time.monotonic() - started
            time.sleep(0.05)
        raise TimeoutError("Pawket startup exceeded --startup-timeout")

    def cancel(self, job_id):
        # Best effort only: HTTP 200 or a terminal row does not prove that all
        # descendants exited. The caller stops the benchmark after uncertainty.
        try:
            self.api(f"/v1/jobs/{job_id}/cancel", {}, timeout=5)
        except Exception:
            pass

    def close(self):
        if self.process:
            stop_process(self.process, graceful=True)
        if self.log:
            self.log.close()


def measure_pawket(app, row, directory):
    started, job_id, terminal = time.monotonic(), None, False
    try:
        accepted = app.api("/v1/jobs", {"url": row["url"], "format_id": "quick-mp3",
                                      "client": "benchmark", "save_to_folder": False},
                           timeout=app.args.timeout)
        job_id = accepted["id"]
        jobs = accepted["jobs"]
        while True:
            job = next((job for job in jobs if job["id"] == job_id), None)
            if job is None:
                raise RuntimeError("The submitted job disappeared from the service")
            if job["status"] in TERMINAL:
                terminal = True
                row["elapsed_seconds"] = time.monotonic() - started
                if job["status"] != "done":
                    row.update(status=job["status"], error=json.dumps(job.get("error", {})))
                    return None
                row["status"] = "ok"
                path = job.get("url", "")
                if not path.startswith("/v1/files/"):
                    raise RuntimeError("Completed job has no local attachment")
                copied = time.monotonic()
                output = directory / "output.mp3"
                with app.opener.open(app.base + path, timeout=app.args.timeout) as response, output.open("wb") as dest:
                    shutil.copyfileobj(response, dest)
                row["copy_seconds"] = time.monotonic() - copied
                return output
            if job["status"] not in {"queued", "running"}:
                raise RuntimeError(f"Unknown job state: {job['status']}")
            remaining = app.args.timeout - (time.monotonic() - started)
            if remaining <= 0:
                raise TimeoutError("Pawket job exceeded --timeout")
            time.sleep(min(app.args.poll_interval, remaining))
            jobs = app.api("/v1/jobs", timeout=min(10, remaining))["jobs"]
    except BaseException as error:
        # Never start the comparison while an unobserved Pawket download is still running.
        row.setdefault("elapsed_seconds", time.monotonic() - started)
        rejected = job_id is None and isinstance(error, ApiError)
        uncertain = not terminal and not rejected
        if uncertain or isinstance(error, TimeoutError):
            row["stop_benchmark"] = True
        if uncertain and job_id is not None:
            app.cancel(job_id)
        raise


def measure_cli(args, row, directory):
    command = [args.yt_dlp, "--ignore-config", "--no-playlist", "--no-progress",
               "--ffmpeg-location", args.ffmpeg, "-f", "bestaudio/best", "-x",
               "--audio-format", "mp3", "--audio-quality", "128K", "-o",
               str(directory / "output.%(ext)s"), "--", row["url"]]
    code = execute(command, args.timeout, directory / "yt-dlp.log")
    if code:
        raise RuntimeError(f"yt-dlp exited {code}; see the run's yt-dlp.log")
    return directory / "output.mp3"


def validate_output(path, args, expected):
    data = json.loads(subprocess.check_output(
        [args.ffprobe, "-v", "error", "-select_streams", "a:0", "-show_entries",
         "stream=codec_name,bit_rate,duration:format=duration", "-of", "json", str(path)],
        stderr=subprocess.PIPE, timeout=args.timeout))
    stream = data.get("streams", [{}])[0]
    duration = float(stream.get("duration", data.get("format", {}).get("duration", "nan")))
    bitrate = int(stream.get("bit_rate", 0))
    if stream.get("codec_name") != "mp3" or abs(bitrate - 128000) > 1280:
        raise ValueError("Output is not a verified 128 kbps MP3 audio track")
    if not math.isfinite(duration) or duration <= 0:
        raise ValueError("Output has no valid positive duration")
    if expected is not None and not duration_agrees(duration, expected):
        raise ValueError(f"Duration {duration:.3f}s differs from expected {expected:.3f}s")
    if args.full_decode:
        if execute([args.ffmpeg, "-v", "error", "-xerror", "-i", str(path), "-f", "null", "-"],
                   args.timeout, path.parent / "decode.log"):
            raise ValueError("Full output decode failed; see decode.log")
    return {"duration_seconds": duration, "bit_rate": bitrate, "bytes": path.stat().st_size}


def attempt(args, app, specification, output):
    row = dict(specification)
    directory = output / f"{row['run_id']:04d}-{row['tool']}-{row['case_id']}"
    directory.mkdir()
    started = time.monotonic()
    try:
        path = measure_pawket(app, row, directory) if row["tool"] == "pawket" else measure_cli(args, row, directory)
        row.setdefault("elapsed_seconds", time.monotonic() - started)
        if path is None:
            return row
        row.update(status="ok", artifact=str(path.relative_to(output)))
        validating = time.monotonic()
        try:
            row.update(validate_output(path, args, row["expected_duration_seconds"]))
        except (OSError, ValueError, IndexError, subprocess.SubprocessError) as error:
            row.update(status="invalid_output", error=str(error)[:1000])
        finally:
            row["validation_seconds"] = time.monotonic() - validating
    except KeyboardInterrupt:
        row.update(status="interrupted", error="Benchmark interrupted by user", stop_benchmark=True)
    except (TimeoutError, subprocess.TimeoutExpired) as error:
        row.update(status="timeout", error=str(error)[:1000])
    except (OSError, RuntimeError, ValueError, KeyError) as error:
        row.update(status="failed", error=str(error)[:1000])
    row.setdefault("elapsed_seconds", time.monotonic() - started)
    return row


def identify(executable, version_flag):
    resolved = shutil.which(executable)
    if not resolved:
        raise ValueError(f"Executable not found: {executable}")
    path = Path(resolved).absolute()
    version = subprocess.check_output([str(path), version_flag], stderr=subprocess.STDOUT,
                                      timeout=15).decode(errors="replace").splitlines()[0]
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return str(path), {"path": str(path), "version": version, "sha256": digest.hexdigest()}


def main(argv=None):
    args = parse_args(argv)
    cases = load_cases(args.cases)
    plan = schedule(cases, args.repeats, args.warmup_rounds, args.seed)
    if args.dry_run:
        print(json.dumps({"presets": PRESETS, "schedule": plan}, indent=2))
        return 0
    if sys.platform not in {"linux", "darwin"}:
        raise ValueError("Live comparisons currently support Linux and macOS only; "
                         "standalone CLI cleanup relies on POSIX process groups. "
                         "--dry-run and offline accounting remain available.")
    versions = {}
    for name in ("pawket", "yt_dlp", "ffmpeg", "ffprobe"):
        path, versions[name] = identify(getattr(args, name), "-version" if name.startswith("ff") else "--version")
        setattr(args, name, path)
    output = args.output.absolute()
    output.mkdir(parents=True, exist_ok=False)
    metadata = {"schema_version": 1, "started_at": datetime.now(timezone.utc).isoformat(),
                "host": {"platform": platform.platform(), "machine": platform.machine(),
                         "cpu_count": os.cpu_count()}, "executables": versions, "presets": PRESETS,
                "options": {key: str(value) if isinstance(value, Path) else value for key, value in vars(args).items()},
                "schedule": plan, "completion": "running",
                "timing": "Pawket: submit to observed done; attachment copy and validation excluded. "
                          "yt-dlp: fresh process launch to exit; validation excluded. Polling adds up to "
                          "one interval plus HTTP overhead. API readiness is not extractor readiness. "
                          "Warmup attempts are recorded separately; cache state outside Pawket is not controlled."}
    write_json(output / "metadata.json", metadata)
    rows, app = [], Pawket(args, output)
    expected_pairs = len(cases) * args.repeats
    try:
        metadata["api_ready_seconds"] = app.start()
        write_json(output / "metadata.json", metadata)
        for specification in plan:
            row = attempt(args, app, specification, output)
            rows.append(row)
            with (output / "runs.jsonl").open("a", encoding="utf-8") as stream:
                stream.write(json.dumps(row, allow_nan=False) + "\n")
                stream.flush()
                os.fsync(stream.fileno())
            save_reports(output, rows, expected_pairs)
            print(f"{row['run_id']}/{len(plan)} {row['phase']} {row['tool']} {row['case_id']}: "
                  f"{row['status']} {row['elapsed_seconds']:.3f}s", flush=True)
            if row.get("stop_benchmark"):
                metadata["completion"] = "stopped"
                break
        else:
            metadata["completion"] = "completed"
    except KeyboardInterrupt:
        metadata["completion"] = "interrupted"
    except Exception as error:
        metadata.update(completion="failed", error=str(error)[:1000])
        print(str(error), file=sys.stderr)
    finally:
        try:
            app.close()
        except (OSError, subprocess.SubprocessError) as error:
            metadata.update(completion="failed", cleanup_error=str(error)[:1000])
        metadata["finished_at"] = datetime.now(timezone.utc).isoformat()
        write_json(output / "metadata.json", metadata)
        save_reports(output, rows, expected_pairs)
    print(json.dumps(summarize(rows, expected_pairs), indent=2))
    return 0 if metadata["completion"] == "completed" and all(row["status"] == "ok" for row in rows) else 1


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        print(f"Benchmark could not start: {error}", file=sys.stderr)
        sys.exit(2)
