#!/usr/bin/env python3
"""Writes web_files.blood from ../web/ and the iPhone shortcut, since Blood has no way to embed a file.

Run it again after one of those files changes:  python3 make_web_files.py
"""
import base64
from pathlib import Path

HERE = Path(__file__).resolve().parent
# Address, file and content type, as in the Rust server's routes.
FILES = [
    ("WEB_INDEX", "index.html"),
    ("WEB_STYLE", "style.css"),
    ("WEB_MANIFEST", "manifest.webmanifest"),
    ("WEB_ICON_180", "icons/pawket-180.png"),
    ("WEB_ICON_192", "icons/pawket-192.png"),
    ("WEB_ICON_512", "icons/pawket-512.png"),
    ("WEB_BOOTSTRAP", "bootstrap.js"),
    ("WEB_BROWSER_JS", "pkg/pawket_browser.js"),
    ("WEB_BROWSER_WASM", "pkg/pawket_browser_bg.wasm"),
    ("WEB_SHORTCUT", "../assets/iphone/Pawket.shortcut"),
]
TEXT = {".html", ".css", ".js", ".webmanifest"}


def literal(text: str) -> str:
    out = []
    for char in text:
        if char in '"\\':
            out.append("\\" + char)
        elif char == "$":
            out.append("$$")
        elif char == "\n":
            out.append("\\n")
        elif char == "\t":
            out.append("\\t")
        elif ord(char) < 0x20 or ord(char) == 0x7F:
            raise SystemExit(f"unexpected character {ord(char)}")
        else:
            out.append(char)
    return '"' + "".join(out) + '"'


lines = [
    "/// The web page, inside the program. Written by make_web_files.py from web/: change those",
    "/// files and run it again.",
    "namespace pawket_blood",
    "",
]
for name, file in FILES:
    path = HERE.parent / "web" / file
    file = path.resolve().relative_to(HERE.parent).as_posix()
    if path.suffix in TEXT:
        lines.append(f"/// {file}")
        lines.append(f"pub const {name}: str = {literal(path.read_text())}")
    else:
        lines.append(f"/// {file}, in base64")
        lines.append(f"pub const {name}: str = {literal(base64.b64encode(path.read_bytes()).decode())}")
(HERE / "web_files.blood").write_text("\n".join(lines) + "\n")
