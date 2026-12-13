"""Render host controls using local stand-ins."""

import asyncio
import hashlib
import hmac
import json
import tempfile
from types import SimpleNamespace
import unittest
from pathlib import Path
from unittest.mock import AsyncMock, patch

import httpx

import comfy_mcp_server as bridge


class HostControlsTests(unittest.IsolatedAsyncioTestCase):
    async def test_desktop_action_tools_authenticate_and_forward(self):
        calls = {
            "copy_finished_assets": ({"destination": "library"}, {"destination": "elsewhere"}),
            "asset_copy_status": ({"copy_id": 1}, {"copy_id": "bad"}),
            "pause_model_pack": ({"transfer_id": 1}, {"transfer_id": "bad"}),
            "resume_model_pack": ({"transfer_id": 1}, {"transfer_id": "bad"}),
            "inspect_staged_node_pack": ({}, None),
            "discard_staged_node_pack": ({"stage_id": "abc"}, {"stage_id": []}),
            "open_pipeline": ({"name": "Fixture"}, {"name": []}),
            "validate_pipeline_draft": ({"workflow": {}}, {"workflow": []}),
            "save_pipeline": ({"name": "Fixture", "workflow": {}}, {"name": [], "workflow": {}}),
            "validate_builtin_pipeline": ({"variant": "distilled"}, {"variant": "bad"}),
            "save_builtin_pipeline_revision": ({"variant": "distilled"}, {"variant": "bad"}),
            "test_pipeline": ({"name": "Fixture", "revision": "abc"}, {"revision": []}),
            "pipeline_test_status": ({"job_id": "abc"}, {"job_id": []}),
            "first_render_challenge": ({}, None),
            "verify_first_render_receipt": ({"signed_path": "/files/fixture"}, {"signed_path": []}),
        }
        app = bridge.mcp.streamable_http_app(stateless_http=True, host="127.0.0.1")
        auth = bridge.BearerAuth(app, "fixture-bearer")
        key = b"g" * 32
        seen = []

        async def panel(reader, writer):
            try:
                nonce = bytes(range(16))
                writer.write(nonce)
                await writer.drain()
                header = await reader.readexactly(33)
                length = await reader.readexactly(4)
                body = await reader.readexactly(int.from_bytes(length, "big"))
                proof = hmac.digest(key, nonce + b"G" + length + body, "sha256")
                if header != b"G" + proof:
                    return
                seen.append(json.loads(body))
                writer.write(b'{"fixture":true}\n')
                await writer.drain()
            finally:
                writer.close()
                await writer.wait_closed()

        async with await asyncio.start_server(panel, "127.0.0.1", 0) as server, \
                app.router.lifespan_context(app), httpx.AsyncClient(
            transport=httpx.ASGITransport(app=auth),
            base_url="http://127.0.0.1:8189",
            headers={"Accept": "application/json, text/event-stream"},
        ) as client:
            port = server.sockets[0].getsockname()[1]
            self.enterContext(patch.dict(bridge.os.environ, {
                "RENDER_BRIDGE_APP_CONTROL": f"{port}:{key.hex()}",
            }))
            async def call(name, arguments, token=None):
                headers = {"Authorization": f"Bearer {token}"} if token else {}
                return await client.post("/mcp", headers=headers, json={
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": name, "arguments": arguments},
                })

            for name, (good, bad) in calls.items():
                with self.subTest(tool=name):
                    for token in (None, "wrong"):
                        self.assertEqual((await call(name, good, token)).status_code, 401)
                    before = len(seen)
                    if bad is not None:
                        self.assertIn('"isError":true', (await call(name, bad, "fixture-bearer")).text)
                    self.assertEqual(len(seen), before)
                    response = await call(name, good, "fixture-bearer")
                    message = next(line[6:] for line in response.text.splitlines() if line.startswith("data: "))
                    result = json.loads(message)["result"]
                    self.assertFalse(result["isError"], result)
                    self.assertEqual(json.loads(result["content"][0]["text"]), {"fixture": True})
                    self.assertEqual(len(seen), before + 1)
                    request = seen[-1]
                    self.assertEqual(request["operation"], name)
                    for field, value in good.items():
                        self.assertEqual(request[field], value)

    async def test_engine_demand_shares_wake_and_waits_for_readiness(self):
        checked = asyncio.Event()
        ready = asyncio.Event()

        async def stats(*, timeout=3):
            checked.set()
            return ready.is_set()

        with patch.dict(bridge.os.environ, {"RENDER_BRIDGE_APP_CONTROL": "fixture"}), \
                patch.object(bridge, "comfy_up", stats), \
                patch.object(bridge, "_app_request", AsyncMock(return_value={"comfyui": "starting"})) as panel:
            first = asyncio.create_task(bridge.ensure_comfy())
            second = asyncio.create_task(bridge.ensure_comfy())
            try:
                await asyncio.wait_for(checked.wait(), 2)
                panel.assert_awaited_once_with(b"S")
                self.assertFalse(first.done())
                self.assertFalse(second.done())
            finally:
                ready.set()
                await asyncio.gather(first, second)

    async def test_failed_wake_can_be_retried(self):
        with patch.dict(bridge.os.environ, {"RENDER_BRIDGE_APP_CONTROL": "fixture"}), \
                patch.object(bridge, "comfy_up", AsyncMock(return_value=True)), \
                patch.object(bridge, "_app_request", AsyncMock(side_effect=[
                    bridge.ToolError("Could not start the selected ComfyUI build."),
                    {"comfyui": "starting"},
                ])) as panel:
            with self.assertRaisesRegex(bridge.ToolError, "Could not start"):
                await bridge.ensure_comfy()
            await bridge.ensure_comfy()
            self.assertEqual(panel.await_count, 2)

    async def test_server_status_reports_idle_stop_without_waking(self):
        with patch.dict(bridge.os.environ, {"RENDER_BRIDGE_APP_CONTROL": "fixture"}), \
                patch.object(bridge, "comfy_up", AsyncMock(return_value=False)), \
                patch.object(bridge, "_app_request", AsyncMock(return_value={"comfyui": "idle_stopped"})) as panel:
            status = json.loads(await bridge.server_status())
            self.assertFalse(status["comfyui_running"])
            self.assertEqual(status["comfyui_state"], "idle_stopped")
            panel.assert_awaited_once_with(b"Q")

    async def test_managed_pipeline_import_propagates_a_start_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            monitor = Path(directory) / "monitor" / "RenderBridgeMonitor.exe"
            monitor.parent.mkdir()
            monitor.touch()
            env = {"RENDER_BRIDGE_PIPELINE_DATA_DIR": directory, "RENDER_BRIDGE_APP_CONTROL": "fixture"}
            process = SimpleNamespace(returncode=0, communicate=AsyncMock(return_value=(
                b'{"id":"fixture","name":"Fixture"}', b"",
            )))
            with patch.dict(bridge.os.environ, env), \
                    patch.object(bridge, "_app_request", AsyncMock(side_effect=bridge.ToolError("Engine failed"))), \
                    patch.object(bridge.asyncio, "create_subprocess_exec", AsyncMock(return_value=process)) as importer:
                with self.assertRaisesRegex(bridge.ToolError, "Engine failed"):
                    await bridge.add_pipeline("Fixture", {"1": {"class_type": "Fixture", "inputs": {}}})
                importer.assert_not_awaited()
                with patch.object(bridge, "_app_request", AsyncMock(return_value={"comfyui": "starting"})) as panel, \
                        patch.object(bridge, "comfy_up", AsyncMock(return_value=True)):
                    self.assertEqual((await bridge.add_pipeline("Fixture", {}))["id"], "fixture")
                    panel.assert_awaited_once_with(b"S")
                    importer.assert_awaited_once()

    async def test_catalog_operations_that_read_the_engine_wait_for_it(self):
        with patch.object(bridge, "ensure_comfy", AsyncMock(side_effect=bridge.ToolError("Engine failed"))) as ready, \
                patch.object(bridge, "_app_request", AsyncMock(return_value={})) as panel:
            with self.assertRaisesRegex(bridge.ToolError, "Engine failed"):
                await bridge.list_nodes()
            ready.assert_awaited_once()
            panel.assert_not_awaited()
            for fn in (bridge.download_model_pack, bridge.repair_model_pack):
                await fn("Fixture")
                self.assertEqual(panel.call_args.kwargs["timeout"], bridge._CONFIRMATION_REPLY_TIMEOUT)
            ready.assert_awaited_once()

    async def test_app_preferences_require_auth_and_validate_before_contacting_app(self):
        calls = {
            "get_app_diagnostics": {},
            "get_appearance": {},
            "set_appearance": {"theme": "dark"},
            "get_start_at_sign_in": {},
            "set_start_at_sign_in": {"enabled": True},
            "check_app_update": {},
            "get_storage_folders": {},
            "set_memory_options": {"ram_fallback": True, "min_free_ram_gb": 12.5},
        }
        invalid = [
            ("set_appearance", {"theme": "../other"}),
            ("set_start_at_sign_in", {"enabled": "true"}),
            ("set_start_at_sign_in", {"enabled": 1}),
            ("set_memory_options", {"ram_fallback": 1}),
            ("set_memory_options", {"ram_fallback": True, "min_free_ram_gb": "8"}),
            ("set_memory_options", {"ram_fallback": True, "min_free_ram_gb": -1}),
        ]
        app = bridge.mcp.streamable_http_app(stateless_http=True, host="127.0.0.1")
        auth = bridge.BearerAuth(app, "fixture-bearer")
        post_auth = {"Authorization": "Bearer fixture-bearer"}
        panel = AsyncMock(return_value={"fixture": True})
        self.enterContext(patch.object(bridge, "_app_request", panel))
        async with app.router.lifespan_context(app), httpx.AsyncClient(
            transport=httpx.ASGITransport(app=auth),
            base_url="http://127.0.0.1:8189",
            headers={"Accept": "application/json, text/event-stream"},
        ) as client:
            async def call(name, arguments, headers=None):
                return await client.post("/mcp", headers=headers, json={
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": name, "arguments": arguments},
                })

            for name, arguments in calls.items():
                for headers in (None, {"Authorization": "Bearer wrong"}):
                    self.assertEqual((await call(name, arguments, headers)).status_code, 401, name)
            for name, arguments in invalid:
                self.assertIn('"isError":true', (await call(name, arguments, post_auth)).text)
            panel.assert_not_awaited()
            for name, arguments in calls.items():
                response = await call(name, arguments, post_auth)
                self.assertIn("fixture", response.text, name)
                frame, body = panel.call_args.args
                self.assertEqual(frame, b"P")
                self.assertEqual(int.from_bytes(body[:2], "big"), len(body[2:]))
                self.assertEqual(json.loads(body[2:]), {"operation": name, **arguments})

    async def test_catalog_requires_bearer_and_forwards_an_authenticated_request(self):
        key = b"c" * 32
        seen = []

        async def panel(reader, writer):
            try:
                nonce = b"catalog-nonce---"
                writer.write(nonce)
                await writer.drain()
                header = await reader.readexactly(33)
                if header[:1] == b"S":
                    self.assertEqual(header[1:], hmac.digest(key, nonce + b"S", "sha256"))
                    writer.write(b'{"comfyui":"already_running"}\n')
                    await writer.drain()
                    return
                length = await reader.readexactly(2)
                body = await reader.readexactly(int.from_bytes(length, "big"))
                self.assertEqual(header[:1], b"C")
                self.assertEqual(header[1:], hmac.digest(key, nonce + b"C" + length + body, "sha256"))
                seen.append(json.loads(body))
                writer.write(b'{"packs":[]}\n')
                await writer.drain()
            finally:
                writer.close()
                await writer.wait_closed()

        app = bridge.mcp.streamable_http_app(stateless_http=True, host="127.0.0.1")
        auth = bridge.BearerAuth(app, "fixture-bearer")
        call = {"jsonrpc": "2.0", "id": 1, "method": "tools/call",
                "params": {"name": "list_model_packs", "arguments": {}}}
        async with await asyncio.start_server(panel, "127.0.0.1", 0) as server, \
                app.router.lifespan_context(app), httpx.AsyncClient(
                    transport=httpx.ASGITransport(app=auth),
                    base_url="http://127.0.0.1:8189",
                    headers={"Accept": "application/json, text/event-stream"},
                ) as client:
            port = server.sockets[0].getsockname()[1]
            with patch.dict(bridge.os.environ, {"RENDER_BRIDGE_APP_CONTROL": f"{port}:{key.hex()}"}), \
                    patch.object(bridge, "comfy_up", AsyncMock(return_value=True)):
                for name, arguments in {
                    "list_nodes": {}, "list_node_packs": {}, "list_model_packs": {},
                    "download_model_pack": {"name": "Z-Image Turbo"},
                    "repair_model_pack": {"name": "Z-Image Turbo"},
                    "download_model": {"repository": "owner/model", "revision": "1" * 40,
                                       "filename": "model.safetensors", "category": "loras"},
                    "approve_confirmation": {"approved": True},
                    "model_pack_status": {}, "cancel_model_pack": {"transfer_id": 1},
                    "list_pipelines": {}, "export_pipeline": {"name": "Fixture"},
                }.items():
                    payload = {**call, "params": {"name": name, "arguments": arguments}}
                    for headers in ({}, {"Authorization": "Bearer wrong"}):
                        denied = await client.post("/mcp", json=payload, headers=headers)
                        self.assertEqual(denied.status_code, 401, name)
                    if name == "approve_confirmation":
                        rejected = await client.post("/mcp", json=payload, headers={"Authorization": "Bearer fixture-bearer"})
                        self.assertIn('"isError":true', rejected.text)
                self.assertEqual(seen, [])
                accepted = await client.post(
                    "/mcp", json=call, headers={"Authorization": "Bearer fixture-bearer"},
                )
                self.assertEqual(accepted.status_code, 200)
                self.assertEqual(seen, [{"operation": "list_model_packs"}])
                self.assertIn("packs", accepted.text)

    async def test_modes_share_the_pause_flag_and_unload_policy(self):
        with tempfile.TemporaryDirectory() as folder, \
                patch.object(bridge, "PAUSE_FLAG", Path(folder) / "test.flag"), \
                patch.object(bridge, "_gaming_unload", AsyncMock(return_value="busy")) as unload, \
                patch.object(bridge, "UNLOAD_LOCAL_LLMS", True), \
                patch.object(bridge, "free_local_llms", AsyncMock(return_value=[])) as free:
            for mode in ("gaming", "local-llm", "images"):
                self.assertEqual((await bridge.set_gpu_mode(mode))["gpu_mode"], mode)
                self.assertEqual(bridge.get_gpu_mode()["gpu_mode"], mode)
            self.assertEqual(unload.await_count, 2)
            free.assert_awaited_once()

    async def test_lifecycle_tools_use_authenticated_loopback_channel(self):
        key = b"x" * 32
        seen = []

        async def panel(reader, writer):
            try:
                nonce = b"fixture-nonce---"
                writer.write(nonce)
                await writer.drain()
                request = await reader.readexactly(33)
                action, proof = request[:1], request[1:]
                self.assertEqual(proof, hmac.digest(key, nonce + action, hashlib.sha256))
                seen.append(action)
                writer.write(json.dumps({"comfyui": "stopped" if action == b"T" else "starting"}).encode())
                await writer.drain()
            finally:
                writer.close()
                await writer.wait_closed()

        async with await asyncio.start_server(panel, "127.0.0.1", 0) as server:
            port = server.sockets[0].getsockname()[1]
            with patch.dict(bridge.os.environ, {"RENDER_BRIDGE_APP_CONTROL": f"{port}:{key.hex()}"}), \
                    patch.object(bridge, "comfy_up", AsyncMock(return_value=True)):
                self.assertEqual(await bridge.start_comfyui(), {"comfyui": "running"})
                self.assertEqual(await bridge.stop_comfyui(), {"comfyui": "stopped"})
                self.assertEqual(await bridge.restart_comfyui(), {"comfyui": "starting"})
            self.assertEqual(seen, [b"S", b"T", b"R"])

    async def test_stop_and_restart_refuse_a_background_job_before_contacting_app(self):
        for status in ("running", "queued"):
            with patch.object(bridge, "_jobs", {"fixture": {"status": status}}), \
                    patch.object(bridge, "_app_lifecycle", AsyncMock()) as app:
                for tool in (bridge.stop_comfyui, bridge.restart_comfyui):
                    with self.assertRaisesRegex(bridge.ToolError, "running or queued"):
                        await tool()
                app.assert_not_awaited()

    async def test_readiness_and_inventory_tools_do_not_wake_comfyui(self):
        with patch.object(bridge, "ensure_comfy", AsyncMock()) as wake, \
                patch.object(bridge, "_app_request", AsyncMock(return_value={})) as panel, \
                patch.object(bridge, "NETWORK_ADDRESS", "100.64.1.2"), \
                patch.dict(bridge.os.environ, {"PUBLIC_URLS": "network=https://fixture-secret.invalid"}):
            await bridge.check_prerequisites()
            await bridge.get_network_state()
            await bridge.inspect_comfy_queue()
            await bridge.list_installed_models()
            await bridge.verify_model_pack("Z-Image Turbo")
            wake.assert_not_awaited()
            action, body = panel.await_args_list[1].args
            self.assertEqual(action, b"P")
            self.assertEqual(json.loads(body[2:]), {
                "operation": "get_network_state", "active_address": "100.64.1.2",
                "network_listening": False, "public_urls_overridden": True,
            })

    async def test_queue_prioritizes_restored_active_ids_over_recent_history(self):
        with patch.object(bridge, "_jobs", {
            "fixture": {"status": "recovering", "prompt_ids": ["restored-active"]},
        }), patch.object(bridge, "_recent_prompt_ids", [f"recent-{n}" for n in range(128)]), \
                patch.object(bridge, "_preferences_request", AsyncMock(return_value={})) as app:
            await bridge.inspect_comfy_queue()
            ids = app.await_args.kwargs["bridge_prompt_ids"]
            self.assertEqual(len(ids), 128)
            self.assertEqual(ids[:2], ["restored-active", "recent-127"])

    async def test_authenticated_mcp_dispatch_checks_inflight_requests(self):
        app = bridge.mcp.streamable_http_app(stateless_http=True, host="127.0.0.1")
        release = asyncio.Event()
        waiting = asyncio.Event()

        async def dispatch(scope, receive, send):
            if scope.get("query_string") == b"fixture":
                waiting.set()
                await release.wait()
            await app(scope, receive, send)

        auth = bridge.BearerAuth(dispatch, "fixture-bearer")
        headers = {"Authorization": "Bearer fixture-bearer", "Accept": "application/json, text/event-stream"}
        async with app.router.lifespan_context(app), httpx.AsyncClient(
            transport=httpx.ASGITransport(app=auth), base_url="http://127.0.0.1:8189", headers=headers,
        ) as client:
            waiting_call = asyncio.create_task(client.post("/mcp?fixture", json={
                "jsonrpc": "2.0", "id": 1, "method": "tools/list",
            }))
            try:
                await asyncio.wait_for(waiting.wait(), 2)
                with patch.object(bridge, "_app_lifecycle", AsyncMock(return_value={"comfyui": "stopped"})) as panel:
                    payload = {"jsonrpc": "2.0", "id": 2, "method": "tools/call",
                               "params": {"name": "stop_comfyui", "arguments": {}}}
                    busy = await client.post("/mcp", json=payload)
                    self.assertIn("running or queued work", busy.text)
                    panel.assert_not_awaited()
                    release.set()
                    listing = await waiting_call
                    for name in ("get_gpu_mode", "set_gpu_mode", "start_comfyui", "stop_comfyui", "restart_comfyui"):
                        self.assertIn(name, listing.text)
                    idle = await client.post("/mcp", json=payload)
                    self.assertIn("stopped", idle.text)
                    panel.assert_awaited_once_with(b"T")
            finally:
                release.set()
                await waiting_call

    async def test_missing_and_wrong_bearer_fail_before_dispatch(self):
        app = AsyncMock()
        auth = bridge.BearerAuth(app, "fixture-bearer")
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=auth), base_url="http://test") as client:
            for tool in ("get_gpu_mode", "set_gpu_mode", "start_comfyui", "stop_comfyui", "restart_comfyui"):
                for headers in ({}, {"Authorization": "Bearer wrong"}):
                    response = await client.post("/mcp", headers=headers, json={
                        "jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool},
                    })
                    self.assertEqual(response.status_code, 401)
        app.assert_not_awaited()
