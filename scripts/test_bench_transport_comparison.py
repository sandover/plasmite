#!/usr/bin/env python3
"""Check benchmark requests and grant cleanup without opening a socket."""

from contextlib import ExitStack
import argparse
import http.client
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch

from bench_access_comparison import HttpPool, McpPool, main as run_access, phase
from bench_transport_comparison import HttpsMcp, PROTOCOL_VERSION, append_batch, mcp_fetch_one, run


class BenchmarkFetchTests(unittest.TestCase):
    def test_access_runner_reads_back_http_and_mcp_receipts(self):
        item = {"sample": 1}
        http = HttpPool("http://localhost", "events", None, None)
        self.addCleanup(http.close)
        http.request = Mock(side_effect=[
            (b'{"seq":42,"time":"2026-01-01T00:00:00Z"}', {}),
            (b'{"seq":42,"data":{"sample":1}}', {}),
        ])
        client = Mock()
        client.tool.side_effect = [{"seq": 42, "time": "2026-01-01T00:00:00Z"},
                                   {"messages": [{"seq": 42, "data": item}]}]
        for pool in (http, McpPool(client, "events")):
            _, _, sequences = phase(pool, "append", [item])
            self.assertEqual(sequences, [42])
            phase(pool, "read", [item], sequences)

    def test_feed_uses_receipt_sequences(self):
        client = Mock()
        client.tool.return_value = {"seq": 42, "time": "2026-01-01T00:00:00Z"}
        result = append_batch("https_mcp", [{"x": "y"}], None, client, "events")
        self.assertEqual(result["sequences"], [42])

    def test_fetch_uses_an_inclusive_start_and_a_single_message_batch(self):
        message = {"seq": 42, "data": {"sample": 1}}
        client = Mock()
        client.tool.return_value = {"messages": [message], "next_seq": 43, "ended": "limit"}

        self.assertEqual(mcp_fetch_one(client, "events", 42), message)
        client.tool.assert_called_once_with("plasmite_fetch", {"pool": "events", "since": 42, "count": 1})


class GrantCleanupTests(unittest.TestCase):
    def setUp(self):
        self.patches = ExitStack()
        self.addCleanup(self.patches.close)
        self.connection = Mock()
        self.patches.enter_context(patch("http.client.HTTPSConnection", return_value=self.connection))
        self.authorize = self.patches.enter_context(patch.object(
            HttpsMcp, "authorize", return_value=("test-client", "https://example.invalid/mcp", "test-grant")))
        self.discover = self.patches.enter_context(patch.object(
            HttpsMcp, "call", return_value={"supportedVersions": [PROTOCOL_VERSION]}))
        self.revoke = self.patches.enter_context(patch.object(
            HttpsMcp, "request_form", return_value=(200, {}, None)))

    def connect(self):
        return HttpsMcp("https://example.invalid/mcp", "test-key", "https://example.invalid/client.json", None)

    def assert_revoked(self):
        self.revoke.assert_called_once_with(
            "/oauth/revoke", {"client_id": "test-client", "token": "test-grant"})
        self.connection.close.assert_called_once()

    def test_authorization_failure_closes_connection_without_revocation(self):
        self.authorize.side_effect = RuntimeError("authorization failed")
        with self.assertRaisesRegex(RuntimeError, "authorization failed"):
            self.connect()
        self.revoke.assert_not_called()
        self.connection.close.assert_called_once()

    def test_discovery_failure_revokes_grant(self):
        self.discover.side_effect = RuntimeError("discovery failed")
        with self.assertRaisesRegex(RuntimeError, "discovery failed"):
            self.connect()
        self.assert_revoked()

    def test_protocol_mismatch_revokes_grant(self):
        self.discover.return_value = {"supportedVersions": ["unexpected"]}
        with self.assertRaisesRegex(RuntimeError, "did not advertise"):
            self.connect()
        self.assert_revoked()

    def test_initial_call_uses_modern_discovery(self):
        client = self.connect()
        self.discover.assert_called_once_with("server/discover", {})
        self.authorize.assert_called_once_with("test-key", "https://example.invalid/client.json")
        client.close()

    def test_interrupted_setup_revokes_grant(self):
        self.discover.side_effect = KeyboardInterrupt()
        with self.assertRaises(KeyboardInterrupt):
            self.connect()
        self.assert_revoked()

    def test_failed_revocation_is_reported_and_connection_closed(self):
        client = self.connect()
        self.revoke.return_value = (500, {}, None)
        with self.assertRaisesRegex(RuntimeError, "revocation failed with HTTP 500"):
            client.close()
        self.assert_revoked()

    def test_revocation_transport_failure_is_reported_and_connection_closed(self):
        client = self.connect()
        self.revoke.side_effect = http.client.RemoteDisconnected("connection lost")
        with self.assertRaises(http.client.RemoteDisconnected):
            client.close()
        self.assert_revoked()

    def test_successful_cleanup_does_not_revoke_twice(self):
        client = self.connect()
        self.connection.close.assert_not_called()
        self.revoke.assert_not_called()
        client.close()
        client.close()
        self.revoke.assert_called_once()
        self.assertEqual(self.connection.close.call_count, 2)


class RunnerCleanupTests(unittest.TestCase):
    def setUp(self):
        self.patches = ExitStack()
        self.addCleanup(self.patches.close)
        directory = self.patches.enter_context(tempfile.TemporaryDirectory())
        key_file = Path(directory) / "test-key"
        key_file.write_text("test-key", encoding="utf-8")
        key_file.chmod(0o600)
        self.args = argparse.Namespace(access_key_file=str(key_file), server="https://example.invalid",
                                       pool="test", mcp_url="https://example.invalid/mcp",
                                       mcp_client_id="https://example.invalid/client.json", ca_file=None)
        self.native = Mock()
        self.native.poll.return_value = None
        self.direct = Mock()
        self.direct.server_info = {}
        self.direct.tool.side_effect = RuntimeError("injected benchmark failure")
        self.commands = self.patches.enter_context(patch("subprocess.run"))
        self.launch = self.patches.enter_context(patch("subprocess.Popen", return_value=self.native))
        self.patches.enter_context(patch("bench_transport_comparison.native_request",
                                        return_value={"result": {"file_size": 2_097_152}}))
        self.patches.enter_context(patch("bench_transport_comparison.HttpsMcp", return_value=self.direct))
        self.patches.enter_context(patch("bench_transport_comparison.command_output", return_value="test"))

    def assert_store_removed(self):
        env = self.launch.call_args.kwargs["env"]
        self.assertEqual(env["HOME"], env["APPDATA"])
        self.assertEqual(env["HOME"], env["XDG_CONFIG_HOME"])
        self.assertFalse(Path(env["HOME"]).exists())
        self.assertFalse(any("disconnect" in call.args[0] for call in self.commands.call_args_list))

    def test_access_runner_passes_client_metadata_and_ca_separately(self):
        directory = str(Path(self.args.access_key_file).parent)
        command = ["bench_access_comparison.py", "--root", directory, "--pool-dir", directory,
                   "--pool", self.args.pool, "--server", self.args.server,
                   "--local-server", "http://localhost", "--access-key-file", self.args.access_key_file,
                   "--ca-file", "test-ca.pem", "--mcp-client-id", self.args.mcp_client_id,
                   "--output", "unused.json", "--lanes", "direct_https_mcp"]
        with patch("sys.argv", command), patch.dict("os.environ"), patch("bench_python_loader.use_sdk_library"), \
                patch("bench_access_comparison.HttpsMcp", autospec=True, return_value=self.direct) as connect:
            with self.assertRaisesRegex(RuntimeError, "injected benchmark failure"):
                run_access()
        connect.assert_called_once_with(self.args.mcp_url, "test-key", client_id=self.args.mcp_client_id,
                                        ca_file="test-ca.pem")
        self.direct.close.assert_called_once()

    def test_failed_revocation_does_not_skip_worker_and_saved_connection_cleanup(self):
        self.direct.close.side_effect = RuntimeError("revocation failed")
        with self.assertRaisesRegex(RuntimeError, "cleanup failed: HTTPS MCP: revocation failed"):
            run(self.args)
        self.direct.close.assert_called_once()
        self.native.stdin.close.assert_called_once()
        self.native.wait.assert_called_once_with(timeout=5)
        self.assert_store_removed()

    def test_native_timeout_kills_worker_and_removes_store(self):
        self.native.wait.side_effect = [subprocess.TimeoutExpired("test-worker", 5), None]
        with self.assertRaisesRegex(RuntimeError, "cleanup failed: native worker"):
            run(self.args)
        self.direct.close.assert_called_once()
        self.native.kill.assert_called_once()
        self.assertEqual(self.native.wait.call_count, 2)
        self.assert_store_removed()


if __name__ == "__main__":
    unittest.main()
