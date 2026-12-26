"""python3.11 -m unittest discover android/tests, with yt-dlp installed."""

import hashlib
import io
import json
import os
import re
import socket
import sys
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock
from xml.etree import ElementTree

sys.path.insert(0, os.path.join(os.path.dirname(__file__), "../app/src/main/python"))
import pawket  # noqa: E402


def track(name, vcodec=None, acodec=None, height=None, ext="mp4", protocol="https", **more):
    return {"format_id": name, "vcodec": vcodec, "acodec": acodec, "height": height,
            "ext": ext, "protocol": protocol, **more}


def ids(formats, wanted):
    return [f["format_id"] for f in pawket.choose(formats, wanted)]


YOUTUBE = [
    track("story", "none", "none", ext="mhtml", protocol="mhtml"),
    track("251", "none", "opus", ext="webm"),
    track("140", "none", "mp4a.40.2", ext="m4a"),
    track("18", "avc1.42001E", "mp4a.40.2", 360),
    track("136", "avc1.4d401f", "none", 720),
    track("137", "avc1.640028", "none", 1080),
    track("264", "avc1.640032", "none", 1440),
    track("401", "av01.0.12M", "none", 2160),
]


class Choosing(unittest.TestCase):
    def test_youtube_gives_a_sharp_picture_and_its_sound(self):
        self.assertEqual(ids(YOUTUBE, "video"), ["137", "140"])
        self.assertEqual(ids(YOUTUBE, "song"), ["140"])
        streams = [track("234", "none", None, protocol="m3u8_native"), track("312", "avc1.64002A", "none", 1080, protocol="m3u8_native")]
        self.assertEqual(ids(streams, "video"), ["312", "234"])
        self.assertEqual(ids(streams, "song"), ["234"])

    def test_a_ready_made_file_is_used_when_it_is_sharp_enough(self):
        ready = [*YOUTUBE, track("22", "avc1.64001F", "mp4a.40.2", 720)]
        self.assertEqual(ids(ready, "video"), ["22"])
        self.assertEqual(ids([track("18", "avc1", "mp4a", 360)], "video"), ["18"])

    def test_a_plain_file_is_a_video_and_has_the_song(self):
        self.assertEqual(ids([track("0")], "video"), ["0"])
        self.assertEqual(ids([track("0")], "song"), ["0"])

    def test_a_song_only_link_gives_the_song_either_way(self):
        song = [track("mp3", "none", "mp3", ext="mp3"), track("hls", "none", "mp4a.40.2", ext="m4a", protocol="m3u8_native")]
        self.assertEqual(ids(song, "video"), ["hls"])
        self.assertEqual(ids(song, "song"), ["hls"])
        self.assertEqual(ids(song[:1], "song"), ["mp3"])

    def test_locked_and_unknown_kinds_are_left_out(self):
        self.assertEqual(ids([track("drm", "avc1", "mp4a", 1080, has_drm=True)], "video"), [])
        self.assertEqual(ids([track("rtmp", "avc1", "mp4a", 1080, protocol="rtmp")], "video"), [])


class Bar(unittest.TestCase):
    def test_it_covers_both_tracks_and_never_goes_back(self):
        shown = []
        watcher = mock.Mock(stopped=lambda: False, percent=shown.append)
        bar = pawket._Bar(watcher, KeyboardInterrupt)
        bar.start([1, 2])
        for name, so_far, size in [("a", 0, 100), ("a", 50, 100), ("a", 50, 200), ("a", 200, 200), ("b", 5, 10)]:
            bar({"status": "downloading", "filename": name, "downloaded_bytes": so_far, "total_bytes": size})
        bar({"status": "finished", "filename": "b"})
        self.assertEqual(shown, [0, 46, 92, 96, 100])
        watcher.stopped = lambda: True
        with self.assertRaises(KeyboardInterrupt):
            bar({"status": "downloading"})


class Links(unittest.TestCase):
    def test_the_link_is_found_in_what_an_app_shares(self):
        for text, link in {
            "https://youtu.be/a": "https://youtu.be/a",
            "Look at this! https://x.com/a/status/1?s=20.": "https://x.com/a/status/1?s=20",
            "Song (https://a.com/b) by C": "https://a.com/b",
            "http://a.com/b": "https://a.com/b",
            "HTTP://a.com/b": "https://a.com/b",
            "no link here": "",
            None: "",
        }.items():
            self.assertEqual(pawket.find_link(text), link)

    def test_vimeo_goes_through_its_player(self):
        player = "https://player.vimeo.com/video/76979871"
        for link, route in {
            "https://vimeo.com/76979871": player,
            "https://www.vimeo.com/channels/staffpicks/76979871": player,
            "https://vimeo.com/76979871/8272103f6e": f"{player}?h=8272103f6e",
            "https://vimeo.com/76979871?h=8272103f6e": f"{player}?h=8272103f6e",
        }.items():
            self.assertEqual(pawket.public_route(link), (route, "https://vimeo.com/"))
        for link in ["https://vimeo.com/showcase/1234567", "https://notvimeo.com/76979871", "https://youtu.be/a"]:
            self.assertEqual(pawket.public_route(link), (link, None))

    def test_only_public_addresses_are_reached(self):
        for address in ["8.8.8.8", "2606:4700::1111", "64:ff9b::808:808"]:
            self.assertTrue(pawket.is_public(address), address)
        for address in ["127.0.0.1", "192.168.1.1", "10.0.0.2", "169.254.169.254", "100.64.0.1", "0.0.0.0",
                        "224.0.0.1", "::1", "fe80::1%en0", "fd00::1", "::ffff:192.168.1.1", "64:ff9b::c0a8:101"]:
            self.assertFalse(pawket.is_public(address), address)
        rows = [(2, 1, 6, "", ("192.168.1.1", 443))]
        with mock.patch.object(pawket, "_lookup", return_value=rows), self.assertRaises(OSError):
            pawket._public_lookup("router.example", 443)


class Trouble(unittest.TestCase):
    def test_problems_have_a_name_the_app_has_words_for(self):
        for text, name in {
            "ERROR: Unsupported URL: https://a.com": "nothing",
            "ERROR: [youtube] a: Private video. Sign in if you've been granted access": "account",
            "ERROR: Unable to download webpage: [Errno 7] No address associated with hostname": "offline",
            "ERROR: [youtube] a: Video unavailable": "gone",
            "[Errno 28] No space left on device": "full",
            "ERROR: Unable to download webpage: not a public address": "nothing",
            "ERROR: [vimeo] 1: The web client only works when logged-in.": "account",
            "HTTP Error 403: Forbidden": "failed",
            "ERROR: This format is DRM protected; Try selecting another": "locked",
        }.items():
            self.assertEqual(name, pawket.problem_of(text), text)

    def test_every_language_has_every_word(self):
        res = Path(__file__).parent.parent / "app/src/main/res"
        java = (res.parent / "java/ing/repo/pawket/Saves.java").read_text()
        words = {}
        for language in ("values", "values-es", "values-pt"):
            rows = ElementTree.parse(res / language / "strings.xml").getroot()
            words[language] = {row.get("name"): row.text for row in rows if row.get("translatable") != "false"}
        for language, own in words.items():
            self.assertEqual(own.keys(), words["values"].keys(), language)
            for name, text in own.items():
                holes = re.findall(r"%\d\$.|%%", text)
                self.assertEqual(holes, re.findall(r"%\d\$.|%%", words["values"][name]), (language, name))
        source = Path(pawket.__file__).read_text()
        named = {name for _, name in pawket.PROBLEMS} | {pawket.FAILED} | set(re.findall(r'Trouble\("(\w+)"\)', source))
        self.assertLessEqual({"whole_list", "live"}, named)
        for name in named:
            self.assertIn(name, words["values"])
            self.assertTrue(name == pawket.FAILED or f'case "{name}":' in java, name)

    def test_a_whole_list_is_not_quietly_cut_to_one(self):
        with self.assertRaises(pawket.Trouble):
            pawket._one({"_type": "playlist", "extractor_key": "YoutubeTab", "entries": [{"id": "a"}]})
        post = {"_type": "playlist", "extractor_key": "Twitter", "entries": [{"id": "a"}]}
        self.assertEqual(pawket._one(post), {"id": "a"})


class Updates(unittest.TestCase):
    def setUp(self):
        room = tempfile.TemporaryDirectory()
        self.addCleanup(room.cleanup)
        self.folder = os.path.join(room.name, "yt-dlp")
        self.addCleanup(setattr, socket, "getaddrinfo", pawket._lookup)
        self.before = list(sys.path), {k: v for k, v in sys.modules.items() if k.split(".")[0] == "yt_dlp"}
        self.addCleanup(self.restore)
        self.restore()

    def restore(self):
        sys.path[:] = self.before[0]
        for name in [name for name in sys.modules if name.split(".")[0] == "yt_dlp"]:
            del sys.modules[name]

    def offer(self, version, code, needs=">=3.11", digest=None):
        packed = io.BytesIO()
        with zipfile.ZipFile(packed, "w") as wheel:
            wheel.writestr("yt_dlp/__init__.py", code)
            wheel.writestr("yt_dlp/version.py", f"__version__ = '{version}'")
        data = packed.getvalue()
        about = {"info": {"version": version, "requires_python": needs}, "urls": [
            {"filename": f"yt_dlp-{version}.tar.gz", "url": "https://files/tar", "digests": {"sha256": ""}},
            {"filename": f"yt_dlp-{version}-py3-none-any.whl", "url": "https://files/whl",
             "digests": {"sha256": digest or hashlib.sha256(data).hexdigest()}}]}
        asked = []

        def answer(url, timeout):
            asked.append(url)
            return io.BytesIO(json.dumps(about).encode() if url == pawket.LATEST else data)

        with mock.patch.object(pawket, "_bundled", return_value="2026.1.1"), \
                mock.patch("urllib.request.urlopen", answer):
            said = json.loads(pawket.start(self.folder, True))
        return said, asked, os.listdir(self.folder) if os.path.isdir(self.folder) else []

    def test_a_newer_one_is_checked_kept_and_used(self):
        said, _, kept = self.offer("2099.1.1", "")
        self.assertEqual(said, {"version": "2099.1.1", "looked": True})
        self.assertEqual(kept, ["yt_dlp-2099.1.1-py3-none-any.whl"])
        self.restore()
        said, _, kept = self.offer("2099.2.1", "")
        self.assertEqual((said["version"], kept), ("2099.2.1", ["yt_dlp-2099.2.1-py3-none-any.whl"]))

    def test_a_bad_one_is_dropped_and_the_old_one_works(self):
        for offer in [dict(code="raise RuntimeError('broken')"), dict(code="", digest="0" * 64),
                      dict(code="", needs=">=3.99")]:
            said, _, kept = self.offer("2099.1.1", **offer)
            self.assertNotEqual(said["version"], "2099.1.1")
            self.assertEqual(kept, [])
            self.restore()

    def test_the_same_one_is_not_fetched_again(self):
        _, asked, kept = self.offer("2026.1.1", "")
        self.assertEqual((asked, kept), ([pawket.LATEST], []))


if __name__ == "__main__":
    unittest.main()
