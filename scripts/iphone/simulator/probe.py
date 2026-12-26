"""Serves this folder and the shortcut, the latter as whatever type is asked."""
import http.server
import pathlib
import sys
import urllib.parse

HERE = pathlib.Path(__file__).parent
SHORTCUT = HERE.parents[2] / "assets/iphone/Pawket.shortcut"


class Probe(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        where = urllib.parse.urlsplit(self.path)
        kind = urllib.parse.parse_qs(where.query).get("type", ["application/octet-stream"])[0]
        body = SHORTCUT.read_bytes()
        if where.path == "/probe.html":
            kind, body = "text/html", (HERE / "probe.html").read_bytes()
        elif where.path != "/Pawket.shortcut":
            return self.send_error(404)
        print("asked:", self.path, self.headers.get("User-Agent"), flush=True)
        self.send_response(200)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


http.server.ThreadingHTTPServer(("", int(sys.argv[1])), Probe).serve_forever()
