"""Write Pawket's Homebrew formula and Scoop manifest for one release.

Both point at that release's ZIPs and pin each one's SHA-256 from its
SHA256SUMS file, so they are written after the release is built:

  # In the release workflow, from the checksums it just made:
  python3 scripts/release/package_managers.py v0.3.7 --sums dist/SHA256SUMS --output dist

  # By hand, to refresh the copies in this repository from a published release:
  python3 scripts/release/package_managers.py v0.3.7 --from-release

The release workflow attaches both files to the release and, given a
HOMEBREW_TAP_TOKEN, pushes the formula to the repo-ing/homebrew-tap repository.
"""

import argparse
import json
from pathlib import Path
import re
from urllib.request import urlopen

ROOT = Path(__file__).resolve().parents[2]
REPOSITORY = "repo-ing/pawket"
DESCRIPTION = "Save video and audio from a link as MP4, MP3 and more, on your own computer"
# Homebrew's platform blocks, each with the release ZIP it installs.
HOMEBREW = [
    ("on_macos", "on_arm", "pawket-macos-arm64.zip"),
    ("on_macos", "on_intel", "pawket-macos-x64.zip"),
    ("on_linux", "on_arm", "pawket-linux-arm64.zip"),
    ("on_linux", "on_intel", "pawket-linux-x64.zip"),
]
# The M chip build needs macOS 15, so earlier versions get this one.
OLDER_MAC = "pawket-macos-arm64-older.zip"
WINDOWS = "pawket-windows-x64.zip"
TAG = re.compile(r"v(\d+\.\d+\.\d+)")
SUM = re.compile(r"([0-9a-f]{64}) [ *]?(\S+)")


def parse_sums(text: str) -> dict[str, str]:
    """Each file's SHA-256 from `sha256sum` output."""
    sums = {}
    for line in text.splitlines():
        if line.strip():
            match = SUM.fullmatch(line.strip())
            if not match:
                raise ValueError(f"not a SHA256SUMS line: {line!r}")
            sums[match[2]] = match[1]
    return sums


def download_url(tag: str, name: str) -> str:
    return f"https://github.com/{REPOSITORY}/releases/download/{tag}/{name}"


def pinned(tag: str, name: str, sums: dict[str, str], indent: str) -> list[str]:
    return [f'{indent}url "{download_url(tag, name)}"', f'{indent}sha256 "{sums[name]}"']


def formula(tag: str, sums: dict[str, str]) -> str:
    """The Homebrew formula. Platforms the release has no ZIP for are left out.

    No `version` line: Homebrew reads it from the download URLs.
    """
    lines = [
        "# Written by scripts/release/package_managers.py for each release.",
        "class Pawket < Formula",
        f'  desc "{DESCRIPTION}"',
        f'  homepage "https://github.com/{REPOSITORY}"',
        '  license "MIT"',
        "",
        '  depends_on "ffmpeg"',
        '  depends_on "yt-dlp"',
        "",
    ]
    for system in ("on_macos", "on_linux"):
        blocks = [(cpu, name) for os_block, cpu, name in HOMEBREW if os_block == system and name in sums]
        if not blocks:
            continue
        lines.append(f"  {system} do")
        for cpu, name in blocks:
            lines.append(f"    {cpu} do")
            if (system, cpu) == ("on_macos", "on_arm") and OLDER_MAC in sums:
                lines += ["      on_sequoia :or_newer do", *pinned(tag, name, sums, " " * 8), "      end"]
                lines += ["      on_sonoma :or_older do", *pinned(tag, OLDER_MAC, sums, " " * 8), "      end"]
            else:
                lines += pinned(tag, name, sums, " " * 6)
            lines.append("    end")
        lines += ["  end", ""]
    lines += [
        "  def install",
        '    bin.install "pawket"',
        '    pkgshare.install "extension"',
        '    doc.install "START.md"',
        "  end",
        "",
        "  def caveats",
        "    <<~EOS",
        "      Open Pawket in your browser:  pawket serve --open",
        "      Save from the command line:   pawket get URL --format mp3",
        "      The Chrome extension is in #{opt_pkgshare}/extension (Load unpacked).",
        "    EOS",
        "  end",
        "",
        "  test do",
        '    assert_match "pawket #{version}", shell_output("#{bin}/pawket --version")',
        "  end",
        "end",
    ]
    return "\n".join(lines) + "\n"


def scoop(tag: str, sums: dict[str, str]) -> str:
    """The Scoop manifest, with checkver and autoupdate for later releases."""
    version = TAG.fullmatch(tag)[1]
    manifest = {
        "version": version,
        "description": DESCRIPTION,
        "homepage": f"https://github.com/{REPOSITORY}",
        "license": "MIT",
        "depends": ["ffmpeg", "yt-dlp", "deno"],
        "architecture": {"64bit": {"url": download_url(tag, WINDOWS), "hash": sums[WINDOWS]}},
        "extract_dir": "Pawket",
        "bin": "pawket.exe",
        "shortcuts": [["Start Pawket.cmd", "Pawket"]],
        "checkver": "github",
        "autoupdate": {
            "architecture": {"64bit": {"url": download_url("v$version", WINDOWS)}},
            "hash": {"url": "$baseurl/SHA256SUMS"},
        },
    }
    return json.dumps(manifest, indent=4) + "\n"


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("tag", help="The release tag, such as v0.3.7.")
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--sums", type=Path, help="The release's SHA256SUMS file.")
    source.add_argument("--from-release", action="store_true", help="Read SHA256SUMS from the published release.")
    parser.add_argument("--output", type=Path,
                        help="Write pawket.rb and pawket.json here. Default: Formula/ and scoop/ in this repository.")
    args = parser.parse_args()
    if not TAG.fullmatch(args.tag):
        parser.error("the tag must look like v1.2.3")
    if args.sums:
        text = args.sums.read_text(encoding="utf-8")
    else:
        with urlopen(download_url(args.tag, "SHA256SUMS"), timeout=30) as response:
            text = response.read().decode()
    sums = parse_sums(text)
    if WINDOWS not in sums or not any(name in sums for *_, name in HOMEBREW):
        raise SystemExit("SHA256SUMS lacks the Windows ZIP or every macOS and Linux ZIP.")
    if args.output:
        targets = {args.output / "pawket.rb": formula, args.output / "pawket.json": scoop}
    else:
        targets = {ROOT / "Formula/pawket.rb": formula, ROOT / "scoop/pawket.json": scoop}
    for path, render in targets.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(render(args.tag, sums), encoding="utf-8")
        print(path)


if __name__ == "__main__":
    main()
