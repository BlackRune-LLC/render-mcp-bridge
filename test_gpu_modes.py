"""Check the GPU modes and the local LLM unload before image jobs."""

import functools
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import httpx

import comfy_mcp_server as bridge


class GpuModeTests(unittest.TestCase):
    def test_switches_between_images_local_llm_and_gaming(self):
        with tempfile.TemporaryDirectory() as directory, \
                patch.object(bridge, "PAUSE_FLAG", Path(directory) / "gaming_mode.flag"):
            self.assertEqual(bridge.gpu_mode(), "images")
            bridge.set_gaming_mode(True, "local-llm")
            self.assertEqual(bridge.gpu_mode(), "local-llm")
            self.assertEqual(bridge.paused_message(), bridge.LOCAL_LLM_MSG)
            self.assertIsNotNone(bridge.paused_since())
            bridge.set_gaming_mode(True, "gaming")
            self.assertEqual(bridge.gpu_mode(), "gaming")
            self.assertEqual(bridge.paused_message(), bridge.PAUSED_MSG)
            bridge.set_gaming_mode(False)
            self.assertEqual(bridge.gpu_mode(), "images")
            self.assertIsNone(bridge.paused_since())

    def test_an_old_flag_without_a_mode_line_is_gaming_mode(self):
        with tempfile.TemporaryDirectory() as directory:
            flag = Path(directory) / "gaming_mode.flag"
            flag.write_text("2026-12-08T10:00:00Z\n", encoding="utf-8")
            with patch.object(bridge, "PAUSE_FLAG", flag):
                self.assertEqual(bridge.gpu_mode(), "gaming")


class FreeLocalLlmsTests(unittest.IsolatedAsyncioTestCase):
    async def run_with(self, handler):
        requests = []

        def record(request):
            requests.append((request.method, str(request.url), request.content))
            return handler(request)

        client = functools.partial(httpx.AsyncClient, transport=httpx.MockTransport(record))
        with patch.object(bridge.httpx, "AsyncClient", client), patch.object(bridge, "log"):
            return await bridge.free_local_llms(), requests

    async def test_unloads_what_ollama_and_lm_studio_have_loaded(self):
        def handler(request):
            path = request.url.path
            if path == "/api/ps":
                return httpx.Response(200, json={"models": [{"name": "qwen3:8b", "model": "qwen3:8b"}]})
            if path == "/api/generate":
                return httpx.Response(200, json={"done": True, "done_reason": "unload"})
            if path == "/api/v1/models":
                return httpx.Response(200, json={"models": [
                    {"key": "a", "loaded_instances": [{"id": "gpt-oss-20b"}]},
                    {"key": "b", "loaded_instances": []}]})
            if path == "/api/v1/models/unload":
                return httpx.Response(200, json={"instance_id": "gpt-oss-20b"})
            return httpx.Response(404)

        unloaded, requests = await self.run_with(handler)
        self.assertEqual(unloaded, ["Ollama qwen3:8b", "LM Studio gpt-oss-20b"])
        posts = {url: json.loads(body) for method, url, body in requests if method == "POST"}
        self.assertEqual(posts["http://127.0.0.1:11434/api/generate"], {"model": "qwen3:8b", "keep_alive": 0})
        self.assertEqual(posts["http://127.0.0.1:1234/api/v1/models/unload"], {"instance_id": "gpt-oss-20b"})
        self.assertTrue(all(url.startswith("http://127.0.0.1:") for _, url, _ in requests))

    async def test_servers_that_are_off_or_refuse_are_skipped(self):
        def handler(request):
            if request.url.port == 11434:
                raise httpx.ConnectError("refused", request=request)
            return httpx.Response(401, json={"error": "token required"})

        unloaded, requests = await self.run_with(handler)
        self.assertEqual(unloaded, [])
        self.assertFalse(any(method == "POST" for method, _, _ in requests))


if __name__ == "__main__":
    unittest.main()
