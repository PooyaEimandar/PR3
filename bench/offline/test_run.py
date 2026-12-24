"""Runner regressions independent of the large optional models."""
import subprocess
import unittest
from unittest.mock import patch

import run


class RunnerTests(unittest.TestCase):
    def setUp(self):
        self.listing = [
            f"offline::{family}::case_{case}: test"
            for family in run.FAMILIES[:-1] for case in range(6)
        ] + [f"voice_call::offline_voice::case_{i}: test" for i in range(6)]

    def test_only_evaluation_tasks_count(self):
        names = run.cases("\n".join(self.listing + ["host::offline_mode: test"]))
        self.assertEqual(len(names), 36)
        self.assertIn(("voice", "case_5"), names)

    def test_duplicate_missing_or_unbalanced_family_fails(self):
        for extra in [[], self.listing[:1], ["offline::other::case_6: test"]]:
            with self.subTest(extra=extra), self.assertRaises(ValueError):
                run.cases("\n".join(self.listing[:-1] + extra))

    @patch("run.subprocess.run")
    def test_filtered_or_skipped_test_is_a_failure(self, proc):
        for output in [b"", b"test result: ok. 0 passed; 0 failed; 0 ignored;",
                       b"test result: ok. 0 passed; 0 failed; 1 ignored;",
                       b"test result: ok. 1 passed; 0 failed; 0 ignored;",
                       b"PR3_OBSERVATION {}\ntest result: ok. 1 passed; 0 failed; 0 ignored;"]:
            proc.return_value = subprocess.CompletedProcess([], 0, output)
            self.assertEqual(run.evaluate("binary", "name", 1)["status"], "fail")

    @patch("run.subprocess.run")
    def test_one_result_with_observation_and_nonzero_exit(self, proc):
        output = (b'test a ... PR3_OBSERVATION {"name":"value","value":12}\n'
                  b'test result: ok. 1 passed; 0 failed; 0 ignored;')
        proc.return_value = subprocess.CompletedProcess([], 0, output)
        row = run.evaluate("binary", "name", 1)
        self.assertEqual(row["observations"][0]["value"], 12)
        self.assertEqual(row["status"], "pass")
        proc.return_value = subprocess.CompletedProcess([], 1, output)
        self.assertEqual(run.evaluate("binary", "name", 1)["status"], "fail")

    @patch("run.subprocess.run", side_effect=subprocess.TimeoutExpired("test", 1))
    def test_timeout_stays_in_denominator_without_retry(self, proc):
        result = run.evaluate("binary", "name", 1)
        self.assertEqual(result["status"], "timeout")
        proc.assert_called_once()
        counts = run.summary([{"family": "voice", **result},
                              {"family": "voice", "status": "fail"},
                              {"family": "photos", "status": "pass"}])
        self.assertEqual(counts["voice"]["attempts"], 2)
        self.assertEqual(counts["overall"], {
            "attempts": 3, "passed": 1, "failed": 1, "timed_out": 1
        })
