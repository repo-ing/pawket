"""Replace a generated block inside a hand-written Markdown document."""

from __future__ import annotations


def markers(name: str) -> tuple[str, str]:
    return f"<!-- {name}:begin -->", f"<!-- {name}:end -->"


def replace_block(document: str, name: str, content: str) -> str:
    """Swap the text between `<!-- name:begin -->` and `<!-- name:end -->`;
    everything else in the document stays as written."""
    begin, end = markers(name)
    start, stop = document.find(begin), document.find(end)
    if start < 0 or stop < start:
        raise ValueError(f"The document needs {begin} and {end} markers")
    return document[:start + len(begin)] + "\n" + content + document[stop:]
