"""Only for the bench-fixtures binary. The only listener is on loopback."""

from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
from hashlib import sha256
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import os
from pathlib import Path
from threading import Lock
import time


@contextmanager
def loopback():
    data = {"/" + p.name: p.read_bytes() for p in Path.cwd().iterdir()
            if p.is_file() and not p.is_symlink()}
    # A valid free atom exercises the native range path without a big encoder job.
    pad = 9 * 1024 * 1024
    data["/large.mp4"] = data["/dual.mp4"] + (pad+8).to_bytes(4, "big") + b"free" + bytes(pad)
    data["/ignore.mp4"] = data["/large.mp4"]
    data["/bad-range.mp4"] = data["/large.mp4"]
    data["/foreign.m3u8"] = b"#EXTM3U\n#EXTINF:2,\nhttps://other.com/segment.ts\n#EXT-X-ENDLIST\n"
    data["/file.m3u8"] = b"#EXTM3U\n#EXTINF:2,\nfile:///tmp/x.ts\n#EXT-X-ENDLIST\n"
    data["/blocked.m3u8"] = b"#EXTM3U\n#EXTINF:2,\nhttps://127.0.0.1/segment.ts\n#EXT-X-ENDLIST\n"
    data["/page.mp4"] = b"<html>no offer</html>"
    data["/masked.mp4"] = b"\x00\x00\x00\x08pssh" + bytes(512)
    etags = {name: '"' + sha256(body).hexdigest() + '"' for name, body in data.items()}

    class Handler(BaseHTTPRequestHandler):
        calls = []
        lock = Lock()
        concurrent = 0
        peak = 0
        interrupt = None

        def log_message(self, *args):
            pass

        def do_GET(self):
            with Handler.lock:
                Handler.calls.append((self.path, self.headers.get("Range"), self.headers.get("If-None-Match")))
                Handler.concurrent += 1
                Handler.peak = max(Handler.peak, Handler.concurrent)
            try:
                self.respond()
            except (BrokenPipeError, ConnectionResetError):
                # The client closes its inspection GET immediately after headers.
                pass
            finally:
                with Handler.lock:
                    Handler.concurrent -= 1

        def respond(self):
            assert all(k not in self.headers for k in ("Cookie", "Authorization", "Referer"))
            if self.path == Handler.interrupt:
                time.sleep(0.1)
                self.send_error(503)
                return
            if self.path == "/redirect.mpd":
                self.send_response(302)
                self.send_header("Location", "https://other.com/absent.mpd")
                self.end_headers()
                return
            if self.path in ("/login.mp4", "/slow.mp4"):
                self.send_error(403 if self.path == "/login.mp4" else 429)
                return
            if self.path not in data:
                self.send_error(404)
                return
            body, etag = data[self.path], etags[self.path]
            if self.path.endswith((".m4s", ".ts")):
                time.sleep(0.02)
            if self.headers.get("If-None-Match") == etag:
                self.send_response(304)
                self.send_header("ETag", etag)
                self.end_headers()
                return
            request = self.headers.get("Range")
            if request and self.path != "/ignore.mp4":
                start, end = map(int, request.split("=")[1].split("-"))
                self.send_response(206)
                header_start = start + int(self.path == "/bad-range.mp4")
                self.send_header("Content-Range", f"bytes {header_start}-{end}/{len(body)}")
                body = body[start:end+1]
            else:
                self.send_response(200)
            self.send_header("ETag", etag)
            self.send_header("Content-Type", "text/html" if self.path == "/page.mp4" else "video/mp4")
            self.send_header("Accept-Ranges", "bytes")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

    with ThreadingHTTPServer(("127.0.0.1", 0), Handler) as server, ThreadPoolExecutor(1) as pool:
        job = pool.submit(server.serve_forever, 0.05)
        try:
            os.environ["PAWKET_BENCH_FIXTURE_ORIGIN"] = "http://127.0.0.1:" + str(server.server_port)
            yield Handler
        finally:
            server.shutdown()
            job.result(timeout=5)


def verify(d):
    # In a fixture build Pawket Episode refuses all remote requests unless they
    # are rewritten to the local test server. Driver has checked --info first.
    base = "https://anime.nexus/"
    with loopback() as handler:
        d.request(base + "watch/episode", error="offer_required")
        d.request(base + "dual.mp4", action="acquire", out=str(Path.cwd()), error="changed")
        assert not handler.calls
        for name, error in [("redirect.mpd", "blocked"), ("login.mp4", "restricted"),
                            ("slow.mp4", "restricted"), ("locked.m3u8", "protected"),
                            ("locked.mpd", "protected"), ("file.m3u8", "blocked"),
                            ("foreign.m3u8", "blocked"), ("blocked.m3u8", "blocked"),
                            ("page.mp4", "offer_required")]:
            d.request(base + name, error=error)
        assert not any(path.endswith(("secret", "segment.ts", "absent.mpd")) for path, _, _ in handler.calls)
        d.save(base + "masked.mp4", cache="rejected", error="protected")
        assert not list(Path("rejected").rglob("*.part*"))
        file_offer = d.request(base + "dual.mp4")
        assert file_offer["provider"] == "anime.nexus" and file_offer["deferred"]
        movie = d.save(base + "dual.mp4", revision=file_offer["revision"], audio="en", subtitle="es")
        assert not movie["deferred"] and movie["provider"] == "anime.nexus"
        d.save(base + "dual.mp4", revision="f" * 64, error="changed")
        opts = dict(audio="en", subtitle="en")
        handler.interrupt = "/video3.m4s"
        d.save(base + "main.m3u8", error="network", **opts)
        handler.interrupt = None
        resumed = d.save(base + "main.m3u8", **opts)
        d.report("resumed", resumed)
        assert resumed["stats"]["resumed"] and resumed["stats"]["cacheHits"] >= 2
        assert any(tag is not None for _, _, tag in handler.calls)
        assert 2 <= handler.peak <= 8, handler.peak
        d.save(base + "ranges.m3u8")
        dash = d.save("https://media.example.com/show.mpd", **opts)
        assert dash["provider"] == "https"
        large = d.save(base + "large.mp4")
        assert large["stats"]["parts"] == 2
        assert len([1 for name, part, _ in handler.calls if name == "/large.mp4" and part]) == 2
        fallback = d.save(base + "ignore.mp4")
        assert fallback["stats"]["fallback"] and fallback["sha256"] == large["sha256"]
        d.save(base + "bad-range.mp4", error="integrity")
        print("loopback PASS, max concurrent responses", handler.peak)
