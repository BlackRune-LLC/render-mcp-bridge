"""Exercise and measure a Windows app build on a private desktop with a fake engine."""

import argparse
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing
import http.client
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
from tempfile import TemporaryDirectory
import time
from urllib.parse import urlsplit


SOURCE = Path(__file__).resolve().parents[2]
DESKTOP = Path(__file__).with_name("HiddenDesktop.cs").resolve()
PROCESS_TREE = r"""
function Get-AppTree([int]$root) {
    $active = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId
    $tree = @($root)
    for ($index = 0; $index -lt $tree.Count; $index++) {
        $parent = $tree[$index]
        $tree += @($active | Where-Object { $_.ParentProcessId -eq $parent } |
            Select-Object -ExpandProperty ProcessId)
    }
    Get-Process -Id $tree -ErrorAction SilentlyContinue
}
"""
APP_LAUNCH = PROCESS_TREE + r"""
$ErrorActionPreference = 'Stop'
Add-Type -Path $env:FIXTURE_DESKTOP
$exe = $env:FIXTURE_EXE
$data = $env:FIXTURE_DATA
$command = '"{0}" --job-monitor --data-dir "{1}" --start-bridge-in-tray' -f $exe, $data
$simulateTray = $env:FIXTURE_TRAY_REGRESSION -eq '1'
$desktop = [HiddenDesktop]::Start("rb-idle-$PID", $exe, $command, $data, 4, $simulateTray)
try {
    $process = Get-Process -Id $desktop.ProcessId
    $null = $process.Handle
    if ($simulateTray) {
        $deadline = [DateTime]::UtcNow.AddSeconds(10)
        while (!$desktop.HasHiddenTrayPanel() -and [DateTime]::UtcNow -lt $deadline) {
            Start-Sleep -Milliseconds 100
        }
        if (!$desktop.HasHiddenTrayPanel()) { throw 'The tray fixture did not get a hidden panel.' }
    }
    [Console]::WriteLine($desktop.ProcessId)
    $null = [Console]::ReadLine()
} finally {
    $tree = @(Get-AppTree $desktop.ProcessId)
    foreach ($child in $tree) { $null = $child.Handle }
    if ($process -and !$process.HasExited) { $process.Kill(); $process.WaitForExit() }
    foreach ($child in $tree) {
        if (!$child.WaitForExit(3000)) {
            $child.Kill()
            $child.WaitForExit()
        }
        $child.Dispose()
    }
    $desktop.Dispose()
}
"""
MEMORY_SAMPLE = PROCESS_TREE + r"""
$p = @(Get-AppTree ([int]$env:FIXTURE_APP_PID))
if (!$p.Count) { throw 'Fixture app exited' }
[pscustomobject]@{
    processes = $p.Count
    private_mib = [Math]::Round(($p | Measure-Object PrivateMemorySize64 -Sum).Sum / 1MB, 2)
    working_set_mib = [Math]::Round(($p | Measure-Object WorkingSet64 -Sum).Sum / 1MB, 2)
} | ConvertTo-Json -Compress
"""


class Engine(BaseHTTPRequestHandler):
    def log_message(self, format, *args):
        pass

    def send_json(self, value, status=200):
        body = json.dumps(value).encode("ascii")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def do_GET(self):
        path = urlsplit(self.path).path
        state = Path("state").read_text().strip()
        history = self.server.history
        if path == "/system_stats":
            self.send_json({"system": {}, "devices": [{}]})
        elif path == "/queue" and state != "unknown":
            pending = [[0, "direct-fixture"]] if state == "busy" else []
            self.send_json({"queue_running": [], "queue_pending": pending})
        elif path == "/history" or path == "/history/fixture-prompt":
            self.send_json(history)
        elif path.startswith("/object_info"):
            self.send_json({})
        else:
            self.send_json({}, 404)

    def do_POST(self):
        if self.path == "/prompt":
            self.rfile.read(int(self.headers["Content-Length"]))
            self.server.history["fixture-prompt"] = {"outputs": {}}
            self.send_json({"prompt_id": "fixture-prompt"})
        else:
            self.send_json({}, 404)


def engine():
    args = argparse.ArgumentParser()
    args.add_argument("--listen", choices=["127.0.0.1"])
    args.add_argument("--port", type=int, required=True)
    options, _ = args.parse_known_args()
    with Path("launches").open("a") as launches:
        print(os.getpid(), file=launches)
    if Path("state").read_text().strip() == "fail":
        return
    time.sleep(0.4)
    with ThreadingHTTPServer(("127.0.0.1", options.port), Engine) as server:
        server.history = {}
        server.serve_forever()


def free_port():
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        return listener.getsockname()[1]


def fetch(port, path):
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=2)) as connection:
        connection.request("GET", path)
        response = connection.getresponse()
        if response.status == 200:
            return json.loads(response.read())
        return None


def online(port, path):
    try:
        return bool(fetch(port, path))
    except OSError:
        return False


def until(predicate, message, seconds=20):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        if result := predicate():
            return result
        time.sleep(0.15)
    raise AssertionError(message)


def mcp_tool(port, token_path, name, arguments=None):
    from verify_render_bridge import PROTOCOL_VERSION, post_mcp

    headers = {
        "Accept": "application/json, text/event-stream",
        "Content-Type": "application/json",
        "Authorization": "Bearer " + token_path.read_text().strip(),
    }
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=20)) as connection:
        init, _ = post_mcp(connection, headers, "initialize", request_id=1, params={
            "protocolVersion": PROTOCOL_VERSION, "capabilities": {},
            "clientInfo": {"name": "idle-fixture", "version": "1"},
        })
        headers["MCP-Protocol-Version"] = init["protocolVersion"]
        post_mcp(connection, headers, "notifications/initialized")
        result, _ = post_mcp(connection, headers, "tools/call", request_id=2, params={
            "name": name, "arguments": arguments or {},
        })
    if result.get("isError"):
        raise AssertionError(result)
    return json.loads(result["content"][0]["text"])


def exercise(exe, scratch, tray_regression=False):
    data = scratch / "profile"
    app = data / "app"
    engine_root = scratch / "engine"
    for directory in (app, engine_root / "input", engine_root / "output", scratch / "local"):
        directory.mkdir(parents=True)
    for name in ("comfy_mcp_server.py", "setup_render_bridge.py", "verify_render_bridge.py",
                 "requirements.txt", "LICENSE"):
        shutil.copyfile(SOURCE / name, app / name)
    shutil.copytree(Path(sys.prefix), app / ".venv")
    subprocess.run([sys.executable, "-m", "venv", "--without-pip", engine_root / ".venv"],
                   check=True, creationflags=subprocess.CREATE_NO_WINDOW)
    shutil.copyfile(__file__, engine_root / "main.py")
    state = engine_root / "state"
    state.write_text("busy")
    mcp_port, engine_port = free_port(), free_port()
    while mcp_port == engine_port:
        engine_port = free_port()
    (data / "mcp-port").write_text(str(mcp_port))
    (data / "settings.json").write_text(json.dumps({
        "COMFY_URL": f"http://127.0.0.1:{engine_port}", "COMFY_ROOT": str(engine_root),
        "PAUSE_FLAG": str(data / "gaming_mode.flag"),
    }))
    (data / "server.json").write_text('{"idle_stop_min":0.05,"idle_unload_min":0,"min_free_vram_gb":0}')
    token = data / "token.txt"
    env = {**os.environ, "FIXTURE_EXE": str(exe), "FIXTURE_DATA": str(data),
           "FIXTURE_DESKTOP": str(DESKTOP), "LOCALAPPDATA": str(scratch / "local"),
           "RENDER_BRIDGE_DATA_DIR": str(data), "MCP_TOKEN_FILE": str(token),
           "COMFY_BUSY_WAIT_S": "4", "PYTHONDONTWRITEBYTECODE": "1",
           "FIXTURE_TRAY_REGRESSION": str(int(tray_regression)),
           "TEMP": str(scratch), "TMP": str(scratch)}
    for key in ("MCP_PORT", "PUBLIC_URLS", "IDLE_UNLOAD_MIN", "MIN_FREE_VRAM_GB",
                "UNLOAD_LOCAL_LLMS", "RENDER_BRIDGE_APP_CONTROL"):
        env.pop(key, None)
    powershell = ["powershell.exe", "-NoProfile", "-NonInteractive", "-Command"]
    flags = subprocess.CREATE_NO_WINDOW

    def cli(*args, check=True):
        return subprocess.run([str(exe), "cli", "--data-dir", str(data), *args],
                              env=env, capture_output=True, text=True, timeout=18, check=check,
                              creationflags=flags)

    def call(name, arguments=None):
        return mcp_tool(mcp_port, token, name, arguments)

    def engine_up():
        return online(engine_port, "/system_stats")

    def wait_for_idle_stop():
        until(lambda: not engine_up(), "App-owned engine never stopped for idle")
        status = call("server_status")
        assert status.get("comfyui_state") == "idle_stopped", status
        assert not engine_up(), "Status woke the engine"

    with subprocess.Popen([*powershell, APP_LAUNCH], stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, env=env, text=True, creationflags=flags) as desktop:
        try:
            env["FIXTURE_APP_PID"] = str(int(desktop.stdout.readline().strip()))
            until(engine_up, "Engine did not start when the app opened")
            until(lambda: online(mcp_port, "/health"), "Bridge did not start")
            if tray_regression:
                for queue in ("busy", "unknown"):
                    state.write_text(queue)
                    time.sleep(6)
                    assert engine_up(), f"Hidden app stopped engine with a {queue} queue"
                state.write_text("idle")
                until(lambda: not engine_up(), "The hidden app did not apply the idle stop")
                result = json.loads(cli("wake").stdout)
                assert json.loads(result["content"][0]["text"])["comfyui"] == "running"
                assert len((engine_root / "launches").read_text().splitlines()) == 2
                print("Hidden app preserved busy and unknown queues, stopped idle, and woke via CLI")
                return
            for queue in ("busy", "unknown"):
                state.write_text(queue)
                time.sleep(6)
                assert engine_up(), f"Engine stopped with {queue} queue"
                print(f"Preserved engine with {queue} queue", flush=True)
            state.write_text("idle")
            wait_for_idle_stop()
            print("Stopped idle engine and reported idle state without waking", flush=True)

            with ThreadPoolExecutor(max_workers=2) as workers:
                wake = workers.submit(cli, "wake")
                workflow = workers.submit(call, "run_workflow", {
                    "workflow": {"1": {"class_type": "Fixture", "inputs": {}}}, "preview": False,
                })
                cli_result = json.loads(wake.result().stdout)
                assert json.loads(cli_result["content"][0]["text"])["comfyui"] in {"running", "already_running"}
                assert workflow.result()["prompt_id"] == "fixture-prompt"
            assert len((engine_root / "launches").read_text().splitlines()) == 2
            print("MCP workflow and concurrent CLI wake shared one ready engine", flush=True)
            wait_for_idle_stop()

            for _ in range(5):
                assert not engine_up(), "Engine restarted during memory sample"
                sample = subprocess.check_output([*powershell, MEMORY_SAMPLE], env=env,
                                                 text=True, creationflags=flags)
                print(f"Whole app system memory {sample.strip()}", flush=True)
                time.sleep(1)

            state.write_text("fail")
            assert cli("wake", check=False).returncode != 0
            assert not engine_up(), "Failed launch claimed readiness"
            print("CLI wake failed when engine never became ready", flush=True)
            state.write_text("idle")
            cli("wake")
            wait_for_idle_stop()
            print("CLI woke engine after a failed attempt", flush=True)

            python = engine_root / ".venv/Scripts/python.exe"
            with subprocess.Popen([python, "main.py", "--listen", "127.0.0.1", "--port", str(engine_port)],
                                  env=env, cwd=engine_root, creationflags=flags) as external:
                try:
                    until(engine_up, "External stand-in did not start")
                    cli("wake")
                    time.sleep(6)
                    assert engine_up() and external.poll() is None
                    print("Preserved externally launched engine", flush=True)
                finally:
                    external.terminate()
        finally:
            if desktop.poll() is None:
                desktop.stdin.write("\n")
                desktop.stdin.flush()
                assert desktop.wait(timeout=15) == 0


if __name__ == "__main__":
    if sys.argv[1:2] == ["--listen"]:
        engine()
    else:
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("exe", type=Path)
        parser.add_argument("scratch", type=Path)
        parser.add_argument("--tray-regression", action="store_true")
        options = parser.parse_args()
        if os.name != "nt" or sys.prefix == sys.base_prefix:
            parser.error("Run with a Windows virtual environment containing the pinned dependencies")
        sys.path.insert(0, str(SOURCE))
        with TemporaryDirectory(dir=options.scratch.resolve(strict=True)) as directory:
            exercise(options.exe.resolve(strict=True), Path(directory), options.tray_regression)
