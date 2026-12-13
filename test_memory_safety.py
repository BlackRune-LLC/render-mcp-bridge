"""Check the memory safety net, the out-of-memory retry, and the fallback to system RAM."""

import json
import subprocess
import sys
import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import AsyncMock, patch

import httpx

import comfy_mcp_server as bridge

GB = 2**30


class IdleMemoryTests(unittest.TestCase):
    def test_pillow_loads_when_image_processing_starts(self):
        result = subprocess.run(
            [sys.executable, "-B", "-c", """
import sys
import comfy_mcp_server as bridge

assert 'PIL.Image' not in sys.modules
from base64 import b64decode
image = b64decode('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+jPioAAAAASUVORK5CYII=')
result = bridge._load_rgb(image, 'fixture image')
assert (result.size, result.mode) == ((1, 1), 'RGBA')
assert 'PIL.Image' in sys.modules
"""], capture_output=True, text=True, timeout=30,
        )
        self.assertEqual(result.returncode, 0, result.stderr)


def stats(vram_free_gb, ram_free_gb=32, vram_total_gb=24):
    return {"vram_free": int(vram_free_gb * GB), "vram_total": int(vram_total_gb * GB),
            "ram_free": int(ram_free_gb * GB)}


class MakeRoomTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.patches = [
            patch.object(bridge, "MIN_FREE_VRAM_BYTES", 2 * GB),
            patch.object(bridge, "MIN_FREE_RAM_BYTES", 8 * GB),
            patch.object(bridge, "RAM_FALLBACK", True),
            patch.object(bridge, "_state", {}),
            patch.object(bridge, "log"),
            patch.object(bridge.asyncio, "sleep", AsyncMock()),
            patch.object(bridge, "_queue_busy", AsyncMock(return_value=False)),
            patch.object(bridge, "comfy_memory_mode", AsyncMock(return_value="normal (automatic)")),
        ]
        for item in self.patches:
            item.start()
        self.free = AsyncMock()
        self.patches.append(patch.object(bridge, "free_memory", self.free))
        self.patches[-1].start()

    def tearDown(self):
        for item in reversed(self.patches):
            item.stop()

    def readings(self, *values):
        return patch.object(bridge, "memory_stats", AsyncMock(side_effect=list(values)))

    async def test_enough_vram_frees_nothing(self):
        with self.readings(stats(20)):
            self.assertIsNone(await bridge.make_room())
        self.free.assert_not_awaited()

    async def test_low_vram_frees_local_llms_only_and_goes_ahead_when_it_recovers(self):
        with self.readings(stats(1), stats(1), stats(18)):
            self.assertIsNone(await bridge.make_room())
        self.free.assert_awaited_once_with("low VRAM before a job", comfy=False)

    async def test_a_busy_comfyui_queue_is_left_alone(self):
        with patch.object(bridge, "_queue_busy", AsyncMock(return_value=True)), self.readings(stats(0.5)):
            self.assertIsNone(await bridge.make_room())
        self.free.assert_not_awaited()

    async def test_gpu_only_comfyui_cannot_fall_back_to_ram(self):
        with patch.object(bridge, "comfy_memory_mode", AsyncMock(return_value="gpu-only")), \
                self.readings(*[stats(1)] * 6), self.assertRaises(bridge.ToolError) as caught:
            await bridge.make_room()
        self.assertIn("--gpu-only", str(caught.exception))

    async def test_still_short_falls_back_to_system_ram_with_a_note(self):
        with self.readings(*[stats(1)] * 6):
            note = await bridge.make_room()
        self.assertIn("system RAM", note)
        self.assertIn("may offload", note)

    async def test_still_short_with_little_ram_is_refused(self):
        with self.readings(*[stats(1, ram_free_gb=3)] * 6), self.assertRaises(bridge.ToolError) as caught:
            await bridge.make_room()
        self.assertIn("Nothing was queued", str(caught.exception))
        self.assertIn("System RAM is also low", str(caught.exception))

    async def test_without_ram_fallback_a_short_gpu_is_refused(self):
        with patch.object(bridge, "RAM_FALLBACK", False), self.readings(*[stats(1)] * 6), \
                self.assertRaises(bridge.ToolError):
            await bridge.make_room()

    async def test_a_floor_of_zero_or_no_gpu_turns_it_off(self):
        with patch.object(bridge, "MIN_FREE_VRAM_BYTES", 0):
            self.assertIsNone(await bridge.make_room())
        with self.readings(None):
            self.assertIsNone(await bridge.make_room())
        self.free.assert_not_awaited()


class MemoryStatsTests(unittest.IsolatedAsyncioTestCase):
    async def test_advisory_stats_ignore_a_non_list_device_payload(self):
        response = unittest.mock.Mock()
        response.json.return_value = {"system": {"ram_free": 40 * GB}, "devices": {}}
        with patch.object(bridge._http, "get", AsyncMock(return_value=response)):
            self.assertIsNone(await bridge.memory_stats(reclaim_cached=False))

    async def test_comfyuis_own_cached_models_count_as_available(self):
        response = unittest.mock.Mock()
        response.json.return_value = {
            "system": {"ram_free": 40 * GB},
            "devices": [{"type": "cuda", "vram_total": 24 * GB, "vram_free": 1 * GB,
                         "torch_vram_total": 20 * GB, "torch_vram_free": 0}]}
        with patch.object(bridge._http, "get", AsyncMock(return_value=response)):
            result = await bridge.memory_stats()
        # 1 GB free on the device plus 20 GB ComfyUI holds: other programs use only 3 GB.
        self.assertEqual(result, {"vram_free": 21 * GB, "vram_total": 24 * GB, "ram_free": 40 * GB})

    async def test_a_cpu_only_comfyui_has_no_gpu_to_check(self):
        response = unittest.mock.Mock()
        response.json.return_value = {"system": {}, "devices": [{"type": "cpu", "vram_total": 0}]}
        with patch.object(bridge._http, "get", AsyncMock(return_value=response)):
            self.assertIsNone(await bridge.memory_stats())


class OutOfMemoryTests(unittest.IsolatedAsyncioTestCase):
    def test_recognizes_out_of_memory_errors(self):
        self.assertTrue(bridge._is_out_of_memory({"exception_message": "CUDA out of memory. Tried to allocate 2 GiB"}))
        self.assertTrue(bridge._is_out_of_memory({"exception_type": "torch.OutOfMemoryError"}))
        self.assertTrue(bridge._is_out_of_memory("Allocation on device 0 would exceed allowed memory"))
        self.assertFalse(bridge._is_out_of_memory({"exception_message": "Value not in list: ckpt_name"}))

    async def test_retries_once_after_freeing_memory(self):
        attempts = AsyncMock(side_effect=[bridge._OutOfMemory("ComfyUI execution error: out of memory"),
                                          ("prompt", {"outputs": {}}, 1.0)])
        free = AsyncMock()
        with patch.object(bridge, "_queue_and_wait", attempts), patch.object(bridge, "free_memory", free), \
                patch.object(bridge, "ensure_comfy", AsyncMock()), patch.object(bridge, "mark_activity"), \
                patch.object(bridge, "log"), patch.object(bridge.asyncio, "sleep", AsyncMock()), \
                patch.object(bridge, "MIN_FREE_VRAM_BYTES", 2 * GB):
            self.assertEqual((await bridge.queue_and_wait({}))[0], "prompt")
        self.assertEqual(attempts.await_count, 2)
        free.assert_awaited_once()

    async def test_a_second_out_of_memory_is_reported(self):
        attempts = AsyncMock(side_effect=bridge._OutOfMemory("out of memory"))
        with patch.object(bridge, "_queue_and_wait", attempts), patch.object(bridge, "free_memory", AsyncMock()), \
                patch.object(bridge, "ensure_comfy", AsyncMock()), patch.object(bridge, "mark_activity"), \
                patch.object(bridge, "log"), patch.object(bridge.asyncio, "sleep", AsyncMock()), \
                patch.object(bridge, "MIN_FREE_VRAM_BYTES", 2 * GB), self.assertRaises(bridge._OutOfMemory):
            await bridge.queue_and_wait({})
        self.assertEqual(attempts.await_count, 2)


class SpillEstimateTests(unittest.IsolatedAsyncioTestCase):
    def setUp(self):
        self.graph = {"1": {"class_type": "UNETLoader", "inputs": {"unet_name": "model.safetensors"}}}
        self.enterContext(patch.object(bridge, "MIN_FREE_VRAM_BYTES", 2 * GB))
        self.enterContext(patch.object(bridge, "MIN_FREE_RAM_BYTES", 8 * GB))
        self.enterContext(patch.object(bridge, "RAM_FALLBACK", True))
        self.size = self.enterContext(patch.object(bridge, "_model_file_bytes", AsyncMock(return_value=14 * GB)))
        self.readings = self.enterContext(patch.object(bridge, "memory_stats", AsyncMock(return_value=stats(12, 15))))
        self.mode = self.enterContext(patch.object(bridge, "comfy_memory_mode", AsyncMock(return_value="normal (automatic)")))

    async def test_counts_only_ram_above_the_reserve_and_honors_engine_vram_reserve(self):
        self.mode.return_value = "lowvram, 3 GB reserved"
        result = await bridge.estimate_memory_spill(self.graph)
        self.assertEqual(result["status"], "spill_expected")
        self.assertEqual(result["gpu_budget_bytes"], 9 * GB)
        self.assertEqual(result["ram_budget_bytes"], 7 * GB)
        self.assertEqual(result["estimated_spill_bytes"], 5 * GB)
        self.readings.assert_awaited_once_with(reclaim_cached=False)

    async def test_negative_engine_vram_reserve_keeps_the_bridge_floor(self):
        self.mode.return_value = "lowvram, -1e300 GB reserved"
        result = await bridge.estimate_memory_spill(self.graph)
        self.assertEqual(result["status"], "spill_expected")
        self.assertEqual(result["gpu_budget_bytes"], 10 * GB)

    async def test_reports_when_model_fits_the_gpu_estimate(self):
        self.size.return_value = 10 * GB
        result = await bridge.estimate_memory_spill(self.graph)
        self.assertEqual(result["status"], "within_gpu_budget")
        self.assertEqual(result["estimated_spill_bytes"], 0)

    async def test_warns_when_even_the_combined_budget_is_short(self):
        self.size.return_value = 18 * GB
        result = await bridge.estimate_memory_spill(self.graph)
        self.assertEqual(result["status"], "over_budget")
        self.assertIn("8.0 GiB", result["warning"])

    async def test_does_not_count_ram_for_disabled_fallback_or_gpu_only(self):
        for mode in ("gpu-only", "highvram", None):
            self.mode.return_value = mode
            result = await bridge.estimate_memory_spill(self.graph)
            self.assertEqual(result["ram_budget_bytes"], 0)
            self.assertEqual(result["status"], "over_budget")
        self.mode.return_value = "lowvram"
        with patch.object(bridge, "RAM_FALLBACK", False):
            result = await bridge.estimate_memory_spill(self.graph)
        self.assertEqual(result["ram_budget_bytes"], 0)

    async def test_missing_sizes_or_unsupported_device_do_not_invent_a_fit(self):
        self.size.return_value = None
        self.assertEqual((await bridge.estimate_memory_spill(self.graph))["status"], "unavailable")
        self.size.return_value = 14 * GB
        self.readings.return_value = None
        self.assertEqual((await bridge.estimate_memory_spill(self.graph))["status"], "unavailable")

    async def test_oversized_estimate_remains_advisory_at_the_prompt_boundary(self):
        self.size.return_value = 18 * GB
        state = {"last_activity": time.time(), "models_loaded": False, "last_unload": 0, "last_unload_reason": None}
        req = httpx.Request("POST", "http://127.0.0.1/prompt")
        post = AsyncMock(return_value=httpx.Response(200, request=req, json={"prompt_id": "fixture"}))

        async def history(*args, **kwargs):
            queue = httpx.Response(200, json={"queue_running": [[0, "fixture"]], "queue_pending": []})
            with (patch.object(bridge, "comfy_up", AsyncMock(return_value=True)),
                  patch.object(bridge, "gpu_info", AsyncMock(return_value={})),
                  patch.object(bridge._http, "get", AsyncMock(return_value=queue))):
                running = json.loads(await bridge.server_status())["memory_safety"]["running_estimates"]
                self.assertEqual([estimate["status"] for estimate in running], ["over_budget"])
            return httpx.Response(200, json={"fixture": {}})

        scratch = Path(self.enterContext(tempfile.TemporaryDirectory()))
        with (patch.object(bridge, "make_room", AsyncMock()), patch.object(bridge, "_state", state),
              patch.object(bridge, "_active_memory_estimates", {}),
              patch.object(bridge, "_recent_prompt_ids", []), patch.object(bridge, "PAUSE_FLAG", scratch / "pause.flag"),
              patch.object(bridge, "UNLOAD_LOCAL_LLMS", False), patch.object(bridge._http, "post", post),
              patch.object(bridge._http, "get", history), patch.object(bridge, "_prompt_state", AsyncMock(return_value="running"))):
            self.assertEqual((await bridge._queue_and_wait(self.graph, 60))[0], "fixture")
            self.assertEqual(bridge._active_memory_estimates, {})
        post.assert_awaited_once()
        self.assertEqual(state["last_memory_estimate"]["status"], "over_budget")


class ModelSizeTests(unittest.IsolatedAsyncioTestCase):
    async def test_stats_registered_subfolder_files_without_reading_weights(self):
        with tempfile.TemporaryDirectory() as temp:
            folder = Path(temp)
            (folder / "nested").mkdir()
            (folder / "nested" / "fixture.safetensors").write_bytes(b"test")
            response = httpx.Response(200, request=httpx.Request("GET", "http://127.0.0.1/internal/folder_paths"),
                                      json={"diffusion_models": [temp]})
            get = AsyncMock(return_value=response)
            with patch.object(bridge._http, "get", get):
                refs = {("diffusion_models", "nested/fixture.safetensors")}
                self.assertEqual(await bridge._model_file_bytes(refs), 4)
                self.assertIsNone(await bridge._model_file_bytes({("diffusion_models", "../fixture.safetensors")}))
            get.assert_awaited_with("/internal/folder_paths", timeout=2)


class ComfyMemoryModeTests(unittest.IsolatedAsyncioTestCase):
    async def mode(self, argv):
        response = unittest.mock.Mock()
        response.json.return_value = {"system": {"argv": argv}}
        with patch.object(bridge._http, "get", AsyncMock(return_value=response)):
            return await bridge.comfy_memory_mode()

    async def test_reads_the_launch_flags(self):
        self.assertEqual(await self.mode(["main.py", "--port", "8188"]), "normal (automatic)")
        self.assertEqual(await self.mode(["main.py", "--lowvram"]), "lowvram")
        self.assertEqual(await self.mode(["main.py", "--reserve-vram", "4"]), "normal (automatic), 4 GB reserved")


if __name__ == "__main__":
    unittest.main()
