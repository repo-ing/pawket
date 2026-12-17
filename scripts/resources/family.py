"""A program and everything it started: what an app costs as a whole, not
just its first process. Desktop apps keep helpers running (Electron
renderers, a warm yt-dlp), and leaving them out understates the cost."""
from __future__ import annotations

import platform
import subprocess
import time
from dataclasses import dataclass, replace
from typing import Callable, Iterable

import measure

PS_COLUMNS = ["pid=", "ppid=", "rss=", "time=", "comm="]


@dataclass(frozen=True)
class Process:
    pid: int
    ppid: int
    rss_bytes: int
    cpu_s: float
    command: str


Table = dict[int, Process]


def parse_table(text: str) -> Table:
    """Rows of `ps -axo pid=,ppid=,rss=,time=,comm=`, by process ID."""
    table: Table = {}
    for line in text.splitlines():
        fields = line.split(maxsplit=4)
        if len(fields) != 5:
            continue
        try:
            pid, ppid, rss = int(fields[0]), int(fields[1]), int(fields[2])
            cpu_s = measure.clock_seconds(fields[3])
        except ValueError:
            continue
        table[pid] = Process(pid, ppid, rss * measure.KIB, cpu_s, fields[4])
    return table


def family(table: Table, roots: Iterable[int]) -> set[int]:
    """The roots still running, and every process they started, however deep."""
    children: dict[int, list[int]] = {}
    for process in table.values():
        children.setdefault(process.ppid, []).append(process.pid)
    found: set[int] = set()
    waiting = [pid for pid in roots if pid in table]
    while waiting:
        pid = waiting.pop()
        if pid not in found:
            found.add(pid)
            waiting.extend(children.get(pid, []))
    return found


def inside(table: Table, folder: str) -> set[int]:
    """Processes running a program from inside `folder`, such as an app bundle."""
    prefix = folder.rstrip("/") + "/"
    return {pid for pid, process in table.items() if process.command.startswith(prefix)}


def idle(first: Table, last: Table, pids: set[int], seconds: float,
         energy: float | None = None) -> measure.Idle:
    """Memory held at the end, and CPU used between the samples, by `pids`.
    A process that started in between counts all the CPU it used."""
    present = [last[pid] for pid in pids if pid in last]
    used = sum(max(process.cpu_s - (first[process.pid].cpu_s if process.pid in first else 0.0), 0.0)
               for process in present)
    return measure.Idle(rss_bytes=sum(process.rss_bytes for process in present), cpu_s=used,
                        seconds=seconds, energy_impact=energy, processes=len(present),
                        largest_rss_bytes=max((process.rss_bytes for process in present), default=0))


@dataclass(frozen=True)
class Reading:
    """One process in `top`'s second sample: energy impact, and physical
    footprint (memory Activity Monitor shows, not counting shared pages)."""
    power: float
    footprint_bytes: int


SIZE_UNITS = {"B": 1, "K": 1024, "M": 1024 ** 2, "G": 1024 ** 3, "T": 1024 ** 4}


def parse_size(text: str) -> int:
    """A `top` size such as 1808K or 23M+; the sign marks a change since
    the last sample."""
    value = text.rstrip("+-")
    if not value or value[-1] not in SIZE_UNITS:
        raise ValueError(f"not a size: {text!r}")
    return int(float(value[:-1]) * SIZE_UNITS[value[-1]])


def parse_top(report: str, pids: set[int]) -> dict[int, Reading] | None:
    """Each of `pids`' reading from the second of two
    `top -l 2 -stats pid,mem,power` samples. The first sample has no
    interval behind it and always reads 0.0, so a report without a
    readable second sample gives None, never zeros."""
    samples: list[dict[int, list[str]]] = []
    for line in report.splitlines():
        fields = line.split()
        if fields[:1] == ["PID"]:
            samples.append({})
        elif samples and len(fields) == 3 and fields[0].isdigit() and int(fields[0]) in pids:
            samples[-1][int(fields[0])] = fields[1:]
    if len(samples) != 2 or not samples[1]:
        return None
    try:
        return {pid: Reading(float(power), parse_size(mem))
                for pid, (mem, power) in samples[1].items()}
    except ValueError:
        return None


def new_system_helpers(before: Table, now: Table) -> set[int]:
    """System services launchd started since `before`, such as the WebKit
    processes behind an app's web view. They aren't the app's children, so
    they belong to it only if they also end when it quits."""
    return {pid for pid, process in now.items()
            if pid not in before and process.ppid == 1 and process.command.startswith("/System/")
            and "/XPCServices/" in process.command}


@dataclass(frozen=True)
class Watched:
    """Two samples of a program and what it runs, with `top`'s readings."""
    first: Table
    last: Table
    pids: frozenset[int]
    seconds: float
    readings: dict[int, Reading] | None

    def idle(self, leave_out: frozenset[int] | set[int] = frozenset()) -> measure.Idle:
        pids = self.pids - leave_out
        read = [reading for pid, reading in (self.readings or {}).items() if pid in pids]
        base = idle(self.first, self.last, set(pids), self.seconds)
        if not read:
            return base
        return replace(base, energy_impact=sum(reading.power for reading in read),
                       footprint_bytes=sum(reading.footprint_bytes for reading in read),
                       largest_footprint_bytes=max(reading.footprint_bytes for reading in read))


def snapshot() -> Table:
    done = subprocess.run(["ps", "-ax", "-o", ",".join(PS_COLUMNS)], capture_output=True,
                          text=True, errors="replace", check=True)
    return parse_table(done.stdout)


def watch_top(pids: set[int], seconds: int) -> dict[int, Reading] | None:
    """Wait `seconds`; on macOS, read each of `pids`' energy impact over that
    time and its footprint at the end. Elsewhere there are no such figures."""
    if platform.system() != "Darwin" or not pids:
        time.sleep(seconds)
        return None
    command = ["top", "-l", "2", "-s", str(seconds), "-stats", "pid,mem,power"]
    for pid in sorted(pids):
        command += ["-pid", str(pid)]
    try:
        done = subprocess.run(command, capture_output=True, text=True, errors="replace",
                              timeout=seconds + 60)
    except (subprocess.TimeoutExpired, OSError):
        return None
    return parse_top(done.stdout, pids) if done.returncode == 0 else None


def watch(roots: Callable[[Table], set[int]], seconds: int) -> Watched:
    """Watch a program and everything it started for `seconds`."""
    first = snapshot()
    pids = family(first, roots(first))
    if not pids:
        raise RuntimeError("nothing to watch: the program isn't running")
    started = time.monotonic()
    readings = watch_top(pids, seconds)
    last = snapshot()
    return Watched(first, last, frozenset(family(last, roots(last))),
                   time.monotonic() - started, readings)
