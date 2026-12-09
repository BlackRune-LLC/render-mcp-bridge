"""Check the server options the desktop app saves in server.json."""

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

from mcp.server.transport_security import TransportSecurityMiddleware

import comfy_mcp_server as bridge

ROOT = Path(__file__).resolve().parent
OPTION_VARIABLES = ("MCP_HOST", "MCP_ALLOW_REMOTE", "PUBLIC_URLS", "IDLE_UNLOAD_MIN", "JOB_TIMEOUT_MIN",
                    "QUEUE_WAIT_MAX_MIN", "DOWNLOAD_LINK_DAYS", "UPLOAD_MAX_MB", "MCP_PORT")


class LoadServerOptionsTests(unittest.TestCase):
    def load(self, options):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "server.json"
            if options is not None:
                path.write_text(json.dumps(options), encoding="utf-8")
            return bridge.load_server_options(path)

    def test_a_missing_file_means_defaults(self):
        self.assertEqual(self.load(None), {})

    def test_accepts_valid_options_and_private_addresses(self):
        for address in ("", "192.168.1.20", "10.0.0.5", "172.20.3.4", "100.101.102.103"):
            options = {"idle_unload_min": 0, "upload_max_mb": 512, "network_address": address,
                       "min_free_vram_gb": 3, "min_free_ram_gb": 0, "ram_fallback": False}
            self.assertEqual(self.load(options), options)

    def test_refuses_unknown_out_of_range_and_public_values(self):
        for options in (
            {"mcp_host": "0.0.0.0"},
            {"idle_unload_min": -1},
            {"job_timeout_min": True},
            {"download_link_days": "1"},
            {"upload_max_mb": 10 ** 9},
            {"network_address": "8.8.8.8"},
            {"network_address": "0.0.0.0"},
            {"network_address": "127.0.0.1"},
            {"network_address": "fd00::1"},
            {"network_address": 5},
            {"min_free_vram_gb": 300},
            {"ram_fallback": "yes"},
            {"job_timeout_min": 10 ** 400},
            [],
        ):
            with self.subTest(options=options), self.assertRaises(SystemExit):
                self.load(options)


class TransportSecurityTests(unittest.TestCase):
    def test_accepts_its_own_addresses_and_refuses_others(self):
        with (
            patch.object(bridge, "MCP_HOSTS", ["127.0.0.1", "192.168.1.20"]),
            patch.object(bridge, "PUBLIC_URLS", {"network": "http://192.168.1.20:8189",
                                                 "private": "https://render.example.com"}),
        ):
            middleware = TransportSecurityMiddleware(bridge.transport_security())
        for host in ("127.0.0.1:8189", "localhost:8189", "192.168.1.20:8189", "render.example.com"):
            self.assertTrue(middleware._validate_host(host), host)
        for host in ("192.168.1.21:8189", "attacker.example:8189", None):
            self.assertFalse(middleware._validate_host(host), host)
        self.assertTrue(middleware._validate_origin("http://192.168.1.20:8189"))
        self.assertFalse(middleware._validate_origin("http://attacker.example"))

    def test_keeps_the_sdk_choice_for_a_non_loopback_first_address(self):
        with patch.object(bridge, "MCP_HOSTS", ["0.0.0.0"]):
            self.assertIsNone(bridge.transport_security())


class NetworkAddressTests(unittest.TestCase):
    def test_an_absent_address_is_not_bound_and_its_link_waits(self):
        # 192.0.2.1 is reserved for documentation, so no computer has it.
        urls = {"network": "http://192.0.2.1:8189", "local": "http://127.0.0.1:8189"}
        state = {}
        with (
            patch.object(bridge, "NETWORK_ADDRESS", "192.0.2.1"),
            patch.object(bridge, "_NETWORK_URL", urls["network"]),
            patch.object(bridge, "PUBLIC_URLS", urls),
            patch.object(bridge, "PUBLIC_URL", urls["network"]),
            patch.object(bridge, "_state", state),
        ):
            self.assertIsNone(bridge._bind_network_socket(0))
            self.assertIn("network_error", state)
            bridge._show_network_link(False)
            self.assertEqual(list(urls), ["local"])
            self.assertEqual(bridge.PUBLIC_URL, "http://127.0.0.1:8189")
            bridge._show_network_link(True)
            self.assertEqual(list(urls), ["network", "local"])
            self.assertEqual(bridge.PUBLIC_URL, "http://192.0.2.1:8189")


class StartupTests(unittest.TestCase):
    """Import the server in a fresh process, as each launch does."""

    def settings(self, options, **environment):
        with tempfile.TemporaryDirectory() as directory:
            (Path(directory) / "server.json").write_text(json.dumps(options), encoding="utf-8")
            env = {key: value for key, value in os.environ.items() if key not in OPTION_VARIABLES}
            env.update(RENDER_BRIDGE_DATA_DIR=directory, **environment)
            script = (
                "import json, comfy_mcp_server as b; b.validate_server_settings = lambda: None; "
                "print(json.dumps([b.MCP_HOSTS, b.PUBLIC_URLS, b.IDLE_UNLOAD_S, b.UPLOAD_MAX_BYTES]))"
            )
            result = subprocess.run([sys.executable, "-B", "-c", script], cwd=ROOT, env=env,
                                    capture_output=True, text=True, timeout=120, check=True)
            return json.loads(result.stdout.strip().splitlines()[-1])

    def test_saved_options_apply_and_a_network_address_is_the_default_link(self):
        hosts, urls, idle, upload = self.settings(
            {"network_address": "192.168.1.20", "idle_unload_min": 3, "upload_max_mb": 1})
        self.assertEqual(hosts, ["127.0.0.1", "192.168.1.20"])
        self.assertEqual(list(urls.items()), [("network", "http://192.168.1.20:8189"),
                                              ("local", "http://127.0.0.1:8189")])
        self.assertEqual(idle, 180)
        self.assertEqual(upload, 1024 * 1024)

    def test_environment_variables_win_over_the_file(self):
        hosts, urls, idle, _ = self.settings(
            {"network_address": "192.168.1.20", "idle_unload_min": 3},
            MCP_HOST="127.0.0.1", IDLE_UNLOAD_MIN="7")
        self.assertEqual(hosts, ["127.0.0.1"])
        self.assertEqual(list(urls), ["local"])
        self.assertEqual(idle, 420)


if __name__ == "__main__":
    unittest.main()
