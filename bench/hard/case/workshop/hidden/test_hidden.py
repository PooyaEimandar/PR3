import copy
import random
import signal
import unittest

from workshop import plan


def slow(jobs, machines):
    """The rules minute by minute."""
    left = {name: list(enumerate(job["steps"])) for name, job in jobs.items()}
    ready = {name: job.get("release", 0) for name, job in jobs.items()}
    free, last, result, now = {}, {}, [], 0
    while any(left.values()):
        chosen = []
        for machine, about in machines.items():
            if free.get(machine, 0) > now:
                continue
            fits = []
            for name, steps in left.items():
                if steps and steps[0][1][0] == machine and ready[name] <= now:
                    setup = about.get("setup", 0) if last.get(machine, name) != name else 0
                    end = now + setup + steps[0][1][1]
                    if all(end <= a or now >= b for a, b in about.get("breaks", [])):
                        fits.append((-jobs[name].get("priority", 0), ready[name], name, setup, end))
            if fits:
                chosen.append((machine, *min(fits)[2:]))
        for machine, name, setup, end in chosen:
            number, _ = left[name].pop(0)
            result.append((now + setup, end, name, number, machine))
            free[machine] = ready[name] = end
            last[machine] = name
        now += 1
    return sorted(result, key=lambda row: (row[0], row[4]))


class Hidden(unittest.TestCase):
    def test_nothing_to_do(self):
        self.assertEqual(plan({}, {}), [])
        self.assertEqual(plan({"a": {"steps": []}}, {"m": {}}), [])

    def test_errors(self):
        good = {"a": {"steps": [("m", 1)]}}
        for jobs, machines in [
            ({"a": {"steps": [("x", 1)]}}, {"m": {}}),
            ({"a": {"steps": [("m", 0)]}}, {"m": {}}),
            ({"a": {"steps": [("m", 1), ("m", -1)]}}, {"m": {}}),
            ({"a": {"release": -1, "steps": [("m", 1)]}}, {"m": {}}),
            (good, {"m": {"setup": -1}}),
            (good, {"m": {"breaks": [(3, 3)]}}),
            (good, {"m": {"breaks": [(1, 2), (5, 4)]}}),
        ]:
            with self.assertRaises(ValueError, msg=(jobs, machines)):
                plan(jobs, machines)

    def test_a_break_ends_the_choice(self):
        jobs = {"big": {"priority": 5, "steps": [("m", 10)]}, "small": {"steps": [("m", 4)]}}
        self.assertEqual(
            plan(jobs, {"m": {"setup": 1, "breaks": [(6, 20)]}}),
            [(0, 4, "small", 0, "m"), (21, 31, "big", 0, "m")],
        )

    def test_setup_and_step_stay_together(self):
        jobs = {"a": {"steps": [("m", 5)]}, "b": {"steps": [("m", 5)]}}
        self.assertEqual(
            plan(jobs, {"m": {"setup": 2, "breaks": [(12, 13)]}}),
            [(0, 5, "a", 0, "m"), (7, 12, "b", 0, "m")],
        )
        self.assertEqual(
            plan(jobs, {"m": {"setup": 2, "breaks": [(11, 13)]}}),
            [(0, 5, "a", 0, "m"), (15, 20, "b", 0, "m")],
        )

    def test_ready_longest_then_name(self):
        jobs = {
            "z": {"steps": [("n", 1), ("m", 1)]},
            "b": {"release": 2, "steps": [("m", 1)]},
            "a": {"release": 2, "steps": [("m", 1)]},
            "first": {"steps": [("m", 3)]},
        }
        got = [row[2] for row in plan(jobs, {"m": {}, "n": {}}) if row[4] == "m"]
        self.assertEqual(got, ["first", "z", "a", "b"])

    def test_like_the_rules_minute_by_minute(self):
        rnd = random.Random(5)
        for case in range(400):
            machines = {}
            for name in "mno"[: rnd.randint(1, 3)]:
                begins = [rnd.randint(0, 40) for _ in range(rnd.randint(0, 4))]
                machines[name] = {"breaks": [(b, b + rnd.randint(1, 8)) for b in begins]}
                if rnd.random() < 0.7:
                    machines[name]["setup"] = rnd.randint(0, 3)
            jobs = {}
            for number in range(rnd.randint(1, 7)):
                steps = [(rnd.choice(list(machines)), rnd.randint(1, 7)) for _ in range(rnd.randint(0, 4))]
                jobs[f"j{rnd.randint(0, 99)}"] = {"steps": steps, "priority": rnd.randint(-1, 1),
                                                  "release": rnd.choice([0, 0, rnd.randint(0, 30)])}
            before = copy.deepcopy((jobs, machines))
            self.assertEqual(plan(jobs, machines), slow(jobs, machines), f"case {case}: {before}")
            self.assertEqual((jobs, machines), before)

    def test_long_times_and_many_jobs(self):
        def late(*_):
            raise AssertionError("not done after 6 seconds")

        self.addCleanup(signal.alarm, 0)
        signal.signal(signal.SIGALRM, late)
        signal.alarm(6)
        big = 10**9
        got = plan({"a": {"release": big, "steps": [("m", big)]}}, {"m": {"breaks": [(0, big + 5)]}})
        self.assertEqual(got, [(big + 5, 2 * big + 5, "a", 0, "m")])
        rnd = random.Random(1)
        machines = {f"m{n}": {"setup": 30, "breaks": [(d * 1440, d * 1440 + 480) for d in range(200)]}
                    for n in range(8)}
        jobs = {f"j{n}": {"release": rnd.randint(0, 9999), "priority": rnd.randint(0, 3),
                          "steps": [(f"m{rnd.randrange(8)}", rnd.randint(1, 400)) for _ in range(5)]}
                for n in range(300)}
        self.assertEqual(len(plan(jobs, machines)), 1500)
