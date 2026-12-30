"""Plans the steps of jobs on machines. The README holds the rules."""

import heapq


def plan(jobs, machines):
    check(jobs, machines)
    waiting = {name: [] for name in machines}
    free = dict.fromkeys(machines, 0)
    last, result = {}, []
    # Minutes at which something changes: a step gets ready, or only a machine free again.
    events = [(job.get("release", 0), name, 0) for name, job in jobs.items() if job["steps"]]
    heapq.heapify(events)
    while events:
        now = events[0][0]
        while events and events[0][0] == now:
            _, name, number = heapq.heappop(events)
            if number >= 0:
                machine, minutes = jobs[name]["steps"][number]
                rank = (-jobs[name].get("priority", 0), now, name)
                waiting[machine].append((*rank, number, minutes))
        for machine, steps in waiting.items():
            if not steps or free[machine] > now:
                continue
            breaks = machines[machine].get("breaks", ())
            inside = [ends for begins, ends in breaks if begins <= now < ends]
            if inside:
                heapq.heappush(events, (max(inside), "", -1))
                continue
            limit, ends = min((b for b in breaks if b[0] > now), default=(float("inf"), 0))

            def end(step):
                setup = machines[machine].get("setup", 0) if last.get(machine, step[2]) != step[2] else 0
                return now + setup + step[4]

            chosen = min((step for step in steps if end(step) <= limit), default=None)
            if chosen is None:
                heapq.heappush(events, (ends, "", -1))
                continue
            steps.remove(chosen)
            _, _, name, number, minutes = chosen
            free[machine] = done = end(chosen)
            last[machine] = name
            result.append((done - minutes, done, name, number, machine))
            heapq.heappush(events, (done, "", -1))
            if number + 1 < len(jobs[name]["steps"]):
                heapq.heappush(events, (done, name, number + 1))
    return sorted(result, key=lambda row: (row[0], row[4]))


def check(jobs, machines):
    for name, machine in machines.items():
        if machine.get("setup", 0) < 0:
            raise ValueError(f"the setup of {name} is negative")
        if any(begins >= ends for begins, ends in machine.get("breaks", ())):
            raise ValueError(f"a break of {name} does not end after it begins")
    for name, job in jobs.items():
        if job.get("release", 0) < 0:
            raise ValueError(f"{name} is released before 0")
        for machine, minutes in job["steps"]:
            if machine not in machines:
                raise ValueError(f"{name} needs an unknown machine {machine}")
            if minutes < 1:
                raise ValueError(f"a step of {name} is too short")
