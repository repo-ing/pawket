"""Checks "Always ready" and opening Pawket twice against a real `pawket serve`.

Python 3.10+, standard library only, on a Mac. Everything happens in a home
folder made for the test, so nothing on this computer starts by itself after.

  python3 scripts/tests/always_ready.py path/to/pawket
"""
import json
import os
from pathlib import Path
import plistlib
import re
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request

APP = "/Applications/Pawket.app"


def ask(address, path, token=None, post=False):
    headers = {"Content-Type": "application/json"}
    if token:
        headers["X-Pawket-Token"] = token
    request = urllib.request.Request(address + path, b"{}" if post else None, headers)
    try:
        with urllib.request.urlopen(request, timeout=10) as answer:
            return answer.status, answer.read().decode()
    except urllib.error.HTTPError as error:
        return error.code, error.read().decode()


def until(what, seen, seconds=15):
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        if seen():
            return
        time.sleep(0.1)
    raise SystemExit(f"Still not so after {seconds} s: {what}")


def awake(pid):
    """Whether a caffeinate waits for this Pawket."""
    said = subprocess.run(["/bin/ps", "-Ao", "command"], capture_output=True, text=True).stdout
    return f"caffeinate -s -w {pid}\n" in said


def start(pawket, home, app, port="0"):
    tools = home / "bin"
    tools.mkdir(exist_ok=True)
    # Instead of a browser: writes down what it was asked to open.
    opener = tools / "open"
    opener.write_text(f'#!/bin/sh\necho "$1" >> "{home}/opened"\n')
    opener.chmod(0o755)
    env = {"HOME": str(home), "PATH": f"{tools}:/usr/bin:/bin", "PAWKET_PHONE_ADDRESS": "127.0.0.1"}
    if app:
        env["PAWKET_APP"] = app
    process = subprocess.Popen(
        [pawket, "--no-detect", "serve", "--port", port, "--output", str(home / "saves")] + (["--open"] if port != "0" else []),
        env=env, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
    lines = []
    for line in process.stderr:
        lines.append(line)
        if found := re.search(r"Pawket is (?:ready|already open) at (http://\S+)", line):
            return process, found[1]
    raise SystemExit("Pawket didn't start: " + "".join(lines))


def stop(process):
    process.terminate()
    process.wait(timeout=20)
    process.stderr.close()


def main():
    pawket = str(Path(sys.argv[1]).resolve())
    with tempfile.TemporaryDirectory(prefix="pawket-always-") as folder:
        home = Path(folder)
        item = home / "Library/LaunchAgents/app.repoing.pawket.start.plist"
        process, address = start(pawket, home, APP)
        try:
            token = re.search(r'name="pawket-token" content="([^"]+)"', ask(address, "/")[1])[1]
            view = lambda path="", post=False: json.loads(ask(address, "/v1/always" + path, token, post)[1])
            assert ask(address, "/v1/always")[0] == 401, "read without the page's key"
            assert ask(address, "/v1/always/on", post=True)[0] == 401, "changed without the page's key"
            assert ask(address, "/v1/always/maybe", token, post=True)[0] == 404
            assert view() == {"can": True, "on": False} and not item.exists(), "on before anyone asked"

            assert view("/on", post=True) == {"can": True, "on": True}
            said = plistlib.loads(item.read_bytes())
            assert said["ProgramArguments"] == [APP + "/Contents/MacOS/Pawket", "--at-login"], said
            assert said["RunAtLoad"] is True and "KeepAlive" not in said, said
            time.sleep(1.5)
            assert not awake(process.pid), "awake for no phone"

            ask(address, "/v1/phone/on", token, post=True)
            until("the Mac stays awake for phones", lambda: awake(process.pid))
            assert view("/off", post=True) == {"can": True, "on": False} and not item.exists()
            until("it may sleep again", lambda: not awake(process.pid))

            view("/on", post=True)
            until("awake again", lambda: awake(process.pid))
            ask(address, "/v1/phone/off", token, post=True)
            assert view() == {"can": True, "on": False} and not item.exists(), "opens for phones that can't use it"
            until("it may sleep again", lambda: not awake(process.pid))

            # Opened again while it is open, as by someone who sees no window.
            port = address.rsplit(":", 1)[1]
            second, place = start(pawket, home, None, port)
            assert second.wait(timeout=20) == 0, "a second Pawket has to end well"
            second.stderr.close()
            assert place == address and (home / "opened").read_text() == address + "/\n"
            assert ask(address, "/health")[0] == 200, "the first Pawket went on"

            view("/on", post=True)
            ask(address, "/v1/phone/on", token, post=True)
            until("awake", lambda: awake(process.pid))
        finally:
            stop(process)
        until("nothing keeps the Mac awake after Pawket", lambda: not awake(process.pid))

        process, address = start(pawket, home, None)
        try:
            token = re.search(r'name="pawket-token" content="([^"]+)"', ask(address, "/")[1])[1]
            assert json.loads(ask(address, "/v1/always", token)[1]) == {"can": False, "on": False}, "offered without the app"
            assert ask(address, "/v1/always/on", token, post=True)[0] == 404
        finally:
            stop(process)

        process, address = start(pawket, home, "/Volumes/Pawket/Pawket.app")
        try:
            token = re.search(r'name="pawket-token" content="([^"]+)"', ask(address, "/")[1])[1]
            status, said = ask(address, "/v1/always/on", token, post=True)
            assert status == 409 and "Applications" in json.loads(said)["error"]["message"], said
        finally:
            stop(process)
    print("ok: off at first, on, awake with a phone, off, opened twice, without the app, from a disk image")


main()
