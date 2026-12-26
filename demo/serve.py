#!/usr/bin/env python3
"""
本地把 demo 应用跑起来（127.0.0.1:18765），顺手把 SDK 也挂在同一域：
  /linkrun-sdk.js  ->  ../sdk/linkrun-sdk.js
  其它             ->  ./（demo 目录）

用法：python3 demo/serve.py   （在 linkrun-platform 目录下执行）
然后基座里打开：linkrun://127.0.0.1:18765/index.html
"""
import http.server
import os
import socketserver

ROOT = os.path.dirname(os.path.abspath(__file__))
SDK = os.path.join(os.path.dirname(ROOT), "sdk", "linkrun-sdk.js")
PORT = int(os.environ.get("PORT", "18765"))


class Handler(http.server.SimpleHTTPRequestHandler):
    def __init__(self, *a, **kw):
        super().__init__(*a, directory=ROOT, **kw)

    def do_GET(self):
        if self.path.split("?")[0] == "/linkrun-sdk.js":
            with open(SDK, "rb") as f:
                body = f.read()
            self.send_response(200)
            self.send_header("Content-Type", "application/javascript; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Cache-Control", "no-store")
            self.end_headers()
            self.wfile.write(body)
            return
        super().do_GET()

    def end_headers(self):
        self.send_header("Cache-Control", "no-store")
        super().end_headers()

    def log_message(self, fmt, *args):
        print("[demo]", fmt % args)


if __name__ == "__main__":
    socketserver.TCPServer.allow_reuse_address = True
    with socketserver.TCPServer(("127.0.0.1", PORT), Handler) as httpd:
        print(f"demo 已启动： http://127.0.0.1:{PORT}/")
        print(f"在基座里打开： linkrun://127.0.0.1:{PORT}/index.html")
        httpd.serve_forever()
