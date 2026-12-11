"""Set RENDER_BRIDGE_TEST_EXE to a CLI-enabled app build and run unittest test_cli."""

import http.client
import json
import os
from pathlib import Path
import secrets
import socket
import subprocess
import tempfile
import threading
import time
import unittest
from unittest.mock import AsyncMock, patch

import uvicorn

import comfy_mcp_server as bridge
from verify_render_bridge import PROTOCOL_VERSION, post_mcp


@unittest.skipUnless(os.environ.get("RENDER_BRIDGE_TEST_EXE"), "requires an app build")
class CliTests(unittest.TestCase):
    def setUp(self):
        self.token = secrets.token_urlsafe(32)
        self.data = Path(self.enterContext(tempfile.TemporaryDirectory()))
        self.token_path = self.data / "token.txt"
        self.token_path.write_text(self.token + "\n", encoding="ascii")
        listener = self.enterContext(socket.socket())
        listener.bind(("127.0.0.1", 0))
        self.port = listener.getsockname()[1]
        (self.data / "mcp-port").write_text(str(self.port), encoding="ascii")
        self.env = {
            **os.environ,
            "RENDER_BRIDGE_DATA_DIR": str(self.data),
            "MCP_PORT": "1",
            "HTTP_PROXY": "http://127.0.0.1:1",
            "ALL_PROXY": "http://127.0.0.1:1",
            "NO_PROXY": "",
        }
        self.env.pop("MCP_TOKEN_FILE", None)
        self.exe = str(Path(self.env["RENDER_BRIDGE_TEST_EXE"]).resolve(strict=True))
        self.env["RENDER_BRIDGE_TEST_EXE"] = self.exe
        self.start_server(listener)

    def start_server(self, listener):
        app = bridge.mcp.streamable_http_app(stateless_http=True, host="127.0.0.1")

        def desktop_reply(_action, body=b"", **_options):
            if _action == b"S":
                return {"comfyui": "starting"}
            request = json.loads(body[4:] if _action == b"G" else body[2:])
            if "theme" in request and isinstance(request["theme"], dict):
                request["theme"] = dict(sorted(request["theme"].items()))
            return {"fixture": request}

        self.enterContext(patch.object(bridge, "_app_request", AsyncMock(side_effect=desktop_reply)))
        self.enterContext(patch.object(bridge, "comfy_up", AsyncMock(return_value=True)))
        # Keep all requests within the MCP app and the mock. No app or backend
        # process is started, even if the host already has an installation.
        server = uvicorn.Server(uvicorn.Config(
            bridge.BearerAuth(app, self.token), access_log=False, log_level="error",
        ))
        thread = threading.Thread(target=server.run, kwargs={"sockets": [listener]}, daemon=True)
        thread.start()

        def stop():
            server.should_exit = True
            thread.join(timeout=5)
            self.assertFalse(thread.is_alive(), "MCP fixture failed to stop")

        self.addCleanup(stop)
        deadline = time.monotonic() + 5
        while not server.started and thread.is_alive() and time.monotonic() < deadline:
            time.sleep(0.01)
        self.assertTrue(server.started, "MCP fixture failed to start")

    def spawn(self, argv, input=None):
        return subprocess.run(
            argv, input=input, capture_output=True, encoding="utf-8",
            env=self.env, timeout=10,
            creationflags=subprocess.CREATE_NO_WINDOW if os.name == "nt" else 0,
        )

    def cli(self, *args, input=None):
        return self.spawn([self.exe, "cli", *args], input=input)

    def success(self, process):
        self.assertEqual(process.returncode, 0, process.stderr)
        self.assertEqual(process.stderr, "")
        self.assertNotIn(self.token, process.stdout)
        return json.loads(process.stdout)

    def failure(self, process, diagnostic):
        self.assertNotEqual(process.returncode, 0)
        self.assertEqual(process.stdout, "")
        self.assertNotIn(self.token, process.stderr)
        self.assertIn(diagnostic, process.stderr)

    def mcp_session(self):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=5)
        self.addCleanup(connection.close)
        headers = {
            "Accept": "application/json, text/event-stream",
            "Content-Type": "application/json",
            "Authorization": f"Bearer {self.token}",
        }
        init, _ = post_mcp(connection, headers, "initialize", request_id=1, params={
            "protocolVersion": PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": {"name": "test", "version": "1"},
        })
        headers["MCP-Protocol-Version"] = init["protocolVersion"]
        post_mcp(connection, headers, "notifications/initialized")
        return connection, headers

    def test_list_describe_and_read_only_calls_match_mcp(self):
        connection, headers = self.mcp_session()
        tools, _ = post_mcp(connection, headers, "tools/list", request_id=2)
        self.assertEqual(self.success(self.cli("list")), tools)
        definitions = {tool["name"]: tool for tool in tools["tools"]}
        self.assertEqual(self.success(self.cli("describe", "get_appearance")), definitions["get_appearance"])
        for name, arguments in (
            ("get_appearance", {}),
            ("get_app_diagnostics", {}),
            ("check_prerequisites", {}),
            ("get_server_options", {}),
            ("get_network_state", {}),
            ("inspect_comfy_queue", {}),
            ("list_installed_models", {"offset": 1}),
            ("verify_model_pack", {"name": "Z-Image Turbo"}),
            ("export_setup_config", {}),
            ("get_custom_theme", {}),
            ("apply_custom_theme", {"theme": {"version": 1, "name": "Fixture"}}),
            ("import_custom_theme", {"theme": {"version": 1, "name": "Fixture"}}),
            ("export_custom_theme", {}),
            ("reset_custom_theme", {}),
            ("export_pipeline", {"name": "fixture workflow with \"quotes\""}),
        ):
            with self.subTest(name=name):
                expected, _ = post_mcp(connection, headers, "tools/call", request_id=3,
                                       params={"name": name, "arguments": arguments})
                encoded = json.dumps(arguments)
                self.assertEqual(self.success(self.cli("call", name, encoded)), expected)
                self.assertEqual(self.success(self.cli("call", name, "--stdin", input=encoded)), expected)

    def test_missing_and_wrong_token_fail_without_stdout(self):
        self.token_path.write_text("incorrect_" * 4, encoding="ascii")
        self.failure(self.cli("list"), "rejected the private token")
        self.failure(self.cli("call", "reset_custom_theme"), "rejected the private token")
        self.token_path.unlink()
        self.failure(self.cli("list"), "missing or unreadable")
        self.failure(self.cli("call", "export_setup_config"), "missing or unreadable")
        self.assertFalse(self.token_path.exists())

    def test_desktop_actions_through_live_authenticated_cli(self):
        workflow = {"1": {"class_type": "Fixture", "inputs": {}}}
        for name, arguments in {
            "copy_finished_assets": {"destination": "library"},
            "asset_copy_status": {"copy_id": 1},
            "pause_model_pack": {"transfer_id": 1},
            "resume_model_pack": {"transfer_id": 1},
            "inspect_staged_node_pack": {},
            "discard_staged_node_pack": {"stage_id": "fixture"},
            "open_pipeline": {"name": "Fixture"},
            "validate_pipeline_draft": {"workflow": workflow},
            "save_pipeline": {"name": "Fixture", "workflow": workflow},
            "validate_builtin_pipeline": {"variant": "distilled"},
            "save_builtin_pipeline_revision": {"variant": "distilled"},
            "test_pipeline": {"name": "Fixture", "revision": "f" * 64},
            "pipeline_test_status": {"job_id": "fixture-job"},
            "first_render_challenge": {},
            "verify_first_render_receipt": {"signed_path": "/files/fixture.png"},
            "set_memory_options": {"ram_fallback": True, "min_free_ram_gb": 12.5},
        }.items():
            with self.subTest(tool=name):
                result = self.success(self.cli("call", name, "--stdin", input=json.dumps(arguments)))
                request = json.loads(result["content"][0]["text"])["fixture"]
                self.assertEqual(request.pop("operation"), name)
                for field, value in arguments.items():
                    self.assertEqual(request[field], value)

    def test_wake_waits_for_comfyui_through_the_authenticated_mcp_tool(self):
        result = self.success(self.cli("wake"))
        self.assertEqual(json.loads(result["content"][0]["text"]), {"comfyui": "running"})
        self.token_path.unlink()
        self.failure(self.cli("wake"), "missing or unreadable")

    def test_invalid_json_and_tool_fail_without_stdout(self):
        self.failure(self.cli("call", "get_appearance", "[]"), "JSON object")
        self.failure(self.cli("describe", "missing_tool"), "No MCP tool")
        self.failure(self.cli("call", "missing_tool"), "reported an error")
        self.failure(self.cli("call", "list_installed_models", '{"offset":-1}'), "reported an error")
        self.failure(self.cli("call", "import_custom_theme", '{"theme":"../theme.json"}'), "reported an error")

    @unittest.skipUnless(os.name == "nt", "Windows shell capture")
    def test_windows_shells_capture_json_and_exit_code(self):
        powershell = [
            "powershell.exe", "-NoProfile", "-NonInteractive", "-Command",
            "& $env:RENDER_BRIDGE_TEST_EXE cli call get_appearance | Write-Output; exit $LASTEXITCODE",
        ]
        # cmd's command text uses cmd quoting, not the C runtime's argv rules.
        cmd = 'cmd.exe /d /s /c ""%RENDER_BRIDGE_TEST_EXE%" cli call get_appearance"'
        expected = self.success(self.cli("call", "get_appearance"))
        for label, shell in (("PowerShell", powershell), ("cmd", cmd)):
            with self.subTest(shell=label):
                self.assertEqual(self.success(self.spawn(shell)), expected)
        self.token_path.unlink()
        for label, shell in (("PowerShell", powershell), ("cmd", cmd)):
            with self.subTest(shell=label):
                self.failure(self.spawn(shell), "missing or unreadable")
