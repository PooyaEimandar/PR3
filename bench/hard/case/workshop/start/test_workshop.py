import unittest

from workshop import plan


class Plans(unittest.TestCase):
    def test_one_job(self):
        machines = {"saw": {"setup": 5, "breaks": [(60, 90)]}, "drill": {}}
        jobs = {"chair": {"steps": [("saw", 20), ("drill", 10)]}}
        self.assertEqual(
            plan(jobs, machines), [(0, 20, "chair", 0, "saw"), (20, 30, "chair", 1, "drill")]
        )

    def test_setup_between_jobs(self):
        jobs = {"a": {"steps": [("m", 10)]}, "b": {"steps": [("m", 10)]}}
        self.assertEqual(
            plan(jobs, {"m": {"setup": 3}}), [(0, 10, "a", 0, "m"), (13, 23, "b", 0, "m")]
        )

    def test_a_break_is_not_worked_through(self):
        got = plan({"a": {"steps": [("m", 10)]}}, {"m": {"breaks": [(5, 8)]}})
        self.assertEqual(got, [(8, 18, "a", 0, "m")])

    def test_a_machine_does_not_wait(self):
        jobs = {
            "late": {"release": 1, "priority": 9, "steps": [("m", 5)]},
            "early": {"steps": [("m", 5)]},
        }
        got = plan(jobs, {"m": {}})
        self.assertEqual([row[2] for row in got], ["early", "late"])
