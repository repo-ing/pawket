#!/usr/bin/env python3
"""Run Pawket's live provider compatibility matrix.

Python 3.10+, standard library only. Starts `pawket serve`, then for each
case in cases.json finds the link's files through the local API, saves the
chosen one as a background job, and checks the file with ffprobe (and a full
FFmpeg decode). Results go to a new directory as results.json and matrix.md;
--write-doc also refreshes the generated block of docs/RELIABILITY.md.

Statuses: pass; fail (Pawket did the wrong thing); blocked (the provider
refused this network, e.g. a bot check or HTTP 429); skipped (a required
media tool is not configured). Exit code 1 when anything failed, 2 when the
run could not start.
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import time
from typing import Any

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE.parent / "common"))
from doc_block import replace_block  # noqa: E402
from pawket_app import TERMINAL, ApiError, PawketApp, identify  # noqa: E402
import checks  # noqa: E402

RETRY_PAUSE_SECONDS = 10.0


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pawket", default="target/release/pawket")
    parser.add_argument("--yt-dlp", dest="yt_dlp", default="yt-dlp", help="'' to run without yt-dlp")
    parser.add_argument("--ffmpeg", default="ffmpeg", help="'' to run without FFmpeg")
    parser.add_argument("--ffprobe", default="ffprobe")
    parser.add_argument("--cases", type=Path, default=HERE / "cases.json")
    parser.add_argument("--only", default="", help="comma-separated case ids")
    parser.add_argument("--output", type=Path, required=True, help="new directory; never overwritten")
    parser.add_argument("--network", default="unspecified",
                        help="where this ran, e.g. 'home broadband' or 'GitHub runner'")
    parser.add_argument("--inspect-timeout", type=float, default=90.0)
    parser.add_argument("--save-timeout", type=float, default=300.0)
    parser.add_argument("--no-decode", action="store_true", help="skip the full FFmpeg decode")
    parser.add_argument("--write-doc", type=Path, help="refresh the generated block of this Markdown file")
    parser.add_argument("--dry-run", action="store_true", help="validate and list cases only")
    return parser.parse_args(argv)


def load_cases(path: Path, only: str) -> list[dict[str, Any]]:
    cases = checks.validate_cases(json.loads(path.read_text(encoding="utf-8")))
    wanted = {name.strip() for name in only.split(",") if name.strip()}
    unknown = wanted - {case["id"] for case in cases}
    if unknown:
        raise ValueError(f"Unknown case ids: {', '.join(sorted(unknown))}")
    return [case for case in cases if not wanted or case["id"] in wanted]


def wait_for_job(app: PawketApp, job_id: str, jobs: list[dict[str, Any]], timeout: float) -> dict[str, Any]:
    started = time.monotonic()
    while True:
        job = next((job for job in jobs if job["id"] == job_id), None)
        if job is None:
            raise RuntimeError("The submitted job disappeared")
        if job["status"] in TERMINAL:
            return job
        if time.monotonic() - started > timeout:
            app.cancel(job_id)
            raise TimeoutError("save exceeded --save-timeout")
        time.sleep(0.25)
        jobs = app.api("/v1/jobs", timeout=10)["jobs"]


def save(app: PawketApp, case: dict[str, Any], format_id: str, directory: Path, timeout: float) -> Path:
    accepted = app.api("/v1/jobs", {"url": case["url"], "format_id": format_id, "client": "compat",
                                    "save_to_folder": False}, timeout=timeout)
    job = wait_for_job(app, accepted["id"], accepted["jobs"], timeout)
    if job["status"] != "done":
        error = job.get("error") or {}
        raise ApiError(f"job {job['status']}", body=json.dumps({"error": error}))
    link = job.get("url", "")
    if not link.startswith("/v1/files/"):
        raise RuntimeError("The finished job has no file link")
    path = directory / f"{case['id']}{Path(job.get('filename', '')).suffix}"
    with app.opener.open(app.base + link, timeout=timeout) as response, path.open("wb") as out:
        shutil.copyfileobj(response, out)
    return path


# Enough of a file's start to tell media from an error page.
FILE_HEAD_BYTES = 64

class UnreadableFile(Exception):
    """ffprobe could not read a saved file; the message says what was saved."""


def describe_unreadable(path: Path, stderr: bytes) -> str:
    size = path.stat().st_size if path.exists() else 0
    head = path.read_bytes()[:FILE_HEAD_BYTES] if size else b""
    reason = stderr.decode(errors="replace").strip()[-400:] or "no error output"
    return f"ffprobe could not read the saved file ({size} bytes, starts {head!r}): {reason}"


def probe(path: Path, args: argparse.Namespace) -> dict[str, Any]:
    probed = subprocess.run(
        [args.ffprobe, "-v", "error", "-show_entries",
         "format=format_name,duration:stream=codec_type,codec_name,width,height:stream_disposition=attached_pic",
         "-of", "json", str(path)], capture_output=True, timeout=60, check=False)
    if probed.returncode != 0:
        raise UnreadableFile(describe_unreadable(path, probed.stderr))
    data = json.loads(probed.stdout)
    if not args.no_decode and args.ffmpeg:
        decoded = subprocess.run([args.ffmpeg, "-v", "error", "-xerror", "-i", str(path), "-f", "null", "-"],
                                 capture_output=True, timeout=300, check=False)
        data["decode_ok"] = decoded.returncode == 0
    return data


def attempt(app: PawketApp, case: dict[str, Any], args: argparse.Namespace, directory: Path) -> dict[str, Any]:
    result: dict[str, Any] = {key: case[key] for key in ("id", "provider", "situation", "url")}
    started = time.monotonic()
    try:
        info = app.api("/v1/inspect", {"url": case["url"]}, timeout=args.inspect_timeout)
    except ApiError as error:
        rule = case["expect"] if "error" in case["expect"] else None
        result["status"], result["problems"] = checks.check_error(rule, error.code, error.message)
        result.update(error_code=error.code, seconds=time.monotonic() - started)
        if result["status"] == "pass":
            result["evidence"] = f"`{error.code}`: {error.message}"
        return result
    result.update(route=info.get("provider"), formats=len(info.get("formats", [])))
    problems = checks.check_inspection(case, info)
    evidence = [checks.plural(result["formats"], "format")]
    plan = case.get("save")
    if plan and not problems:
        try:
            path = save(app, case, checks.choose_format(info, plan["pick"]), directory, args.save_timeout)
            try:
                if "error" in plan:
                    raise RuntimeError(f"saved a file, expected {' or '.join(plan['error'])}")
                facts = probe(path, args)
                problems += checks.check_saved(plan, facts)
                if facts.get("decode_ok") is False:
                    problems.append("the file did not decode cleanly")
                evidence.append(f"saved {checks.describe_file(facts, path.stat().st_size)}")
            finally:
                path.unlink(missing_ok=True)  # Keep results small; the evidence is recorded.
        except ApiError as error:
            status, more = checks.check_error(plan if "error" in plan else None, error.code, error.message)
            if status == "pass":
                evidence.append(f"saving refused with `{error.code}`: {error.message}")
            result.update(status=status, problems=problems + more, error_code=error.code,
                          seconds=time.monotonic() - started, evidence="; ".join(evidence))
            return result
    result.update(status="fail" if problems else "pass", problems=problems,
                  evidence="; ".join(evidence), seconds=time.monotonic() - started)
    return result


def run_case(app: PawketApp, case: dict[str, Any], args: argparse.Namespace, directory: Path,
             available: set[str]) -> dict[str, Any]:
    missing = checks.missing_tools(case, available)
    if missing:
        return {**{key: case[key] for key in ("id", "provider", "situation", "url")},
                "status": "skipped", "problems": [f"needs {', '.join(missing)}"]}
    try:
        result = attempt(app, case, args, directory)
        if checks.should_retry(result):
            time.sleep(RETRY_PAUSE_SECONDS)
            first = result
            result = attempt(app, case, args, directory)
            result["first_attempt"] = {key: first.get(key) for key in ("status", "error_code", "problems")}
    except Exception as error:  # One broken row must not lose the report for the others.
        result = {**{key: case[key] for key in ("id", "provider", "situation", "url")},
                  "status": "fail", "problems": [f"{type(error).__name__}: {error}"[:500]]}
    return result


def describe_host() -> str:
    if sys.platform == "darwin":
        return f"macOS {platform.mac_ver()[0]} {platform.machine()}"
    return f"{platform.system()} {platform.release()} {platform.machine()}"


def write_json(path: Path, value: Any) -> None:
    temporary = path.with_suffix(path.suffix + ".tmp")
    temporary.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    temporary.replace(path)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    if args.write_doc and args.only:
        raise ValueError("--write-doc publishes the whole matrix; drop --only")
    cases = load_cases(args.cases, args.only)
    if args.dry_run:
        for case in cases:
            print(f"{case['id']}: {case['provider']} · {case['situation']}")
        return 0
    executables: dict[str, Any] = {}
    args.pawket, executables["pawket"] = identify(args.pawket, "--version")
    engine_args = ["--no-detect"]
    available: set[str] = set()
    for tool, flag, attribute in (("yt-dlp", "--version", "yt_dlp"), ("ffmpeg", "-version", "ffmpeg")):
        if getattr(args, attribute):
            path, executables[tool] = identify(getattr(args, attribute), flag)
            setattr(args, attribute, path)
            engine_args += [f"--{tool}", path]
            available.add(tool)
    args.ffprobe, executables["ffprobe"] = identify(args.ffprobe, "-version")
    output = args.output.absolute()
    output.mkdir(parents=True, exist_ok=False)
    metadata = {"schema_version": 1, "date": datetime.now(timezone.utc).date().isoformat(),
                "started_at": datetime.now(timezone.utc).isoformat(), "platform": describe_host(),
                "network": args.network, "executables": executables}
    app = PawketApp(args.pawket, engine_args, output, startup_timeout=30.0)
    results: list[dict[str, Any]] = []
    try:
        app.start()
        for number, case in enumerate(cases, 1):
            result = run_case(app, case, args, output, available)
            results.append(result)
            print(f"{number}/{len(cases)} {case['id']}: {result['status']}"
                  + (f" ({'; '.join(result['problems'])})" if result.get("problems") else ""), flush=True)
            write_json(output / "results.json", {"metadata": metadata, "results": results})
    finally:
        app.close()
    metadata["finished_at"] = datetime.now(timezone.utc).isoformat()
    write_json(output / "results.json", {"metadata": metadata, "results": results})
    matrix = checks.render_matrix(metadata, results)
    (output / "matrix.md").write_text(matrix, encoding="utf-8")
    if args.write_doc:
        document = args.write_doc.read_text(encoding="utf-8")
        args.write_doc.write_text(replace_block(document, "compat", matrix), encoding="utf-8")
    print(checks.summary_line(results).replace("**", ""))
    step_summary = os.environ.get("GITHUB_STEP_SUMMARY")
    if step_summary:
        with open(step_summary, "a", encoding="utf-8") as stream:
            stream.write("## Provider compatibility\n\n" + matrix)
    return 1 if any(result["status"] == "fail" for result in results) else 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
        print(f"The compatibility run could not start: {error}", file=sys.stderr)
        sys.exit(2)
