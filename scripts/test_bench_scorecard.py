"""Check the release scorecard's inputs and published numbers."""

from contextlib import redirect_stderr
from io import StringIO
import unittest
from types import SimpleNamespace

from bench_scorecard import change, display, parse_args, row, summarize, table
from performance.scorecard_calls import runner_samples
from performance.scorecard_scenarios import fixtures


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
        self.assertIn("-60.0%", table(rows))
        self.assertEqual(change({"median": 0}, {"median": 5}), "—")
        self.assertEqual(display({"median": 12458, "min": 1.2, "max": 13500, "n": 3}),
                         "12,458 [1.2–13,500], n=3")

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


if __name__ == "__main__":
    unittest.main()
