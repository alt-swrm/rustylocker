"""Stands in for Ollama in tool/test_server.sh: "reads" every picture as the same made-up receipt.

A picture followed by the bytes "RL-TEST:<text>" is read as that text instead, and
"RL-TEST:!slow" takes a minute.
"""

import base64
import json
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

RECEIPT = """CORNER SHOP
2026-12-01
PARAGON FISKALNY
Maslo Ekstra 82% A 2 x8,00 16,00A
Banany luz C 0,5 x7,00 3,50C
Pilka nozna A 1 x10,00 10,00A
SUMA PLN 29,50
"""


class Handler(BaseHTTPRequestHandler):
    def reply(self, value):
        body = json.dumps(value).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        self.reply({"models": [{"name": "glm-ocr:latest"}]})

    def do_POST(self):
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        picture = base64.b64decode(request["messages"][0]["images"][0])
        _, marker, text = picture.rpartition(b"RL-TEST:")
        time.sleep(60 if marker and text == b"!slow" else 1)
        self.reply({"message": {"role": "assistant", "content": text.decode() if marker else RECEIPT}})

    def log_message(self, *args):
        pass


ThreadingHTTPServer(("127.0.0.1", 11434), Handler).serve_forever()
