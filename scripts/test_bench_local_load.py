"""Check delivery accounting for the scheduled load runner."""

import json
import os
from pathlib import Path
import subprocess
import unittest
from unittest.mock import patch

from bench_live_matrix import SCENARIOS, workload_set
from bench_local_load import fixture_file, summarize, udp_supports_fixture, validate, workload_clock
from bench_retained_reads import load_workload
from performance.cli_driver import receipt_sequence
from performance.load_schedule import Clock


class WorkloadFormat(unittest.TestCase):
    @unittest.skipIf(os.name == "nt", "The C syntax check uses the Unix compiler flags")
    def test_c_driver_builds_against_public_and_internal_headers(self):
        root = Path(__file__).resolve().parents[1]
        for flags in ([], ["-DPLS_INTERNAL_ABI"]):
            with self.subTest(flags=flags):
                subprocess.run(["cc", "-std=c11", "-pthread", "-Iinclude", "-fsyntax-only",
                                "-Werror=implicit-function-declaration", *flags,
                                "scripts/performance/c_driver.c", "scripts/performance/c_driver_api.c"],
                               cwd=root, check=True)

    def test_checked_in_workloads_validate(self):
        examples = Path(__file__).with_name("performance")
        workloads = sorted(examples.glob("*.json"))
        self.assertTrue(workloads)
        for path in workloads:
            with self.subTest(workload=path.name):
                if path.name == "ci-log-catch-up.json":
                    self.assertEqual(load_workload(path)["depth"], [10_000])
                else:
                    validate(json.loads(path.read_text(encoding="utf-8")))

    def test_matrix_covers_each_binding_in_both_roles(self):
        for scenario in SCENARIOS:
            for suite in ("bindings", "cli"):
                workloads = list(workload_set(suite, scenario))
                for workload in workloads:
                    validate(workload)
                if suite == "bindings":
                    for role in ("writers", "readers"):
                        self.assertEqual({item[role]["language"] for item in workloads},
                                         {"rust", "c", "go", "node", "python"})

    def test_native_and_portable_pairs_measure_the_same_fixture_bytes(self):
        for portable, native, size in (
            ("small-binary", "small-native-bytes", 256),
            ("image", "image-native-bytes", 262_144),
        ):
            self.assertEqual(fixture_file(portable), fixture_file(native))
            self.assertEqual(len(fixture_file(portable)[1]), size)
        self.assertTrue(udp_supports_fixture("small-binary"))
        self.assertFalse(udp_supports_fixture("image"))


class DeliveryAccounting(unittest.TestCase):
    def test_only_all_cli_workloads_share_the_monotonic_clock(self):
        workload = {role: {"language": "cli"} for role in ("writers", "readers")}
        self.assertEqual(workload_clock(workload), "monotonic")
        workload["readers"]["language"] = "rust"
        self.assertEqual(workload_clock(workload), "wall-clock-anchored")

    def test_windows_rust_monotonic_is_explicit_and_requires_two_rust_roles(self):
        workload = {role: {"language": "rust"} for role in ("writers", "readers")}
        with patch("sys.platform", "win32"):
            self.assertEqual(workload_clock(workload), "wall-clock-anchored")
            self.assertEqual(workload_clock(workload, windows_rust_monotonic=True), "windows-qpc")
            workload["readers"]["language"] = "cli"
            with self.assertRaisesRegex(ValueError, "two Rust roles"):
                workload_clock(workload, windows_rust_monotonic=True)

    def test_monotonic_cli_clock_avoids_wall_time(self):
        with (
            patch.dict("os.environ", {"PLASMITE_BENCH_CLOCK": "monotonic"}),
            patch("time.perf_counter_ns", return_value=42),
            patch("time.time_ns", side_effect=AssertionError("wall time")),
        ):
            self.assertEqual(Clock().now(), 42)

    def test_other_workloads_keep_the_existing_wall_time_anchor(self):
        with (
            patch.dict("os.environ", {"PLASMITE_BENCH_CLOCK": "wall-clock-anchored"}),
            patch("time.perf_counter_ns", side_effect=[42, 44]),
            patch("time.time_ns", return_value=100),
        ):
            self.assertEqual(Clock().now(), 102)

    def test_current_cli_receipt_has_a_sequence_and_time(self):
        payload = {"id": 3, "reading": 21}
        receipt = {"seq": 2, "time": "2026-11-30T00:00:00.000000000Z"}
        self.assertEqual(receipt_sequence(receipt, payload, legacy=False), 2)
        with self.assertRaisesRegex(ValueError, "invalid CLI write receipt for ID 3"):
            receipt_sequence({**receipt, "seq": True}, payload, legacy=False)
        with self.assertRaisesRegex(ValueError, "invalid CLI write receipt for ID 3"):
            receipt_sequence({"seq": 2}, payload, legacy=False)

    def test_legacy_cli_receipt_checks_payload(self):
        payload = {"id": 3, "reading": 21}
        receipt = {"seq": 2, "data": payload}
        self.assertEqual(receipt_sequence(receipt, payload, legacy=True), 2)
        with self.assertRaisesRegex(ValueError, "invalid CLI write receipt for ID 3"):
            receipt_sequence({**receipt, "data": {"id": 3}}, payload, legacy=True)

    def test_udp_send_keeps_loss_and_queue_rejections_distinct(self):
        writer = {
            "scheduled": [
                (0, 10, 10, True), (1, 20, 20, True), (2, 30, 30, True),
                (3, 40, 40, True), (4, 50, 50, False),
            ],
            "submitted": [(0, 10, 11), (1, 20, 21), (2, 30, 31), (3, 40, 41)],
        }
        reader = {"verified": [(2, 4, 50), (0, 2, 51), (1, 3, 52), (1, 5, 53)], "error": ""}
        stats = summarize([writer], [reader], 5, 0, 1, warmups=1, datagram_send=True)

        self.assertEqual(stats["submitted_to_cli"], 4)
        self.assertEqual(stats["queue_rejected"], 1)
        self.assertEqual(stats["verified_deliveries"], 3)
        self.assertEqual(stats["missing_submitted_deliveries"], 1)
        self.assertEqual(stats["duplicates"], 1)
        self.assertEqual(stats["reordered"], 2)
        self.assertNotIn("committed", stats)
        self.assertNotIn("committed_per_second", stats)

    def test_reliable_delivery_checks_the_writers_sequence(self):
        writer = {"scheduled": [(0, 10, 10, True)], "written": [(0, 2, 10, 11)]}
        reader = {"verified": [(0, 3, 12)], "error": ""}
        with self.assertRaisesRegex(RuntimeError, "unexpected message"):
            summarize([writer], [reader], 1, 0, 1, warmups=1)


if __name__ == "__main__":
    unittest.main()
