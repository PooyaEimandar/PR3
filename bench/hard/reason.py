"""Ten problems to think through, without tools. Each answer is computed here by trying
every possibility, and `test_hard.py` checks that the ones that must be unique are."""

from __future__ import annotations

import itertools
from collections import deque
from datetime import date, timedelta

from task import ASK, Task, exactly, members, number

PEOPLE = {
    "name": ["Ana", "Ben", "Cleo", "Dev", "Eli"],
    "drink": ["tea", "coffee", "milk", "juice", "water"],
    "pet": ["cat", "dog", "fish", "bird", "snake"],
    "job": ["nurse", "pilot", "baker", "lawyer", "painter"],
}
CLUES = [
    ("next", "baker", "fish"),
    ("apart", "Cleo", "cat"),
    ("next", "dog", "juice"),
    ("apart", "cat", "painter"),
    ("left", "baker", "water"),
    ("apart", "Cleo", "baker"),
    ("left", "pilot", "juice"),
    ("apart", "coffee", "tea"),
    ("left", "Ben", "water"),
    ("left", "Dev", "lawyer"),
    ("left", "bird", "water"),
    ("apart", "Dev", "tea"),
    ("apart", "juice", "pilot"),
    ("next", "juice", "milk"),
    ("next", "Ana", "snake"),
    ("next", "Dev", "lawyer"),
    ("next", "Dev", "painter"),
    ("left", "Ana", "bird"),
    ("apart", "Ana", "fish"),
]


def houses() -> list[dict[str, int]]:
    """Every arrangement the clues allow."""
    group = {v: g for g, vs in PEOPLE.items() for v in vs}
    groups = list(PEOPLE)
    found: list[dict[str, int]] = []

    def holds(clue: tuple[str, str, str], at: dict[str, int]) -> bool:
        kind, a, b = clue
        if a not in at or b not in at:
            return True
        gap = at[b] - at[a]
        return {"left": gap > 0, "next": abs(gap) == 1, "apart": abs(gap) > 1}[kind]

    def place(index: int, at: dict[str, int]) -> None:
        if index == len(groups):
            found.append(at)
            return
        name = groups[index]
        clues = [c for c in CLUES if name in (group[c[1]], group[c[2]])]
        for order in itertools.permutations(range(1, 6)):
            here = {**at, **dict(zip(PEOPLE[name], order))}
            if all(holds(c, here) for c in clues):
                place(index + 1, here)

    place(0, {})
    return found


def _who(value: str) -> str:
    if value in PEOPLE["name"]:
        return value
    if value in PEOPLE["drink"]:
        return f"the {value} drinker"
    if value in PEOPLE["pet"]:
        return f"the {value} owner"
    return f"the {value}"


def _clue(clue: tuple[str, str, str]) -> str:
    kind, a, b = clue
    words = {
        "left": "lives somewhere to the left of",
        "next": "lives directly next to",
        "apart": "is a different person from, and does not live directly next to,",
    }[kind]
    text = f"{_who(a)} {words} {_who(b)}."
    return text[0].upper() + text[1:]


JOBS = {"A": 3, "B": 5, "C": 2, "D": 4, "E": 6, "F": 3, "G": 4, "H": 2, "I": 5}
NEEDS = {"D": "A", "E": "AC", "F": "B", "G": "D", "H": "EF", "I": "C"}


def shortest_schedule(workers: int = 2) -> int:
    """The least time for JOBS after NEEDS, by trying every start order."""
    best = sum(JOBS.values())

    def step(ends: dict[str, int], free: tuple[int, ...]) -> None:
        nonlocal best
        if len(ends) == len(JOBS):
            best = min(best, max(ends.values()))
            return
        left = sum(JOBS[j] for j in JOBS if j not in ends)
        if (sum(free) + left) / workers >= best:
            return
        for job in JOBS:
            if job in ends or any(n not in ends for n in NEEDS.get(job, "")):
                continue
            ready = max([ends[n] for n in NEEDS.get(job, "")], default=0)
            for slot in range(workers):
                if slot and free[slot] == free[slot - 1]:
                    continue
                end = max(ready, free[slot]) + JOBS[job]
                if end < best:
                    rest = free[:slot] + free[slot + 1 :]
                    step({**ends, job: end}, tuple(sorted((*rest, end))))

    step({}, (0,) * workers)
    return best


def exactly_two() -> int:
    return sum(sum(n % d == 0 for d in (4, 6, 9)) == 2 for n in range(1, 3001))


def truthful() -> list[list[str]]:
    """Every set of truth-tellers that fits the six statements."""
    found = []
    for values in itertools.product([True, False], repeat=6):
        a, b, c, d, e, f = values
        says = [
            not b and d,
            a == f,
            values.count(True) == 2,
            not (c and e),
            b or f,
            not a and not e,
        ]
        if list(values) == says:
            found.append([n for n, v in zip("ABCDEF", values) if v])
    return found


ITEMS = {
    "tent": (9, 60),
    "stove": (4, 34),
    "rope": (3, 19),
    "lamp": (2, 15),
    "axe": (5, 33),
    "radio": (3, 25),
    "map case": (1, 6),
    "camera": (6, 47),
    "blanket": (4, 28),
    "water filter": (2, 18),
}


def best_pack(limit: int = 20) -> int:
    best = 0
    for size in range(len(ITEMS) + 1):
        for chosen in itertools.combinations(ITEMS, size):
            has = set(chosen)
            if sum(ITEMS[i][0] for i in chosen) > limit:
                continue
            if {"stove", "axe"} <= has or ("camera" in has and "lamp" not in has):
                continue
            if ("tent" in has) != ("blanket" in has):
                continue
            if "radio" in has and "water filter" in has and "rope" not in has:
                continue
            best = max(best, sum(ITEMS[i][1] for i in chosen))
    return best


ROADS = {
    ("Alba", "Brod"): (4, 7),
    ("Alba", "Cern"): (3, 12),
    ("Brod", "Cern"): (2, 3),
    ("Brod", "Dunn"): (6, 4),
    ("Cern", "Dunn"): (3, 9),
    ("Cern", "Elm"): (7, 5),
    ("Dunn", "Elm"): (2, 8),
    ("Dunn", "Fore"): (5, 11),
    ("Elm", "Fore"): (3, 6),
}


def cheapest_route(tank: int = 9) -> int:
    """Least toll from Alba to Fore: a full tank is `tank` litres, and only Cern and Dunn
    sell fuel, always filling up for 2 extra."""
    roads: dict[str, list[tuple[str, int, int]]] = {}
    for (a, b), (fuel, toll) in ROADS.items():
        roads.setdefault(a, []).append((b, fuel, toll))
        roads.setdefault(b, []).append((a, fuel, toll))
    best = {("Alba", tank): 0}
    queue = deque(best)
    while queue:
        town, fuel = queue.popleft()
        cost = best[town, fuel]
        moves = [((to, fuel - f), cost + t) for to, f, t in roads[town] if f <= fuel]
        if town in ("Cern", "Dunn"):
            moves.append(((town, tank), cost + 2))
        for state, price in moves:
            if price < best.get(state, 10**9):
                best[state] = price
                queue.append(state)
    return min(price for (town, _), price in best.items() if town == "Fore")


TRACE = """\
def f(n):
    s = [3, 1, 4, 1, 5, 9, 2, 6]
    k = 0
    for i in range(n):
        j = (s[k] + i) % 8
        s[k], s[j] = s[j] + 1, s[k]
        k = (j + 3) % 8
    return s

print(f(10))"""


def traced() -> str:
    scope: dict = {}
    exec(TRACE.rsplit("\n", 1)[0], scope)  # our own text above, not a model's
    return str(scope["f"](10))


def seatings() -> int:
    """Seven people in a row: P not at an end, Q and R together, S left of T, U not beside
    P, V in one of the middle three seats."""
    count = 0
    for row in itertools.permutations("PQRSTUV"):
        at = {p: i for i, p in enumerate(row)}
        count += (
            at["P"] not in (0, 6)
            and abs(at["Q"] - at["R"]) == 1
            and at["S"] < at["T"]
            and abs(at["U"] - at["P"]) != 1
            and at["V"] in (2, 3, 4)
        )
    return count


def cryptarithm() -> list[int]:
    """Every value of GARLIC in NIGHT + CHAIR = GARLIC."""
    found = []
    letters = "NIGHTCARL"
    for t, r in itertools.permutations(range(10), 2):
        c = (t + r) % 10
        carry = (t + r) // 10
        if c in (t, r) or c == 0:
            continue
        for h, i in itertools.permutations(set(range(10)) - {t, r, c}, 2):
            if (h + i + carry) % 10 != i:
                continue
            for n, g, a, left in itertools.permutations(set(range(10)) - {t, r, c, h, i}, 4):
                if 0 in (n, g):
                    continue
                v = dict(zip(letters, (n, i, g, h, t, c, a, r, left)))
                word = lambda w: int("".join(str(v[x]) for x in w))  # noqa: E731
                if word("NIGHT") + word("CHAIR") == word("GARLIC"):
                    found.append(word("GARLIC"))
    return found


def meetings() -> int:
    """2027's Tuesdays and Thursdays, but not in the week of a month's first day, not on a
    day of the month divisible by 5, and not within 3 days of the previous meeting."""
    day, count, last = date(2027, 1, 1), 0, None
    while day.year == 2027:
        first = day.replace(day=1)
        same_week = day - timedelta(day.weekday()) == first - timedelta(first.weekday())
        if day.weekday() in (1, 3) and not same_week and day.day % 5:
            if last is None or (day - last).days > 3:
                count, last = count + 1, day
        day += timedelta(1)
    return count


_HOUSES = houses()
_TRUE = truthful()

TASKS = [
    Task(
        id="reason-houses",
        family="reason",
        prompt="Five people live in five houses in a row, numbered 1 to 5 from left to right. "
        "Each has one drink (tea, coffee, milk, juice, water), one pet (cat, dog, fish, bird, "
        "snake) and one job (nurse, pilot, baker, lawyer, painter), all different. The people "
        "are Ana, Ben, Cleo, Dev and Eli.\n\n"
        + "\n".join(f"{i}. {_clue(c)}" for i, c in enumerate(CLUES, 1))
        + "\n\nWho owns the fish?"
        + ASK,
        check=exactly(
            next(n for n in PEOPLE["name"] if _HOUSES[0][n] == _HOUSES[0]["fish"])
        ),
        reference="ANSWER: "
        + next(n for n in PEOPLE["name"] if _HOUSES[0][n] == _HOUSES[0]["fish"]),
    ),
    Task(
        id="reason-schedule",
        family="reason",
        prompt="Two identical machines process nine jobs. A machine does one job at a time and "
        "a started job is never interrupted. Durations in hours: "
        + ", ".join(f"{j} {h}" for j, h in JOBS.items())
        + ". Some jobs can start only after others have finished: "
        + "; ".join(f"{j} after {' and '.join(n)}" for j, n in NEEDS.items())
        + ". What is the least number of hours from the start until all nine are finished?"
        + ASK,
        check=number(shortest_schedule()),
        reference=f"ANSWER: {shortest_schedule()} hours",
    ),
    Task(
        id="reason-divisible",
        family="reason",
        prompt="How many whole numbers from 1 to 3000 are divisible by exactly two of the "
        "three numbers 4, 6 and 9?" + ASK,
        check=number(exactly_two()),
        reference=f"ANSWER: {exactly_two()}",
    ),
    Task(
        id="reason-liars",
        family="reason",
        prompt="Each of six people either always tells the truth or always lies.\n"
        'A says: "B is a liar and D is truthful."\n'
        'B says: "A and F are the same kind."\n'
        'C says: "Exactly two of us six are truthful."\n'
        'D says: "C and E are not both truthful."\n'
        'E says: "At least one of B and F is truthful."\n'
        'F says: "A and E are both liars."\n'
        "Name everyone who is truthful, as letters separated by commas." + ASK,
        check=members(_TRUE[0]),
        reference="ANSWER: " + ", ".join(_TRUE[0]),
    ),
    Task(
        id="reason-pack",
        family="reason",
        prompt="Choose items for a pack that holds at most 20 kg, to get the highest total "
        "value.\n"
        + "\n".join(f"- {i}: {w} kg, value {v}" for i, (w, v) in ITEMS.items())
        + "\nRules: the stove and the axe cannot both go. The camera can go only if the lamp "
        "goes. The tent and the blanket go together or not at all. If both the radio and the "
        "water filter go, the rope must go too.\nWhat is the highest total value?" + ASK,
        check=number(best_pack()),
        reference=f"ANSWER: {best_pack()}",
    ),
    Task(
        id="reason-route",
        family="reason",
        prompt="A van drives from Alba to Fore. Its tank holds 9 litres and starts full. Roads "
        "run both ways:\n"
        + "\n".join(f"- {a} to {b}: {f} litres, toll {t}" for (a, b), (f, t) in ROADS.items())
        + "\nOnly Cern and Dunn sell fuel. Each fill-up there fills the tank and costs 2. The "
        "van may never use more fuel on a road than it has. What is the least it can pay in "
        "tolls and fill-ups together?" + ASK,
        check=number(cheapest_route()),
        reference=f"ANSWER: {cheapest_route()}",
    ),
    Task(
        id="reason-trace",
        family="reason",
        prompt=f"What does this Python program print?\n\n{TRACE}" + ASK,
        check=exactly(traced()),
        reference=f"ANSWER: `{traced()}`",
    ),
    Task(
        id="reason-seating",
        family="reason",
        prompt="Seven people, P, Q, R, S, T, U and V, sit in one row of seven seats. P does not "
        "sit at either end. Q and R sit next to each other. S sits somewhere to the left of T. "
        "U does not sit next to P. V sits in one of the middle three seats. How many different "
        "seatings are possible?" + ASK,
        check=number(seatings()),
        reference=f"ANSWER: {seatings()}",
    ),
    Task(
        id="reason-letters",
        family="reason",
        prompt="In NIGHT + CHAIR = GARLIC each letter stands for a different digit, the same "
        "one everywhere, and no number starts with 0. What number is GARLIC?" + ASK,
        check=number(cryptarithm()[0]),
        reference=f"ANSWER: {cryptarithm()[0]}",
    ),
    Task(
        id="reason-meetings",
        family="reason",
        prompt="A club plans its meetings for 2027 by going through the year day by day. "
        "January 1, 2027 is a Friday. A meeting is held on a Tuesday or a Thursday unless one "
        "of these rules it out: the day falls in the same Monday-to-Sunday week as the first "
        "day of its own month; its day of the month is divisible by 5; or fewer than 4 days "
        "have passed since the previous meeting that was held. How many meetings are held in "
        "2027?" + ASK,
        check=number(meetings()),
        reference=f"ANSWER: {meetings()}",
    ),
]
