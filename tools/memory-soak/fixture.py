"""Loopback-only backend stub and isolated MCP server launcher for the Windows soak."""

import argparse
import asyncio
import base64
import hashlib
import json
import os
import site
import socket
import sys
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from urllib.parse import urlsplit


class IdleBackend(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, format, *args):
        pass

    def do_GET(self):
        path = urlsplit(self.path).path
        if path == "/ws" and self.headers.get("Upgrade", "").lower() == "websocket":
            self.idle_websocket()
            return
        responses = {
            "/api/jobs": {"jobs": []},
            "/history": {},
            "/queue": {"queue_running": [], "queue_pending": []},
            "/system_stats": {"system": {}, "devices": []},
        }
        body = json.dumps(responses.get(path, {})).encode()
        self.send_response(200 if path in responses else 404)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def idle_websocket(self):
        key = self.headers["Sec-WebSocket-Key"]
        if not key:
            self.send_error(400)
            return
        handshake = base64.b64encode(hashlib.sha1(
            (key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11").encode("ascii")
        ).digest()).decode("ascii")
        self.send_response(101)
        self.send_header("Connection", "Upgrade")
        self.send_header("Upgrade", "websocket")
        self.send_header("Sec-WebSocket-Accept", handshake)
        self.end_headers()
        self.close_connection = True
        # An idle ComfyUI sends queue status and never reports a rendering job.
        message = b'{"type":"status","data":{"status":{"exec_info":{"queue_remaining":0}}}}'
        frame = bytes((0x81, len(message))) + message
        try:
            while True:
                self.wfile.write(frame)
                time.sleep(10)
        except OSError:
            pass


def backend(ready):
    # A bound socket without a listener keeps the unreachable port reserved.
    with socket.socket() as unreachable, ThreadingHTTPServer(("127.0.0.1", 0), IdleBackend) as server:
        unreachable.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        unreachable.bind(("127.0.0.1", 0))
        def stop_on_parent_exit():
            sys.stdin.read()
            server.shutdown()

        threading.Thread(target=stop_on_parent_exit, daemon=True).start()
        write_ready(ready, {
            "pid": os.getpid(),
            "reachable": server.server_port,
            "unreachable": unreachable.getsockname()[1],
        })
        server.serve_forever()


def write_ready(path, info):
    temporary = path.with_suffix(".tmp")
    temporary.write_text(json.dumps(info), encoding="utf-8")
    temporary.replace(path)


def mcp_server(source, dependencies, data, backend_port, ready):
    data.mkdir()
    for name in ("input", "output", "localappdata"):
        (data / name).mkdir()
    fixture = {
        "COMFY_ROOT": str(data),
        "COMFY_URL": f"http://127.0.0.1:{backend_port}",
        "IDLE_UNLOAD_MIN": "0",
        "LOCALAPPDATA": str(data / "localappdata"),
        "MCP_HOST": "127.0.0.1",
        "MCP_TOKEN_FILE": str(data / "fixture-credential"),
        "PAUSE_FLAG": str(data / "gaming_mode.flag"),
        "RENDER_BRIDGE_DATA_DIR": str(data),
        "RENDER_BRIDGE_MANAGED_ID": "memory-soak",
        "RENDER_BRIDGE_PANEL_MANAGED": "1",
    }
    for name in ("COMFY_INPUT_DIR", "COMFY_OUTPUT_DIR", "PUBLIC_URLS"):
        os.environ.pop(name, None)
    os.environ.update(fixture)
    site.addsitedir(str(dependencies))
    sys.path.insert(0, str(source))

    with socket.socket() as listener:
        listener.setsockopt(socket.SOL_SOCKET, socket.SO_EXCLUSIVEADDRUSE, 1)
        listener.bind(("127.0.0.1", 0))
        port = listener.getsockname()[1]
        os.environ["MCP_PORT"] = str(port)
        import comfy_mcp_server as bridge

        # Give the production ASGI server the already reserved socket. This avoids
        # releasing then rebinding a port and leaves its auth and health code intact.
        def bind_fixture(hosts, requested_port):
            assert hosts == ["127.0.0.1"] and requested_port == port
            write_ready(ready, {"port": port, "pid": os.getpid()})
            return [listener]

        bridge.bind_listen_sockets = bind_fixture
        asyncio.run(bridge.amain())


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    modes = parser.add_subparsers(dest="mode", required=True)
    stub = modes.add_parser("backend")
    stub.add_argument("ready", type=Path)
    server = modes.add_parser("server")
    for name in ("source", "dependencies", "data"):
        server.add_argument(name, type=Path)
    server.add_argument("backend_port", type=int)
    server.add_argument("ready", type=Path)
    args = parser.parse_args()
    if args.mode == "backend":
        backend(args.ready)
    else:
        mcp_server(args.source, args.dependencies, args.data, args.backend_port, args.ready)


if __name__ == "__main__":
    main()
