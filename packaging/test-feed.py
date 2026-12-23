#!/usr/bin/env python3
"""A stand-in for GitHub's release feed, for testing updates.

  python packaging/test-feed.py DIST_DIR PORT [bad]

Serves the packages in DIST_DIR as release 999.0.0 (with "bad", their
checksums are wrong)."""
import hashlib, http.server, json, os, re, socketserver, sys

dist, port, bad = sys.argv[1], int(sys.argv[2]), "bad" in sys.argv[3:]
files = {re.sub(r"\d+\.\d+\.\d+", "999.0.0", n): os.path.join(dist, n) for n in os.listdir(dist)}
sums = "".join(f"{'0' * 64 if bad else hashlib.sha256(open(p, 'rb').read()).hexdigest()}  {n}\n" for n, p in files.items()).encode()
base = f"http://127.0.0.1:{port}/"
feed = json.dumps({"tag_name": "v999.0.0", "body": "## What's new\n\ntest", "assets": [
    {"name": n, "size": os.path.getsize(p), "browser_download_url": base + n} for n, p in files.items()
] + [{"name": "SHA256SUMS.txt", "size": len(sums), "browser_download_url": base + "SHA256SUMS.txt"}]}).encode()


class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        n = self.path.strip("/")
        data = feed if n == "latest" else sums if n == "SHA256SUMS.txt" else open(files[n], "rb").read() if n in files else None
        self.send_response(200 if data else 404)
        self.send_header("Content-Length", str(len(data or b"")))
        self.end_headers()
        self.wfile.write(data or b"")

    def log_message(self, *a):
        pass


# (not http.server's own server: it looks up this computer's name first, which
# takes a Mac half a minute)
socketserver.ThreadingTCPServer.allow_reuse_address = True
socketserver.ThreadingTCPServer(("127.0.0.1", port), H).serve_forever()
