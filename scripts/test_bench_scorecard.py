"""Check the release scorecard's inputs and published numbers."""

from contextlib import redirect_stderr
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from bench_local_load import validate
from bench_plain_loop import FIXTURES, LARGE_TEXT_BYTES
from bench_scorecard import LIVE, change, display, invoke, live_workload, parse_args, row, summarize, table
from performance.scorecard_calls import runner_samples
from performance.scorecard_scenarios import fixtures
from performance.scorecard_tag_wait import check_message, envelope


class ScorecardTests(unittest.TestCase):
    required = ["--baseline", "v1.3.0", "old", "--candidate", "v2.0.0", "new",
                "--host", "Mac on APFS", "--output", "results"]

    def test_arguments(self):
        args = parse_args([*self.required, "--scenario", "capacity", "--rounds", "2"])
        self.assertEqual(args.baseline, ["v1.3.0", "old"])
        self.assertEqual(args.scenario, ["capacity"])
        self.assertEqual(args.rounds, 2)
        for invalid in (["--rounds", "0"], ["--scenario", "unknown"],
                        ["--unavailable", "unknown", "go", "reason"],
                        ["--lan-ssh", "peer"], ["--lan-bind", "127.0.0.1", "--lan-ssh", "peer"]):
            with self.subTest(invalid=invalid), redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                parse_args([*self.required, *invalid])

    def test_spread_and_delta(self):
        rows = summarize(
            row("local delivery", "ms", build, value)
            for build, values in {"baseline": [3, 5, 7], "candidate": [1, 2, 3]}.items()
            for value in values
        )
        self.assertEqual(rows[0]["builds"]["baseline"], {"median": 5, "min": 3, "max": 7, "n": 3})
        self.assertIn("2.5× faster", table(rows))
        self.assertEqual(change({"median": 0}, {"median": 5}, "ms"), "Rose from zero")
        self.assertEqual(change({"median": 100}, {"median": 53}, "messages/s"), "47% slower")
        self.assertEqual(change({"median": 0.1}, {"median": 0}, "% of one core per reader"),
                         "Candidate median zero")
        self.assertEqual(change({"median": 50}, {"median": 100}, "s"), "100% longer")
        self.assertEqual(change({"median": 50}, {"median": 0.5}, "ms"), "100× faster")
        self.assertEqual(change({"median": 59_850}, {"median": 126_700}, "messages/s"), "2.1× faster")
        self.assertEqual(change({"median": 1_826}, {"median": 3_173}, "messages retained"), "1.74× as many")
        self.assertEqual(display({"median": 12458, "min": 1.2, "max": 13500, "n": 3}),
                         "12,458 [1.2–13,500], n=3")
        self.assertEqual(display({"median": 0.1276, "min": 0.1228, "max": 0.1316, "n": 3}),
                         "0.13 [0.12–0.13], n=3")

    def test_unavailable_does_not_become_zero(self):
        rows = summarize([row("rate", "messages/s", "baseline", reason="No released native addon"),
                          row("rate", "messages/s", "candidate", 100)])
        markdown = table(rows)
        self.assertIn("No released native addon", markdown)
        self.assertIn("—", markdown)

    def test_unavailable_runner_keeps_its_cold_and_warm_rows(self):
        build = SimpleNamespace(label="baseline", version="plasmite 1.3.0")
        unavailable = {("baseline", "uvx"): "No wheel", ("baseline", "npx"): "No CLI"}
        rows = runner_samples(build, None, None, unavailable)
        self.assertEqual([(result["metric"], result["reason"]) for result in rows], [
            ("uvx cold start", "No wheel"), ("uvx warm start", "No wheel"),
            ("npx cold start", "No CLI"), ("npx warm start", "No CLI"),
        ])

    def test_capacity_fixture(self):
        cases = fixtures()
        self.assertTrue(cases["192 KiB PNG"][1].startswith(b"\x89PNG"))
        self.assertTrue(275 <= len(cases["agent handoff"][1]) <= 325)

    def test_tag_workload_checks_order_and_full_payload(self):
        first = envelope(10, False)
        first["seq"] = 11
        check_message(first, 10, 11, False)
        first["meta"]["tags"] = reversed(first["meta"]["tags"])
        with self.assertRaises(ValueError):
            check_message(first, 10, 11, False)
        self.assertEqual(len(FIXTURES["text256k"][0].encode()), LARGE_TEXT_BYTES)
        self.assertEqual(FIXTURES["tag2"][1], ("handoff", "from:tests"))

    def test_live_workloads_use_a_valid_quiet_rate(self):
        for name in LIVE:
            for smoke in (False, True):
                with self.subTest(name=name, smoke=smoke):
                    validate(live_workload(name, smoke))
        self.assertEqual(live_workload("latency", False)["rates"], [5])

    def test_workload_uses_the_results_filesystem_for_its_pools(self):
        with TemporaryDirectory() as directory, patch("bench_scorecard.subprocess.run") as run:
            invoke(Path(directory), "logs", "bench_retained_reads.py")
        self.assertEqual(run.call_args.args[0][-2:], ["--temp-dir", directory])


if __name__ == "__main__":
    unittest.main()
