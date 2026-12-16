"""Check the release scorecard's inputs and published numbers."""

from contextlib import redirect_stderr
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
import unittest
from types import SimpleNamespace
from unittest.mock import patch

from bench_local_load import validate
from bench_retained_reads import file_hash
from bench_plain_loop import FIXTURES, LARGE_TEXT_BYTES
from bench_scorecard import LIVE, SCENARIOS, pool_scenario, change, comparison, display, invoke, live_workload, parse_args, row, summarize, table, unsettled, watchers
from performance.scorecard_calls import runner_samples
from performance.scorecard_scenarios import capacity_trials, fixtures, wrap_trials
from performance.scorecard_tag_wait import check_message, envelope


class ScorecardTests(unittest.TestCase):
    required = ["--baseline", "v1.3.0", "old", "--candidate", "v2.0.0", "new",
                "--host", "Mac on APFS", "--output", "results"]

    def test_combined_capacity_trials_preserve_every_fixture(self):
        build = SimpleNamespace(name="candidate", drivers={"rust": SimpleNamespace(command=[])})
        bounds = {}

        def worker(*args, **kwargs):
            bounds.update(oldest=2, newest=int(args[0][-1]))

        with TemporaryDirectory() as directory, \
                patch("performance.scorecard_scenarios.load.create", side_effect=lambda _, p, size: p.touch()), \
                patch("performance.scorecard_scenarios.subprocess.run", side_effect=worker), \
                patch("performance.scorecard_scenarios.cli_json", return_value={"bounds": bounds}):
            output = Path(directory)
            trials = list(capacity_trials([build], output, True))
            trials.extend(capacity_trials([build], output, True, large_text=FIXTURES["text256k"][0]))
            self.assertEqual(len({trial["fixture"] for trial in trials}), len(fixtures()) + 1)
            for trial in trials:
                self.assertEqual(file_hash(output / trial["fixture"]), trial["sha256"])

    def test_wrap_alternates_sizes_and_builds(self):
        self.assertIn("wrap", SCENARIOS)
        builds = [SimpleNamespace(name=name) for name in ("baseline", "candidate")]
        with patch("performance.scorecard_scenarios.bulk_trial", return_value={}) as trial:
            rows = list(wrap_trials(builds, 2, False, Path(".")))
        self.assertEqual([(r["build"], r["pool_bytes"] >> 20) for r in rows], [
            ("baseline", 1), ("baseline", 64), ("candidate", 1), ("candidate", 64),
            ("candidate", 64), ("candidate", 1), ("baseline", 64), ("baseline", 1),
        ])
        self.assertEqual([call.args[3] for call in trial.call_args_list], [100_000] * 8)

    def test_wrap_excludes_incomplete_deliveries_from_rates(self):
        samples = [
            dict(build="candidate", pool_bytes=1 << 20, missed=2, reason="RetentionGap"),
            dict(build="candidate", pool_bytes=64 << 20, missed=0, verified=100,
                 elapsed_ns=1_000_000, reader_cpu_ns=200_000, writer_cpu_ns=300_000),
        ]
        args = SimpleNamespace(rounds=1, smoke=False, unavailable=[])
        with TemporaryDirectory() as directory, patch("bench_scorecard.wrap_trials", return_value=samples):
            rows = list(pool_scenario(Path(directory), [], args, "wrap"))
        self.assertEqual([r[3] for r in rows], [2, None, None, 0, 100_000, 5])
        self.assertEqual(rows[1][4], "RetentionGap")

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
        self.assertIn("Unsettled", table(rows))
        self.assertEqual(change({"median": 5}, {"median": 2}, "ms"), "2.5× faster")
        self.assertEqual(change({"median": 0}, {"median": 5}, "ms"), "Rose from zero")
        self.assertEqual(change({"median": 100}, {"median": 53}, "messages/s"), "47% slower")
        self.assertEqual(change({"median": 0.1}, {"median": 0}, "% of one core per reader"),
                         "Too low to measure")
        self.assertEqual(change({"median": 0}, {"median": 0}, "% of one core per reader"), "—")
        self.assertEqual(change({"median": 50}, {"median": 100}, "s"), "100% longer")
        self.assertEqual(change({"median": 50}, {"median": 0.5}, "ms"), "100× faster")
        self.assertEqual(change({"median": 59_850}, {"median": 126_700}, "messages/s"), "2.1× faster")
        self.assertEqual(change({"median": 1_826}, {"median": 3_173}, "messages retained"), "1.74× as many")
        self.assertEqual(display({"median": 12458, "min": 1.2, "max": 13500, "n": 3}),
                         "12,458 [1.2–13,500], n=3")
        self.assertEqual(display({"median": 0.1276, "min": 0.1228, "max": 0.1316, "n": 3}),
                         "0.128 [0.123–0.132], n=3")

    def test_unsettled_comparisons(self):
        # Flag a row only when its noise could change the conclusion.
        cases = [
            # Overlapping ranges: wide spread or a 10% median gap leaves the answer open.
            ([175, 251, 304], [93, 249, 294], "ms", "Unsettled"),
            ([90, 100, 110], [106, 120, 127], "messages/s", "Unsettled"),
            ([90, 100, 110], [100, 105, 120], "messages/s", "5.0% faster"),
            # Separate, tight ranges: the median change stands.
            ([90, 100, 110], [120, 130, 140], "messages/s", "30% faster"),
            # Separate ranges with a wide one: report the closest rounds.
            ([20.3, 31.3, 33.5], [0.451, 0.455, 0.486], "ms", "At least 42× faster"),
            ([47.4, 48.8, 50.8], [1.36, 10.0, 22.0], "ms", "At least 2.2× faster"),
            # Two stalled rounds: the closest rounds differ by under 10%.
            ([39_203, 39_511, 41_805], [13_269, 15_177, 36_700], "messages/s", "Unsettled"),
            ([1, 2], [4, 5], "ms", "200% longer"),
            ([0, 1, 2], [0, 0, 0], "% of one core per reader", "Too low to measure"),
        ]
        for before, after, unit, expected in cases:
            with self.subTest(before=before, after=after, unit=unit):
                sample, = summarize([
                    *(row("workload", unit, "baseline", value) for value in before),
                    *(row("workload", unit, "candidate", value) for value in after),
                ])
                self.assertEqual(comparison(sample), expected)
                self.assertEqual(unsettled(sample), expected == "Unsettled")
                self.assertIn(f"| {expected} |", table([sample]))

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

    def test_reader_timeout_keeps_the_other_builds_result(self):
        trials = [
            {"build": "baseline", "readers": 64, "rate": 100, "error": "Reader trial exceeded 45 seconds"},
            {"build": "candidate", "readers": 64, "rate": 100, "opened": 64, "committed": 100,
             "p95_ms": 4, "missing": 0, "late": 0, "committed_per_second": 100,
             "server_core_percent": 15, "client_core_percent": 20, "server_rss_mib": 32},
        ]
        with TemporaryDirectory() as directory, patch("bench_scorecard.watcher_trials", return_value=trials):
            rows = summarize(watchers(Path(directory), [], None))
        delivery = next(item for item in rows if item["metric"].endswith("delivery p95"))
        self.assertEqual(delivery["builds"]["baseline"]["reason"], "Reader trial exceeded 45 seconds")
        self.assertEqual(delivery["builds"]["candidate"]["median"], 4)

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
        for name in ("latency", "agent-team", "agent-team-https"):
            self.assertEqual(live_workload(name, False)["pools"]["bytes"], 1 << 20)

    def test_workload_uses_the_results_filesystem_for_its_pools(self):
        with TemporaryDirectory() as directory, patch("bench_scorecard.subprocess.run") as run:
            invoke(Path(directory), "logs", "bench_retained_reads.py")
        self.assertEqual(run.call_args.args[0][-2:], ["--temp-dir", directory])


if __name__ == "__main__":
    unittest.main()
