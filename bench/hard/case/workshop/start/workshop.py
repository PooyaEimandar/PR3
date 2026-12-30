"""Plans the steps of jobs on machines. The README holds the rules."""


def plan(jobs, machines):
    free = {name: 0 for name in machines}
    last = {}
    result = []
    for name in sorted(jobs, key=lambda name: -jobs[name]["priority"]):
        job = jobs[name]
        ready = job["release"]
        for number, (machine, minutes) in enumerate(job["steps"]):
            start = max(ready, free[machine])
            if last.get(machine, name) != name:
                start += machines[machine]["setup"]
            for begins, ends in machines[machine]["breaks"]:
                if begins <= start < ends:
                    start = ends
            end = start + minutes
            result.append((start, end, name, number, machine))
            ready = free[machine] = end
            last[machine] = name
    return sorted(result)
