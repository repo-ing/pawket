"""Start a local `pawket serve` and talk to its API, for test scripts.

Python 3.10+, standard library only. Shared by the benchmark, the provider
compatibility matrix and the security checks, so all three exercise the same
request path a real client uses: the pairing code from the page, then JSON
over loopback with `X-Pawket-Token`.
"""

from html.parser import HTMLParser
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import signal
import subprocess
import time
from urllib.error import HTTPError
from urllib.request import ProxyHandler, Request, build_opener

READY_LINE = re.compile(r"Pawket is ready at (http://127\.0\.0\.1:\d+)")
TERMINAL = {"done", "failed", "cancelled", "interrupted"}


class PairingCode(HTMLParser):
    token = None

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "meta" and attrs.get("name") == "pawket-token":
            self.token = attrs.get("content")


class ApiError(RuntimeError):
    """An explicit rejection, distinct from an unacknowledged submission."""

    def __init__(self, message, status=None, body=""):
        super().__init__(message)
        self.status = status
        self.body = body

    @property
    def code(self):
        """The `error.code` of a JSON error body, or None."""
        try:
            return json.loads(self.body)["error"]["code"]
        except (ValueError, KeyError, TypeError):
            return None

    @property
    def message(self):
        try:
            return json.loads(self.body)["error"]["message"]
        except (ValueError, KeyError, TypeError):
            return self.body


def stop_process(process, graceful=False):
    """Stop a process started by `start_process`, including its children
    (yt-dlp, FFmpeg) that may outlive it in the same process group."""
    if process.poll() is not None:
        kill_group(process)
        return
    if graceful and os.name != "nt":
        process.send_signal(signal.SIGINT)
        try:
            process.wait(timeout=5)
            kill_group(process)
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


def kill_group(process):
    if os.name == "nt":
        return
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except (ProcessLookupError, PermissionError):
        pass


def start_process(command, **kwargs):
    return subprocess.Popen(command, stdin=subprocess.DEVNULL,
                            start_new_session=os.name != "nt", **kwargs)


def identify(executable, version_flag):
    """Absolute path plus the version line and SHA-256 of an executable."""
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


LOG_TAIL_LINES = 20


def log_tail(path, lines=LOG_TAIL_LINES):
    """The last lines of a log, so a failure explains itself where it is shown."""
    try:
        text = Path(path).read_text(encoding="utf-8", errors="replace")
    except OSError as error:
        return f"(could not read {path}: {error})"
    return "\n".join(text.splitlines()[-lines:]) or "(the log is empty)"


class PawketApp:
    """One `pawket serve` process on a free loopback port.

    `engine_args` go before `serve`, e.g. `["--no-detect", "--yt-dlp", path]`.
    The environment drops every PAWKET_* variable so local settings cannot
    leak into a measurement.
    """

    def __init__(self, executable, engine_args, directory, startup_timeout=30.0):
        self.executable, self.engine_args = executable, list(engine_args)
        self.directory, self.startup_timeout = Path(directory), startup_timeout
        self.base, self.token, self.process, self.log = None, None, None, None
        self.opener = build_opener(ProxyHandler({}))  # Loopback must never traverse a proxy.

    def request(self, path, data=None, timeout=10, headers=None, raw=None, method=None):
        merged = {"X-Pawket-Token": self.token or ""}
        merged.update(headers or {})
        request = Request(self.base + path, headers={k: v for k, v in merged.items() if v is not None},
                          method=method)
        if raw is not None:
            request.data = raw
        elif data is not None:
            request.data = json.dumps(data).encode()
        if request.data is not None and "Content-Type" not in merged:
            request.add_header("Content-Type", "application/json")
        with self.opener.open(request, timeout=timeout) as response:
            return response.read()

    def api(self, path, data=None, timeout=10):
        try:
            return json.loads(self.request(path, data, timeout))
        except HTTPError as error:
            body = error.read(4096).decode(errors="replace")
            raise ApiError(f"HTTP {error.code}: {body}", error.code, body) from None

    def start(self):
        """Start the server; returns seconds until it answered requests."""
        log_path = self.directory / "pawket.log"
        self.log = log_path.open("wb")
        env = {key: value for key, value in os.environ.items() if not key.startswith("PAWKET_")}
        command = [self.executable, *self.engine_args, "serve", "--port", "0", "--output",
                   str(self.directory / "state")]
        started = time.monotonic()
        self.process = start_process(command, stdout=self.log, stderr=subprocess.STDOUT, env=env)
        while time.monotonic() - started < self.startup_timeout:
            if self.process.poll() is not None:
                raise RuntimeError(f"Pawket exited during startup:\n{log_tail(log_path)}")
            match = READY_LINE.search(log_path.read_text(encoding="utf-8", errors="replace"))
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
        raise TimeoutError("Pawket startup exceeded the startup timeout")

    def cancel(self, job_id):
        # Best effort only: HTTP 200 or a terminal row does not prove that all
        # descendants exited. Callers stop after uncertainty.
        try:
            self.api(f"/v1/jobs/{job_id}/cancel", {}, timeout=5)
        except Exception:
            pass

    def close(self):
        if self.process:
            stop_process(self.process, graceful=True)
        if self.log:
            self.log.close()
