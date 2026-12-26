"""Finds the video or song behind a link and fetches it with yt-dlp.

There is no FFmpeg here. A video that comes as a picture track and a sound
track is fetched as two files, which the app joins with Android's own tools.
"""

import hashlib
import ipaddress
import json
import os
import re
import socket
import sys
import urllib.parse
import urllib.request

# Sharp enough for any phone, and what the computer's page saves by itself.
TALLEST = 1080
# A ready-made file this tall beats fetching two tracks and joining them.
GOOD = 720
PLAIN = ("http", "https", "m3u8", "m3u8_native", "http_dash_segments")
LATEST = "https://pypi.org/pypi/yt-dlp/json"
WHEEL = re.compile(r"yt_dlp-([0-9.]+)-py3-none-any\.whl")
MAX_WHEEL = 20_000_000


class Trouble(Exception):
    """Something to tell the person, in their words."""


# --- Only public addresses -------------------------------------------------

_lookup = socket.getaddrinfo


def is_public(text):
    address = ipaddress.ip_address(text.split("%")[0])
    if address.version == 6:
        inner = address.ipv4_mapped or address.sixtofour
        # How phone networks without IPv4 write an IPv4 address.
        if address in ipaddress.ip_network("64:ff9b::/96"):
            inner = ipaddress.ip_address(int(address) & 0xFFFFFFFF)
        if inner is not None:
            address = inner
    return address.is_global and not address.is_multicast


def _public_lookup(host, *args, **kwargs):
    found = [row for row in _lookup(host, *args, **kwargs) if is_public(row[4][0])]
    if not found:
        raise OSError("not a public address")
    return found


def only_public():
    """A link from another app must not reach the router or other devices."""
    socket.getaddrinfo = _public_lookup


# --- yt-dlp, and a newer one when there is one ------------------------------


def _numbers(version):
    return tuple(int(part) for part in version.split(".") if part.isdigit())


def _kept(folder):
    """The updates on this phone, newest first."""
    names = os.listdir(folder) if os.path.isdir(folder) else []
    wheels = [name for name in names if WHEEL.fullmatch(name)]
    return sorted(wheels, key=lambda name: _numbers(WHEEL.fullmatch(name)[1]), reverse=True)


def _bundled():
    from importlib import metadata

    return metadata.version("yt-dlp")


def _fetch_newer(folder, than):
    with urllib.request.urlopen(LATEST, timeout=15) as reply:
        about = json.load(reply)
    version = about["info"]["version"]
    needs = re.search(r">=\s*3\.(\d+)", about["info"].get("requires_python") or "")
    if _numbers(version) <= _numbers(than) or (needs and int(needs[1]) > sys.version_info[1]):
        return
    for file in about["urls"]:
        name = file["filename"]
        if not WHEEL.fullmatch(name) or file.get("yanked"):
            continue
        with urllib.request.urlopen(file["url"], timeout=30) as reply:
            data = reply.read(MAX_WHEEL + 1)
        if hashlib.sha256(data).hexdigest() != file["digests"]["sha256"]:
            return
        os.makedirs(folder, exist_ok=True)
        part = os.path.join(folder, "new.part")
        with open(part, "wb") as out:
            out.write(data)
        os.replace(part, os.path.join(folder, name))
        return


def start(folder, may_update):
    """Load the newest yt-dlp. Returns its version, and whether it looked for one."""
    only_public()
    bundled = _bundled()
    kept = _kept(folder)
    looked = False
    if may_update:
        try:
            _fetch_newer(folder, WHEEL.fullmatch(kept[0])[1] if kept else bundled)
            looked = True
        except Exception as error:  # Without it, the one here still works.
            print("no update:", error)
        kept = _kept(folder)
    for name in kept:
        path = os.path.join(folder, name)
        if _numbers(WHEEL.fullmatch(name)[1]) > _numbers(bundled) and _loads(path):
            for old in kept:
                if old != name:
                    os.remove(os.path.join(folder, old))
            break
        os.remove(path)
    import yt_dlp.version

    return json.dumps({"version": yt_dlp.version.__version__, "looked": looked})


def _loads(path):
    sys.path.insert(0, path)
    try:
        import yt_dlp  # noqa: F401

        return True
    except Exception as error:
        print("that update does not load:", error)
        sys.path.remove(path)
        for name in [name for name in sys.modules if name.split(".")[0] == "yt_dlp"]:
            del sys.modules[name]
        return False


# --- Which file -------------------------------------------------------------


def _has(track, key):
    return track.get(key) not in (None, "none")


def _is(track, key, *names):
    return (track.get(key) or "").lower().startswith(names)


def choose(formats, wanted):
    """The tracks to fetch: one file, or a picture and a sound to join.

    yt-dlp lists its best last, so the last that fits is the one.
    """
    usable = [
        f for f in formats
        if f.get("protocol") in PLAIN and not f.get("has_drm") and f.get("ext") != "mhtml"
    ]

    def last(test):
        return next((f for f in reversed(usable) if test(f)), None)

    def silent(f):
        return f.get("acodec") == "none"

    def bare(f):
        return f.get("vcodec") == "none"

    def everywhere(f):
        return _is(f, "vcodec", "avc", "h264") and (f.get("height") or 0) <= TALLEST

    def is_aac(f):
        # A stream's sound track often doesn't say, but in an MP4 it is AAC.
        return _is(f, "acodec", "mp4a", "aac") or not f.get("acodec") and f.get("ext") in ("m4a", "mp4")

    aac = last(lambda f: bare(f) and is_aac(f))
    sound = aac or last(lambda f: bare(f) and not silent(f))
    whole = last(lambda f: everywhere(f) and not silent(f)) or last(
        # A plain file says nothing about what is in it.
        lambda f: not _has(f, "vcodec") and not bare(f) and f.get("ext") == "mp4"
    )
    if wanted == "song":
        found = sound or whole or last(lambda f: not silent(f))
        return [found] if found else []
    picture = last(lambda f: everywhere(f) and silent(f))
    if whole and ((whole.get("height") or GOOD) >= GOOD or not (picture and aac)):
        return [whole]
    if picture and aac:
        return [picture, aac]
    any_whole = last(lambda f: not bare(f) and not silent(f))
    found = any_whole or picture or last(lambda f: not bare(f)) or sound
    return [found] if found else []


# --- Fetching ---------------------------------------------------------------

NOTHING = "Pawket can’t find a video or a song at that link."
FAILED = "That didn’t work. Try again, or try another link."
SAY = (
    (r"no space", "Your phone is full. Make some room, then try again."),
    (r"not a public address|unsupported url|no video|no media|not a valid url|no formats", NOTHING),
    (r"\bdrm\b", "Its site keeps that one locked, so it can’t be saved."),
    (r"name or service|address associated|timed out|network|unreachable|connection|resolve",
     "Pawket can’t reach that. Check your internet, then try again."),
    (r"\bcountry\b|\bregion|\bgeo", "That one can’t be played in your country."),
    (r"\bprivate\b|\blog(ged)?[- ]?in\b|sign in|\baccount|members|subscri|\bage\b",
     "That one needs an account, so Pawket can’t get it."),
    (r"unavailable|does not exist|removed|deleted|\b404\b|\b410\b", "That one isn’t there anymore."),
)


def in_plain_words(error):
    text = str(error)
    for pattern, words in SAY:
        if re.search(pattern, text, re.IGNORECASE):
            return words
    return FAILED


def find_link(text):
    """The first link in what another app shared, which is often a sentence."""
    found = re.search(r"https?://[^\s<>\"“”]+", text or "", re.IGNORECASE)
    if not found:
        return ""
    link = found[0].rstrip(".,;:!?)]}’'")
    return "https" + link[4:] if link[:5].lower() == "http:" else link


def public_route(link):
    """Vimeo's own pages want a login, but its player does not. The computer's
    rule is in `crates/pawket-core/src/ytdlp/routes.rs`."""
    url = urllib.parse.urlsplit(link)
    host = (url.hostname or "").lower()
    if host != "vimeo.com" and not host.endswith(".vimeo.com"):
        return link, None
    parts = [part for part in url.path.split("/") if part]
    if host != "player.vimeo.com":
        spot = next((i for i, part in enumerate(parts) if re.fullmatch(r"[0-9]{5,}", part)), None)
        if spot is None or parts[0] in ("showcase", "album", "user", "ondemand", "upload"):
            return link, None
        code = "".join(parts[spot + 1:spot + 2]) or urllib.parse.parse_qs(url.query).get("h", [""])[0]
        link = f"https://player.vimeo.com/video/{parts[spot]}"
        if re.fullmatch(r"[0-9a-fA-F]{1,20}", code):
            link += f"?h={code}"
    return link, "https://vimeo.com/"


def _one(info):
    if info.get("_type") not in ("playlist", "multi_video"):
        return info
    entries = [entry for entry in info.get("entries") or [] if entry]
    if not entries:
        raise Trouble(NOTHING)
    kind = (info.get("extractor_key") or "").lower()
    if any(word in kind for word in ("tab", "playlist", "set", "album", "user", "channel")):
        raise Trouble("That’s a whole list. Share one video or one song from it.")
    return entries[0]


class _Bar:
    """One percent for the whole save, which never goes back."""

    def __init__(self, watcher, stop):
        self.watcher, self.stop, self.shown = watcher, stop, -1
        self.start([None])

    def start(self, tracks):
        # The picture is nearly all of a video, so it gets most of the bar.
        self.weights = [0.92, 0.08] if len(tracks) == 2 else [1]
        self.done = {}

    def __call__(self, state):
        if self.watcher.stopped():
            raise self.stop()
        if state.get("status") not in ("downloading", "finished"):
            return
        size = state.get("total_bytes") or state.get("total_bytes_estimate")
        pieces, piece = state.get("fragment_count"), state.get("fragment_index") or 0
        # The size of something in pieces is a guess that keeps changing.
        share = piece / pieces if pieces else (state.get("downloaded_bytes") or 0) / size if size else 0
        self.done[state.get("filename")] = 1 if state["status"] == "finished" else min(share, 1)
        percent = int(100 * sum(w * s for w, s in zip(self.weights, self.done.values())))
        if percent > self.shown:
            self.shown = percent
            self.watcher.percent(percent)


def _download(ydl, info, tracks, folder):
    about = {key: info.get(key) for key in ("id", "title", "duration", "webpage_url")}
    files = []
    for number, track in enumerate(tracks):
        path = os.path.join(folder, f"{number}.{track['ext']}")
        if os.path.exists(path):
            os.remove(path)
        ydl.dl(path, {**about, **track})
        if not os.path.exists(path):
            raise Trouble(FAILED)
        files.append(path)
    return files


def fetch(link, wanted, folder, watcher):
    """Fetch into `folder`. `watcher` hears the title and the percent, and can stop it."""
    import yt_dlp

    stop = yt_dlp.utils.DownloadCancelled
    bar = _Bar(watcher, stop)
    options = {
        "quiet": True,
        "no_warnings": True,
        "noprogress": True,
        "color": "never",
        "noplaylist": True,
        "playlist_items": "1",
        "cachedir": False,
        "socket_timeout": 20,
        "js_runtimes": {},
        "proxy": "",
        "updatetime": False,
        "concurrent_fragment_downloads": 4,
        "progress_hooks": [bar],
        # Only the tracks to fetch: yt-dlp tries out each one that it is given.
        "format": lambda all: choose(all["formats"], wanted)[:1] or all["formats"][-1:],
    }
    try:
        if not link.startswith("https://"):
            raise Trouble(NOTHING)
        link, referer = public_route(link)
        if referer:
            options["http_headers"] = {"Referer": referer}
        with yt_dlp.YoutubeDL(options) as ydl:
            info = _one(ydl.extract_info(link, download=False))
            if info.get("is_live"):
                raise Trouble("That’s still live. Try again when it’s over.")
            if watcher.stopped():
                raise stop()
            watcher.title(info.get("title") or "")
            formats = info.get("formats") or []
            tracks = choose(formats, wanted)
            if not tracks:
                raise Trouble(NOTHING)
            bar.start(tracks)
            try:
                files = _download(ydl, info, tracks, folder)
            except (yt_dlp.utils.DownloadError, yt_dlp.networking.exceptions.HTTPError, Trouble):
                # YouTube refuses some files now and then, but streams the same video.
                streams = [f for f in formats if (f.get("protocol") or "").startswith("m3u8")]
                others = choose(streams, wanted)
                if not others or others == tracks:
                    raise
                tracks = others
                bar.start(tracks)
                files = _download(ydl, info, tracks, folder)
        first = tracks[0]
        is_song = wanted == "song" or first.get("vcodec") == "none"
        return json.dumps({
            "title": info.get("title") or "Pawket",
            "artist": info.get("artist") or info.get("uploader") or "",
            "files": files,
            "ext": first["ext"],
            "song": is_song,
            # Loose tracks and pieces need Android to write a proper file.
            "join": len(files) == 2 or first["protocol"].startswith("m3u8")
            or is_song and first["ext"] in ("m4a", "mp4"),
        })
    except stop:
        return json.dumps({"stopped": True})
    except Trouble as error:
        return json.dumps({"error": str(error)})
    except Exception as error:
        print("could not save:", type(error).__name__, error)
        return json.dumps({"error": in_plain_words(error)})
