"""Reading resource figures: `/usr/bin/time` reports, `ps` samples, `top`
energy samples, and summaries of repeated runs.

Pure functions only, so every rule is covered by test_measure.py.
"""
from __future__ import annotations

from collections.abc import Iterable
from dataclasses import dataclass, asdict
import re
import statistics
from typing import Any

KIB = 1024
MIB = KIB * KIB


@dataclass(frozen=True)
class Usage:
    """What one finished process tree used. CPU covers every program the
    command started; peak memory is the largest single one of them."""
    wall_s: float
    user_s: float
    sys_s: float
    peak_rss_bytes: int
    instructions: int | None = None
    peak_footprint_bytes: int | None = None

    @property
    def cpu_s(self) -> float:
        return self.user_s + self.sys_s

    def to_json(self) -> dict[str, Any]:
        return {**asdict(self), "cpu_s": round(self.cpu_s, 4)}


_MAC_TIMES = re.compile(r"([\d.]+) real\s+([\d.]+) user\s+([\d.]+) sys")
_MAC_FIELD = re.compile(r"^\s*(\d+)\s+(.+?)\s*$")


def parse_time(report: str) -> Usage:
    """Read `/usr/bin/time -l` (macOS) or `/usr/bin/time -v` (Linux)."""
    times = _MAC_TIMES.search(report)
    if times:
        fields = {}
        for line in report.splitlines():
            match = _MAC_FIELD.match(line)
            if match:
                fields[match.group(2)] = int(match.group(1))
        if "maximum resident set size" not in fields:
            raise ValueError("time -l report has no maximum resident set size")
        return Usage(
            wall_s=float(times.group(1)),
            user_s=float(times.group(2)),
            sys_s=float(times.group(3)),
            peak_rss_bytes=fields["maximum resident set size"],
            # Both count the measured program alone, not what it starts.
            instructions=fields.get("instructions retired"),
            peak_footprint_bytes=fields.get("peak memory footprint"),
        )
    return _parse_gnu_time(report)


def _parse_gnu_time(report: str) -> Usage:
    values = {}
    for line in report.splitlines():
        key, _, value = line.strip().partition(": ")
        if value:
            values[key] = value.strip()
    try:
        return Usage(
            wall_s=clock_seconds(values["Elapsed (wall clock) time (h:mm:ss or m:ss)"]),
            user_s=float(values["User time (seconds)"]),
            sys_s=float(values["System time (seconds)"]),
            peak_rss_bytes=int(values["Maximum resident set size (kbytes)"]) * KIB,
        )
    except KeyError as missing:
        raise ValueError(f"time report has no {missing}") from None


def clock_seconds(text: str) -> float:
    """`[[dd-]hh:]mm:ss[.ff]`, as `ps -o time` and GNU time print it."""
    days, _, clock = text.strip().rpartition("-")
    try:
        parts = [float(part) for part in clock.split(":")]
    except ValueError:
        raise ValueError(f"not a clock time: {text!r}") from None
    if not 1 <= len(parts) <= 3:
        raise ValueError(f"not a clock time: {text!r}")
    total = 0.0
    for part in parts:
        total = total * 60 + part
    return total + (int(days) * 86_400 if days else 0)


def parse_ps_sample(line: str) -> tuple[int, float]:
    """One `ps -o rss=,time=` line: resident bytes and CPU seconds so far."""
    fields = line.split()
    if len(fields) != 2:
        raise ValueError(f"not a ps sample: {line!r}")
    return int(fields[0]) * KIB, clock_seconds(fields[1])


def parse_top_power(report: str, pid: int) -> float | None:
    """The energy impact in the second of two `top -l 2 -stats pid,power`
    samples. The first sample has no interval behind it and always reads
    0.0, so a report without a second sample for `pid` gives None."""
    samples: list[list[str]] = []
    for line in report.splitlines():
        fields = line.split()
        if fields[:1] == ["PID"]:
            samples.append([])
        elif samples and len(fields) == 2 and fields[0] == str(pid):
            samples[-1].append(fields[1])
    if len(samples) != 2 or len(samples[1]) != 1:
        return None
    try:
        return float(samples[1][0])
    except ValueError:
        return None


@dataclass(frozen=True)
class Idle:
    """A server left alone: memory and the CPU it uses doing nothing."""
    rss_bytes: int
    cpu_s: float
    seconds: float
    energy_impact: float | None = None

    @property
    def cpu_percent(self) -> float:
        return 100 * self.cpu_s / self.seconds if self.seconds else 0.0

    def to_json(self) -> dict[str, Any]:
        return {**asdict(self), "cpu_percent": round(self.cpu_percent, 3)}


def idle_from_samples(first: str, last: str, seconds: float,
                      energy_impact: float | None = None) -> Idle:
    """Idle use between two `ps` samples taken `seconds` apart."""
    _, cpu_before = parse_ps_sample(first)
    rss_after, cpu_after = parse_ps_sample(last)
    return Idle(rss_bytes=rss_after, cpu_s=max(cpu_after - cpu_before, 0.0), seconds=seconds,
                energy_impact=energy_impact)


@dataclass(frozen=True)
class JobResult:
    """One run of one job. `output_bytes` is what the job produced: the
    answer a look-up printed, or the files a save wrote."""
    status: str
    usage: Usage | None = None
    output_bytes: int | None = None

    @property
    def ok(self) -> bool:
        return self.status == "ok"


def job_status(exit_code: int, output_bytes: int) -> str:
    """A run counts only if it exited cleanly and produced something."""
    if exit_code != 0:
        return f"failed ({exit_code})"
    if output_bytes <= 0:
        return "produced nothing"
    return "ok"


def summarise(results: Iterable[JobResult]) -> dict[str, Any]:
    """Medians over the runs that succeeded, and which failures happened.
    Each figure's median is taken on its own, so they may come from
    different runs."""
    runs = list(results)
    good = [result for result in runs if result.ok]
    summary: dict[str, Any] = {
        "runs": len(runs),
        "succeeded": len(good),
        "failures": sorted({result.status for result in runs if not result.ok}),
    }
    usages = [result.usage for result in good if result.usage is not None]
    if usages:
        summary["median"] = median_usage(usages).to_json()
    sizes = [result.output_bytes for result in good if result.output_bytes]
    if sizes:
        summary["output_bytes"] = int(statistics.median(sizes))
    return summary


def median_usage(runs: list[Usage]) -> Usage:
    """The median of each figure across runs."""
    if not runs:
        raise ValueError("no runs to summarise")

    def middle(values: Iterable[float]) -> float:
        return float(statistics.median(list(values)))

    def middle_if_known(values: Iterable[int | None]) -> int | None:
        present = [value for value in values if value is not None]
        return int(statistics.median(present)) if present else None

    return Usage(
        wall_s=middle(run.wall_s for run in runs),
        user_s=middle(run.user_s for run in runs),
        sys_s=middle(run.sys_s for run in runs),
        peak_rss_bytes=int(middle(run.peak_rss_bytes for run in runs)),
        instructions=middle_if_known(run.instructions for run in runs),
        peak_footprint_bytes=middle_if_known(run.peak_footprint_bytes for run in runs),
    )


def mebibytes(count: float | None) -> str:
    return "–" if count is None else f"{count / MIB:.1f} MiB"


def kibibytes(count: float | None) -> str:
    return "–" if count is None else f"{count / KIB:.0f} KiB"


def file_size(count: float | None) -> str:
    """KiB under a mebibyte, so small files don't read as zero."""
    if count is not None and count < MIB:
        return kibibytes(count)
    return mebibytes(count)


def seconds(value: float) -> str:
    """Milliseconds under a second. The clock counts in 10 ms steps, so
    zero means too quick for it."""
    if value == 0:
        return "under 10 ms"
    return f"{value * 1000:.0f} ms" if value < 1 else f"{value:.2f} s"


def ratio(ours: float | None, theirs: float | None) -> str:
    """How many times less Pawket uses ("3.2× less"), or more."""
    if ours is None or not theirs:
        return "–"
    if ours == 0:
        return "too little to measure"
    if ours <= theirs:
        return f"{theirs / ours:.1f}× less"
    return f"{ours / theirs:.1f}× more"


def same_size(ours: float | None, theirs: float | None, tolerance: float = 0.01) -> str:
    """Whether two saves wrote files of about the same size."""
    if not ours or not theirs:
        return "–"
    return "same size" if abs(ours - theirs) <= tolerance * max(ours, theirs) else "different files"
