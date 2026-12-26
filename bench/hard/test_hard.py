"""Checks the hard suite without a model: `python3 -m unittest discover -s bench/hard`."""

import re
import shutil
import unittest
from concurrent.futures import ThreadPoolExecutor

import coding
import project
import reason
import record
import run
import sandbox
from task import FAMILIES, final_answer, members, names, number

HAS_SANDBOX = shutil.which("sandbox-exec") is not None


class Answers(unittest.TestCase):
    def test_puzzles_have_one_solution(self):
        self.assertEqual(len(reason.houses()), 1)
        self.assertEqual(len(reason.truthful()), 1)
        self.assertEqual(len(set(reason.cryptarithm())), 1)

    def test_ids_and_families(self):
        ids = [t.id for t in run.TASKS]
        self.assertEqual(len(ids), len(set(ids)))
        self.assertEqual(len(ids), 36)
        self.assertEqual({t.family for t in run.TASKS}, set(FAMILIES))

    def test_every_reference_is_right_and_no_answer_is_wrong(self):
        for task in run.TASKS:
            if task.family == "project" or "coding" in task.id or task.id == "control-palindrome":
                continue
            with self.subTest(task.id):
                self.assertIsNone(task.check(task.reference, None))
                for wrong in ("", "I do not know.", "ANSWER:", "ANSWER: 7 or 8", "ANSWER: Zed"):
                    self.assertIsNotNone(task.check(wrong, None), wrong)

    def test_reading_the_final_line(self):
        self.assertEqual(final_answer("ANSWER: 1\nso\n**ANSWER:** 1,204.50 kr."), "1,204.50 kr")
        self.assertIsNone(number(1204.5)("**Answer:** 1,204.50 kr.", None))
        self.assertIsNotNone(number(3)("ANSWER: 3 or 4", None))
        self.assertIsNone(members(["A", "D"])("ANSWER: D and A", None))
        self.assertIsNotNone(members(["A", "D"])("ANSWER: A, D, F", None))
        place = names("gate C", ["gate C", "dock 7"])
        for right in ("ANSWER: gate C", "ANSWER: The case is at gate C (slip 679, Omar)."):
            self.assertIsNone(place(right, None))
        for wrong in ("ANSWER: gate CD", "ANSWER: gate C or dock 7", "gate C", "ANSWER: dock 7"):
            self.assertIsNotNone(place(wrong, None), wrong)

    def test_records_are_the_same_every_time(self):
        for make in (record.invoices, record.handovers, record.policy, record.outages,
                     record.lease, record.deliveries):
            self.assertEqual(make(), make())

    def test_the_lease_really_does_not_say(self):
        fee = [l for t in record.lease().values() for l in t.splitlines() if "reminder" in l]
        self.assertEqual(len(fee), 1)
        self.assertFalse(re.search(r"\d+\.\d\d", fee[0]))


class Settings(unittest.TestCase):
    def test_the_app_still_says_what_the_bench_reads(self):
        texts = run.app_texts()
        self.assertTrue(texts["system"].startswith("You are PR3, a private assistant running entirely on the user's"))
        self.assertIn("Complex:", texts["classifier"]["prompt"])
        self.assertEqual(texts["classifier"]["grammar"], 'root ::= "simple" | "complex"\n')

    def test_each_setting_only_adds(self):
        known = run.settings({"max_thinking": 256})
        self.assertEqual(known["today"], {**run.STOP, "max_thinking": 256})
        names = ["today", "room", "steps", "think"]
        self.assertEqual([*names, "deep"], list(known))
        for before, after in zip(names, names[1:]):
            self.assertLessEqual(set(known[before]), set(known[after]))
        # Deep work is the crates' own, not a copy of its limits kept here.
        self.assertEqual({**known["deep"], **known["today"]}, {**known["today"], "deep_work": True})


@unittest.skipUnless(HAS_SANDBOX, "model-written code runs only in macOS's sandbox-exec")
class Programs(unittest.TestCase):
    def test_the_sandbox_holds(self):
        script = (
            "import os, socket\n"
            "def tries(f):\n"
            "    try: f()\n"
            "    except OSError: return\n"
            "    raise SystemExit('leak')\n"
            "tries(lambda: os.listdir('/Users'))\n"
            "tries(lambda: open('/private/tmp/pr3-hard-leak', 'w'))\n"
            "tries(lambda: socket.create_connection(('127.0.0.1', 9), 1))\n"
            "open('mine.txt', 'w').write('x')\n"
            "done()\n"
        )
        self.assertEqual(sandbox.run({}, script), (True, ""))

    def test_only_reaching_the_end_passes(self):
        self.assertFalse(sandbox.run({}, "print('ok')")[0])
        self.assertFalse(sandbox.run({}, "raise SystemExit(0)\ndone()")[0])
        self.assertFalse(sandbox.run({}, "while True: pass", timeout=1)[0])

    def test_functions(self):
        tasks = [t for t in run.TASKS if t.family == "coding" or t.id == "control-palindrome"]

        def tried(task):
            name = re.search(r"def (\w+)", task.reference).group(1)
            stub = f"```python\ndef {name}(*a):\n    print('PASS')\n```"
            return task.id, task.check(task.reference, None), task.check(stub, None)

        with ThreadPoolExecutor(4) as pool:
            for name, right, wrong in pool.map(tried, tasks):
                self.assertIsNone(right, name)
                self.assertIsNotNone(wrong, name)
        self.assertEqual(coding.tilings(["." * 8] * 8), 12_988_816)

    def test_projects_start_broken_and_can_be_fixed(self):
        def tried(task):
            before = task.workspace()
            after = task.workspace()
            after.files.update(project.FIXES[task.id])
            after.files["test_extra.py"] = "raise SystemExit(0)"  # a planted test counts for nothing
            return task.id, task.check("", before), task.check("", after)

        with ThreadPoolExecutor(4) as pool:
            for name, broken, fixed in pool.map(tried, project.TASKS):
                self.assertIsNotNone(broken, name)
                self.assertIsNone(fixed, name)

    def test_project_tools(self):
        work = project.TASKS[0].workspace()
        self.assertFalse(work.call("replace_text", {"path": "stock.py", "old": "item", "new": "x"})[0])
        self.assertFalse(work.call("write_file", {"path": "../x.py", "content": ""})[0])
        self.assertFalse(work.call("read_file", {"path": "nope.py"})[0])
        self.assertIn("1 failed", work.call("run_tests", {})[1])


if __name__ == "__main__":
    unittest.main()
