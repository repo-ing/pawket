"""Pure logic for the compatibility matrix: case validation, format choice,
expectation checks and the Markdown report. No processes, no network.
"""

from __future__ import annotations

import re
from typing import Any
from urllib.parse import urlsplit

TOOLS = {"yt-dlp", "ffmpeg"}
PICKS = {"first", "smallest", "quick-mp3", "quick-original"}
STREAM_KINDS = {"video", "audio", "image"}
IMAGE_CODECS = {"mjpeg", "png", "webp", "gif", "bmp", "tiff", "av1_image"}
# Error codes that say the provider or the network refused this attempt,
# rather than that Pawket got the link wrong.
BLOCKED_CODES = {"rate_limited"}
BLOCKED_MESSAGE = re.compile(
    r"not a bot|sign in to confirm|confirm you.re not|captcha|unusual traffic", re.IGNORECASE)
# Codes worth one more attempt: the next try can plausibly differ.
TRANSIENT_CODES = {"network_error", "rate_limited", "busy", "timeout"}
CASE_ID = re.compile(r"[a-z0-9][a-z0-9-]{0,63}")

Case = dict[str, Any]
Info = dict[str, Any]


def validate_cases(document: dict[str, Any]) -> list[Case]:
    """Check the case file's shape; raise ValueError naming the bad case."""
    cases = document.get("cases")
    if not isinstance(cases, list) or not cases:
        raise ValueError("cases.json needs a non-empty \"cases\" list")
    seen: set[str] = set()
    for case in cases:
        name = case.get("id", "?")
        if not isinstance(name, str) or not CASE_ID.fullmatch(name) or name in seen:
            raise ValueError(f"{name}: ids are unique, lower case letters, digits and hyphens")
        seen.add(name)
        for field in ("provider", "situation", "url"):
            if not isinstance(case.get(field), str) or not case[field].strip():
                raise ValueError(f"{name}: \"{field}\" must be a non-empty string")
        parts = urlsplit(case["url"])
        if parts.scheme != "https" or not parts.hostname or parts.username or parts.password:
            raise ValueError(f"{name}: use a public https:// link without credentials")
        unknown = set(case.get("requires", [])) - TOOLS
        if unknown:
            raise ValueError(f"{name}: unknown requirement {sorted(unknown)}")
        expect = case.get("expect")
        if not isinstance(expect, dict) or not expect:
            raise ValueError(f"{name}: \"expect\" must say what a correct result is")
        save = case.get("save")
        if "error" in expect:
            if not expect["error"] or not all(isinstance(code, str) for code in expect["error"]):
                raise ValueError(f"{name}: \"error\" is a list of error codes")
            if save:
                raise ValueError(f"{name}: a case that expects an error cannot save a file")
            check_message_pattern(name, expect)
        if save is not None:
            if save.get("pick") not in PICKS:
                raise ValueError(f"{name}: save.pick must be one of {sorted(PICKS)}")
            if "error" in save:
                if not save["error"] or set(save) - {"pick", "error", "message"}:
                    raise ValueError(f"{name}: a save that must fail lists pick, error codes and message")
                check_message_pattern(name, save)
                continue
            streams = save.get("streams")
            if not streams or not set(streams) <= STREAM_KINDS:
                raise ValueError(f"{name}: save.streams lists video, audio or image")
            seconds = save.get("seconds")
            if seconds is None and set(streams) != {"image"}:
                raise ValueError(f"{name}: save.seconds is required, so a cut-short file fails")
            if seconds is not None and (len(seconds) != 2 or seconds[0] > seconds[1]):
                raise ValueError(f"{name}: save.seconds is [lowest, highest]")
    return cases


def check_message_pattern(name: str, rule: dict[str, Any]) -> None:
    """An expected refusal names words its message must contain."""
    pattern = rule.get("message")
    if not isinstance(pattern, str) or not pattern:
        raise ValueError(f"{name}: an expected error needs \"message\", a pattern its text must match")
    try:
        re.compile(pattern)
    except re.error as error:
        raise ValueError(f"{name}: bad message pattern: {error}") from None


def missing_tools(case: Case, available: set[str]) -> list[str]:
    return sorted(set(case.get("requires", [])) - available)


def originals(info: Info) -> list[Info]:
    return [f for f in info.get("formats", []) if not f.get("conversion")]


def check_inspection(case: Case, info: Info) -> list[str]:
    """Problems with a successful inspection, given the case's expectations."""
    expect, problems = case["expect"], []
    formats = info.get("formats", [])
    if "error" in expect:
        return [f"expected {' or '.join(expect['error'])}, but found {len(formats)} formats"]
    routes = expect.get("route")
    if routes and info.get("provider") not in routes:
        problems.append(f"route {info.get('provider')!r}, expected {' or '.join(routes)}")
    kinds = {f.get("kind") for f in originals(info)}
    for kind in expect.get("kinds", []):
        if kind not in kinds:
            problems.append(f"no {kind} format")
    if len(formats) < expect.get("min_formats", 1):
        problems.append(f"{len(formats)} formats, expected at least {expect.get('min_formats', 1)}")
    heights = {f["height"] for f in originals(info) if f.get("kind") == "video" and f.get("height")}
    if len(heights) < expect.get("min_heights", 0):
        problems.append(f"{len(heights)} video qualities, expected at least {expect['min_heights']}")
    if "has_audio" in expect:
        videos = [f for f in originals(info) if f.get("kind") == "video"]
        wrong = [f for f in videos if f.get("has_audio") is not expect["has_audio"]]
        if not videos or wrong:
            problems.append(f"has_audio should be {str(expect['has_audio']).lower()} on every video")
    return problems


def check_error(rule: dict[str, Any] | None, code: str | None, message: str) -> tuple[str, list[str]]:
    """Status and problems for a step the engine refused. `rule` holds the
    codes (`error`) and the message pattern (`message`) a correct refusal
    has; None when the step should have succeeded."""
    if rule and code in rule.get("error", []):
        if re.search(rule.get("message", ""), message or "", re.IGNORECASE):
            return "pass", []
        return "fail", [f"`{code}` is right, but the message does not match /{rule.get('message')}/: {message}"]
    if code in BLOCKED_CODES or BLOCKED_MESSAGE.search(message or ""):
        return "blocked", [f"{code}: {message}"]
    return "fail", [f"{code}: {message}"]


def choose_format(info: Info, pick: str) -> str:
    """The format_id to save: a shortcut, or one of the inspected formats."""
    if pick in {"quick-mp3", "quick-original"}:
        return pick
    formats = info.get("formats", [])
    if not formats:
        raise ValueError("no formats to choose from")
    if pick == "first":
        return formats[0]["id"]
    candidates = originals(info) or formats
    with_sound = [f for f in candidates if f.get("kind") == "video" and f.get("has_audio") is not False]
    pool = with_sound or candidates

    def weight(f: Info) -> tuple[int, int, int]:
        size = f.get("size_bytes")
        return (0 if size else 1, size or 0, (f.get("height") or 0) * 10**9 + (f.get("bitrate") or 0))

    return min(pool, key=weight)["id"]


def stream_kinds(probe: dict[str, Any]) -> list[str]:
    """Video, audio and image streams in an ffprobe JSON result."""
    kinds = []
    for stream in probe.get("streams", []):
        if stream.get("disposition", {}).get("attached_pic"):
            continue  # Cover art inside an audio file.
        kind = stream.get("codec_type")
        if kind == "video" and stream.get("codec_name") in IMAGE_CODECS:
            kind = "image"
        if kind in STREAM_KINDS:
            kinds.append(kind)
    return kinds


def probe_duration(probe: dict[str, Any]) -> float | None:
    try:
        return float(probe.get("format", {}).get("duration"))
    except (TypeError, ValueError):
        return None


def check_saved(save: dict[str, Any], probe: dict[str, Any]) -> list[str]:
    """Problems with a saved file, judged from what is actually in it."""
    problems = []
    kinds = stream_kinds(probe)
    if set(kinds) != set(save["streams"]):
        problems.append(f"file has {'+'.join(sorted(set(kinds))) or 'no streams'}, "
                        f"expected {'+'.join(sorted(save['streams']))}")
    codec = save.get("codec")
    if codec and codec not in {s.get("codec_name") for s in probe.get("streams", [])}:
        problems.append(f"no {codec} stream")
    seconds = save.get("seconds")
    duration = probe_duration(probe)
    if seconds and (duration is None or not seconds[0] <= duration <= seconds[1]):
        shown = "unknown" if duration is None else f"{duration:.1f} s"
        problems.append(f"length {shown}, expected {seconds[0]}-{seconds[1]} s")
    return problems


def describe_file(probe: dict[str, Any], size: int) -> str:
    """Short evidence such as `h264 320×176 + aac, 10.0 s, 788 KB`."""
    parts = []
    for stream in probe.get("streams", []):
        if stream.get("disposition", {}).get("attached_pic"):
            continue
        codec = stream.get("codec_name", "?")
        if stream.get("codec_type") == "video" and stream.get("width"):
            parts.append(f"{codec} {stream['width']}×{stream['height']}")
        elif stream.get("codec_type") in {"video", "audio"}:
            parts.append(codec)
    text = " + ".join(parts) or "no streams"
    duration = probe_duration(probe)
    if duration and "image" not in stream_kinds(probe):
        text += f", {duration:.1f} s"
    return f"{text}, {human_bytes(size)}"


def human_bytes(size: int) -> str:
    for unit, scale in (("GB", 1e9), ("MB", 1e6), ("KB", 1e3)):
        if size >= scale:
            return f"{size / scale:.1f} {unit}"
    return f"{size} B"


def should_retry(result: dict[str, Any]) -> bool:
    return result["status"] in {"fail", "blocked"} and result.get("error_code") in TRANSIENT_CODES


LABELS = {"pass": "Pass", "fail": "**Failed**", "blocked": "Blocked", "skipped": "Skipped"}


def summary_line(results: list[dict[str, Any]]) -> str:
    counts = {status: sum(r["status"] == status for r in results) for status in LABELS}
    line = f"**{counts['pass']} of {len(results)} passed**"
    extra = [f"{counts['fail']} failed" if counts["fail"] else "",
             f"{counts['blocked']} blocked by the provider on this network" if counts["blocked"] else "",
             f"{counts['skipped']} skipped" if counts["skipped"] else ""]
    extra = [part for part in extra if part]
    return line + (", " + ", ".join(extra) if extra else "") + "."


def render_matrix(metadata: dict[str, Any], results: list[dict[str, Any]]) -> str:
    """The Markdown matrix for one run."""
    tools = metadata.get("executables", {})
    versions = " · ".join(f"{name} {short_version(tools[name]['version'])}"
                          for name in ("pawket", "yt-dlp", "ffmpeg") if name in tools)
    lines = [
        f"Run on {metadata['date']} · {versions} · {metadata['platform']} · network: {metadata['network']}",
        "",
        summary_line(results),
        "",
        "| Provider | Situation | Result | Route | Time | What was checked |",
        "| --- | --- | --- | --- | ---: | --- |",
    ]
    for result in results:
        evidence = "; ".join([result.get("evidence", "")] + result.get("problems", []))
        lines.append("| {provider} | {situation} | {label} | {route} | {time} | {evidence} |".format(
            provider=result["provider"], situation=result["situation"], label=LABELS[result["status"]],
            route=f"`{result['route']}`" if result.get("route") else "",
            time=f"{result['seconds']:.1f} s" if result.get("seconds") is not None else "",
            evidence=escape_cell(evidence.strip("; "))))
    return "\n".join(lines) + "\n"


def short_version(line: str) -> str:
    """`ffmpeg version 9.0.2 Copyright …` and `pawket 0.3.6` become the number."""
    return next((word for word in line.split() if word[:1].isdigit()), line)


def plural(count: int, noun: str) -> str:
    return f"{count} {noun}" + ("" if count == 1 else "s")


def escape_cell(text: str) -> str:
    return text.replace("|", "\\|").replace("\n", " ")[:300]
