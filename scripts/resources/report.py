"""The Markdown report for a results.json written by run.py."""
from __future__ import annotations

from collections.abc import Callable
from typing import Any

import measure

Results = dict[str, Any]
FIGURES: list[tuple[str, str, Callable[[float], str]]] = [
    ("Time", "wall_s", measure.seconds),
    ("CPU", "cpu_s", measure.seconds),
    ("Peak memory", "peak_rss_bytes", measure.mebibytes),
]


def table(results: Results) -> str:
    parts = [header(results), "", *comparison(results)]
    alone = without_ytdlp(results)
    if alone:
        parts += ["", *alone]
    parts += ["", idle_line(results.get("idle") or {})]
    failures = failures_line(results)
    if failures:
        parts += ["", failures]
    return "\n".join(parts) + "\n"


def header(results: Results) -> str:
    tools = results["tools"]
    host = tools["host"]
    return (
        f"Pawket {tools['pawket']['version']} and yt-dlp {tools['yt-dlp']['version']} on "
        f"{host['system']} {host['machine']}, {results['network']}, {results['measured']}. "
        f"Median of {results['runs']} runs per job after one warm-up round, alternating which "
        "tool goes first. CPU covers every program a job starts. Peak memory is the largest "
        "single program in the job, such as yt-dlp or FFmpeg working for Pawket; programs "
        "running side by side add up to more."
    )


def comparison(results: Results) -> list[str]:
    tools = results["tools"]
    ours, theirs = tools["pawket"]["binary_bytes"], tools["yt-dlp"]["binary_bytes"]
    lines = [
        "| Job | Measure | Pawket | yt-dlp | Pawket uses |",
        "| --- | --- | --- | --- | --- |",
        f"| Program | Size on disk | {measure.mebibytes(ours)} | {measure.mebibytes(theirs)} | "
        f"{measure.ratio(ours, theirs)} |",
    ]
    for job, by_tool in results["jobs"].items():
        mine, other = by_tool.get("pawket", {}), by_tool.get("yt-dlp", {})
        lines += figure_rows(job, mine.get("median"), other.get("median"))
        lines += output_row(job, mine.get("output_bytes"), other.get("output_bytes"))
    return lines


def figure_rows(job: str, ours: dict[str, Any] | None, theirs: dict[str, Any] | None) -> list[str]:
    rows = []
    for label, field, show in FIGURES:
        a = ours.get(field) if ours else None
        b = theirs.get(field) if theirs else None
        rows.append(f"| {job} | {label} | {show(a) if a is not None else '–'} | "
                    f"{show(b) if b is not None else '–'} | {measure.ratio(a, b)} |")
    return rows


def output_row(job: str, ours: int | None, theirs: int | None) -> list[str]:
    """What each tool produced, so a reader can tell whether they did the
    same job: the answer a look-up printed, or the file a save wrote."""
    if job.startswith("look-up"):
        return [f"| {job} | Answer printed | {measure.kibibytes(ours)} | "
                f"{measure.kibibytes(theirs)} | – |"]
    if job.startswith("save"):
        return [f"| {job} | Saved | {measure.file_size(ours)} | {measure.file_size(theirs)} | "
                f"{measure.same_size(ours, theirs)} |"]
    return []


def without_ytdlp(results: Results) -> list[str]:
    """Pawket with no yt-dlp configured, on links it handles itself."""
    rows = [(job, by_tool["pawket-alone"].get("median"))
            for job, by_tool in results["jobs"].items() if "pawket-alone" in by_tool]
    if not rows:
        return []
    lines = [
        "Pawket with no yt-dlp configured, on links it handles itself:",
        "",
        "| Job | Time | CPU | Peak memory |",
        "| --- | --- | --- | --- |",
    ]
    for job, median in rows:
        cells = [show(median[field]) if median else "–" for _, field, show in FIGURES]
        lines.append(f"| {job} | {' | '.join(cells)} |")
    return lines


def idle_line(idle: dict[str, Any]) -> str:
    if "rss_bytes" not in idle:
        return f"Idle server: not measured ({idle.get('error', 'no result')})."
    energy = idle.get("energy_impact")
    energy_text = "" if energy is None else f", energy impact {energy:.1f}"
    processes = idle.get("processes", 1)
    spread = (f" across {processes} processes (the largest {measure.mebibytes(idle['largest_rss_bytes'])})"
              if processes > 1 and idle.get("largest_rss_bytes") else "")
    return (
        f"Idle server, one run: ready to serve {measure.seconds(idle['ready_s'])} after launch, "
        f"{measure.mebibytes(idle['rss_bytes'])} resident{spread}, {idle['cpu_s'] * 1000:.0f} ms of CPU "
        f"over {idle['seconds']:.0f} s{energy_text}. yt-dlp has no server to compare."
    )


def failures_line(results: Results) -> str:
    failures = [f"{job} {tool}: {', '.join(summary['failures'])}"
                for job, by_tool in results["jobs"].items()
                for tool, summary in by_tool.items() if summary["failures"]]
    if not failures:
        return ""
    return "Failures, left out of the medians: " + "; ".join(failures) + "."
