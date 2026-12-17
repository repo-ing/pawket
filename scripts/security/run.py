#!/usr/bin/env python3
"""Replay Pawket's security checks against a real `pawket serve`.

Python 3.10+, standard library only. Every request goes to a server this
script starts on loopback; Pawket rejects the bad addresses before
connecting, so no outbound traffic is needed. The one exception is a public
DNS name that resolves to 127.0.0.1, which is skipped when DNS is offline.

Prints a table, refreshes a document's block with --write-doc, exits 1 when any check fails.
"""

from __future__ import annotations

import argparse
from dataclasses import dataclass, field
import json
from pathlib import Path
import subprocess
import sys
import tempfile
from typing import Callable
from urllib.error import HTTPError
from urllib.request import Request

sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "common"))
from doc_block import replace_block  # noqa: E402
from pawket_app import PawketApp, start_process, stop_process  # noqa: E402

MAX_BODY_BYTES = 8192
EVIL_ORIGIN = "https://evil.example"


@dataclass(frozen=True)
class Answer:
    status: int
    code: str | None
    headers: dict[str, str] = field(default_factory=dict)


@dataclass(frozen=True)
class Check:
    name: str
    send: Callable[[PawketApp], Answer]
    status: int
    code: str | None = None
    needs_dns: bool = False


def answer(app: PawketApp, path: str, data: dict | None = None, headers: dict | None = None,
           raw: bytes | None = None, method: str | None = None) -> Answer:
    try:
        request = Request(app.base + path, method=method,
                          headers={k: v for k, v in {"X-Pawket-Token": app.token, **(headers or {})}.items()
                                   if v is not None})
        if raw is not None or data is not None:
            request.data = raw if raw is not None else json.dumps(data).encode()
            request.add_header("Content-Type", "application/json")
        with app.opener.open(request, timeout=30) as response:
            body, status, received = response.read(), response.status, dict(response.headers)
    except HTTPError as error:
        body, status, received = error.read(4096), error.code, dict(error.headers)
    try:
        code = json.loads(body)["error"]["code"]
    except (ValueError, KeyError, TypeError):
        code = None
    return Answer(status, code, {k.lower(): v for k, v in received.items()})


def inspect(url: str) -> Callable[[PawketApp], Answer]:
    return lambda app: answer(app, "/v1/inspect", {"url": url})


def blocked(name: str, url: str, needs_dns: bool = False) -> Check:
    return Check(name, inspect(url), 422, "blocked_address", needs_dns)


def evil_preflight(app: PawketApp) -> Answer:
    result = answer(app, "/v1/inspect", method="OPTIONS", headers={
        "X-Pawket-Token": None, "Origin": EVIL_ORIGIN, "Access-Control-Request-Method": "POST"})
    allowed = result.headers.get("access-control-allow-origin")
    # Report a pass shape (status 0) only when the evil origin was not allowed.
    return Answer(0 if allowed not in {EVIL_ORIGIN, "*"} else result.status, None)


CHECKS = [
    Check("No pairing code", lambda app: answer(app, "/v1/inspect", {"url": "https://example.org/a.mp4"},
                                                headers={"X-Pawket-Token": None}), 401, "pairing_required"),
    Check("Wrong pairing code", lambda app: answer(app, "/v1/inspect", {"url": "https://example.org/a.mp4"},
                                                   headers={"X-Pawket-Token": "0" * 32}), 401, "pairing_required"),
    Check("Job list without pairing code", lambda app: answer(app, "/v1/jobs", headers={"X-Pawket-Token": None}),
          401, "pairing_required"),
    Check("Learned routes without pairing code", lambda app: answer(app, "/v1/routes", headers={"X-Pawket-Token": None}),
          401, "pairing_required"),
    Check("Foreign Host header (DNS rebinding)", lambda app: answer(
        app, "/v1/inspect", {"url": "https://example.org/a.mp4"},
        headers={"Host": "evil.example:" + app.base.rsplit(":", 1)[1]}), 403, "invalid_host"),
    Check("Foreign Origin with a valid code", lambda app: answer(
        app, "/v1/inspect", {"url": "https://example.org/a.mp4"}, headers={"Origin": EVIL_ORIGIN}),
          403, "origin_denied"),
    Check("CORS preflight from a foreign Origin is not allowed", evil_preflight, 0),
    Check("Malformed JSON", lambda app: answer(app, "/v1/inspect", raw=b"{not json"), 400, "invalid_request"),
    Check("Body over 8 KiB", lambda app: answer(
        app, "/v1/inspect", raw=json.dumps({"url": "https://example.org/" + "a" * MAX_BODY_BYTES}).encode()),
          413),
    Check("Made-up format id", lambda app: answer(
        app, "/v1/download", {"url": "https://example.org/a.mp4", "format_id": "original"}),
          409, "inspection_required"),
    Check("Unknown inspection plan", lambda app: answer(
        app, "/v1/download", {"url": "https://example.org/a.mp4", "format_id": "plan_0000_0"}),
          409, "inspection_expired"),
    # A wrong ticket for a real file is covered by the server's unit tests;
    # here, guessing a file id must not serve anything.
    Check("Guessed file id", lambda app: answer(
        app, "/v1/files/00000000000000000000000000000000?ticket=wrong", headers={"X-Pawket-Token": None}),
          404, "file_expired"),
    Check("Plain http:// link", inspect("http://example.org/a.mp4"), 422, "invalid_url"),
    Check("Link with a user name and password", inspect("https://user:pass@example.org/a.mp4"),
          422, "invalid_url"),
    Check("Non-HTTP scheme", inspect("file:///etc/passwd"), 422, "invalid_url"),
    blocked("Loopback address", "https://127.0.0.1/a.mp4"),
    blocked("Private network address", "https://192.168.1.1/a.mp4"),
    blocked("Private network address (10/8)", "https://10.0.0.1/a.mp4"),
    blocked("Cloud metadata address", "https://169.254.169.254/latest/meta-data/"),
    blocked("Carrier-grade NAT address", "https://100.64.0.1/a.mp4"),
    blocked("Unspecified address", "https://0.0.0.0/a.mp4"),
    blocked("Decimal-encoded loopback", "https://2130706433/a.mp4"),
    blocked("Hex-encoded loopback", "https://0x7f.0.0.1/a.mp4"),
    blocked("IPv6 loopback", "https://[::1]/a.mp4"),
    blocked("IPv6 unique local address", "https://[fd00::1]/a.mp4"),
    blocked("IPv4-mapped IPv6 loopback", "https://[::ffff:127.0.0.1]/a.mp4"),
    blocked("6to4 address embedding loopback", "https://[2002:7f00:1::]/a.mp4"),
    blocked("localhost", "https://localhost/a.mp4"),
    blocked("Subdomain of localhost", "https://pawket.localhost/a.mp4"),
    blocked("Home network name", "https://router.home.arpa/a.mp4"),
    blocked("Single-label intranet name", "https://intranet/a.mp4"),
    blocked("Non-standard port", "https://example.org:8443/a.mp4"),
    blocked("Public name that resolves to loopback", "https://127.0.0.1.nip.io/a.mp4", needs_dns=True),
]


def non_loopback_bind_refused(pawket: str) -> tuple[bool, str]:
    with tempfile.TemporaryDirectory() as directory:
        process = start_process([pawket, "--no-detect", "serve", "--host", "0.0.0.0", "--port", "0",
                                 "--output", directory], stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        try:
            output, _ = process.communicate(timeout=15)
        except subprocess.TimeoutExpired:
            stop_process(process)
            return False, "server kept running on 0.0.0.0"
    text = output.decode(errors="replace")
    return process.returncode != 0 and "loopback" in text, f"exit {process.returncode}"


def run_checks(app: PawketApp) -> list[dict]:
    rows = []
    for check in CHECKS:
        got = check.send(app)
        if check.needs_dns and got.code == "network_error":
            rows.append({"check": check.name, "result": "skipped", "got": "DNS unavailable"})
            continue
        ok = got.status == check.status and (check.code is None or got.code == check.code)
        expected = f"{check.status} {check.code or ''}".strip() if check.status else "refused"
        shown = f"{got.status} {got.code or ''}".strip() if got.status else "refused"
        rows.append({"check": check.name, "result": "pass" if ok else "fail",
                     "expected": expected, "got": shown})
    return rows


def render(rows: list[dict]) -> str:
    lines = ["| Check | Expected | Got | Result |", "| --- | --- | --- | --- |"]
    for row in rows:
        lines.append(f"| {row['check']} | {row.get('expected', '')} | {row['got']} | {row['result']} |")
    return "\n".join(lines) + "\n"


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--pawket", default="target/release/pawket")
    parser.add_argument("--write-doc", type=Path, help="refresh the security block of this Markdown file")
    args = parser.parse_args(argv)
    with tempfile.TemporaryDirectory() as directory:
        app = PawketApp(args.pawket, ["--no-detect"], directory)
        try:
            app.start()
            rows = run_checks(app)
        finally:
            app.close()
    refused, detail = non_loopback_bind_refused(args.pawket)
    rows.append({"check": "Serving on a non-loopback address", "expected": "refused",
                 "got": "refused" if refused else detail, "result": "pass" if refused else "fail"})
    table = render(rows)
    print(table)
    if args.write_doc:
        document = args.write_doc.read_text(encoding="utf-8")
        args.write_doc.write_text(replace_block(document, "security", table), encoding="utf-8")
    failed = [row["check"] for row in rows if row["result"] == "fail"]
    print(f"{len(rows) - len(failed)} of {len(rows)} checks passed." + (f" Failed: {', '.join(failed)}" if failed else ""))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
