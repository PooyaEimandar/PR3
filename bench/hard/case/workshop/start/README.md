# Workshop

`plan(jobs, machines)` says when each step of each job runs on which machine.

```python
machines = {"saw": {"setup": 5, "breaks": [(60, 90)]}, "drill": {}}
jobs = {"chair": {"release": 0, "priority": 2, "steps": [("saw", 20), ("drill", 10)]}}
plan(jobs, machines)  # [(0, 20, "chair", 0, "saw"), (20, 30, "chair", 1, "drill")]
```

The plan is a list of `(start, end, job, step, machine)`, ordered by start and then by machine.
Steps are counted from 0. All times are whole minutes from 0 on.

- `release`, `priority` and `setup` are 0 if left out, and `breaks` is empty. Breaks may come in
  any order and overlap.
- The steps of a job run in their order, one at a time. A step is **ready** from the minute the
  job is released, or for a later step from the minute the step before it ends.
- A machine does one step at a time.
- If the last step on a machine was for another job, the machine is first set up for `setup`
  minutes, and the step follows at once. The first step on a machine needs no setup. `start` is
  the start of the step itself, without the setup.
- A break is `(from, to)`: no setup and no step in any minute from `from` up to but not including
  `to`. A setup and its step are never split by a break. They may end in the minute a break begins.
- As soon as a machine is free and has a ready step that still fits before its next break, setup
  included, it begins with it. It does not wait for a better one. If several fit, it takes the
  one with the highest priority, then the one that has been ready longest, then the first job by
  name.
- `ValueError` for a step on an unknown machine, a step shorter than 1 minute, a negative
  `release` or `setup`, or a break that does not end after it begins.

Times go up to a billion. A plan for 300 jobs of 5 steps takes less than two seconds.
