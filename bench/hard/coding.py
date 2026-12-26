"""Eight functions to write from a specification. The model's code runs in the sandbox on
inputs it does not see; the expected values come from the reference solutions here."""

from __future__ import annotations

import inspect
import random
import re
from collections.abc import Callable

import sandbox
from task import Task, Workspace

RULES = (
    "\n\nUse only the Python 3 standard library. Reply with the complete function, and any "
    "helpers it needs, in one ```python code block."
)


def code_block(reply: str) -> str | None:
    """The last fenced block that defines something; an unclosed one is not an answer."""
    blocks = re.findall(r"```(?:python|py)?[ \t]*\n(.*?)```", reply, flags=re.DOTALL | re.I)
    blocks = [b for b in blocks if "def " in b]
    return blocks[-1] if blocks else None


def outcome(function: Callable, arguments: tuple) -> tuple:
    try:
        return ("value", function(*arguments))
    except Exception as error:  # noqa: BLE001 - the kind of error is the expected result
        return ("error", type(error).__name__)


CHECK = """
import copy
from solution import {name} as function
for arguments, expected in {cases!r}:
    try:
        got = ("value", function(*copy.deepcopy(arguments)))
    except Exception as error:
        got = ("error", type(error).__name__)
    if got != expected:
        print("for", repr(arguments)[:300], "expected", repr(expected)[:300], "got", repr(got)[:300])
        raise SystemExit(1)
done()
"""


def against(name: str, reference: Callable, inputs: list[tuple], timeout: float = 20):
    """Checks a reply's function `name` on `inputs`."""
    cases = [(arguments, outcome(reference, arguments)) for arguments in inputs]

    def check(reply: str, _: Workspace | None) -> str | None:
        code = code_block(reply)
        if code is None:
            return "no complete code block"
        script = CHECK.format(name=name, cases=cases)
        passed, output = sandbox.run({"solution.py": code}, script, timeout)
        return None if passed else output[-600:] or "failed without output"

    return check


def as_reply(*functions: Callable, imports: str = "") -> str:
    return "```python\n" + imports + "\n\n".join(inspect.getsource(f) for f in functions) + "```"


# 1. Arithmetic --------------------------------------------------------------------------


def evaluate(text):
    tokens = re.findall(r"\d+|\S", text)
    at = 0

    def peek():
        return tokens[at] if at < len(tokens) else None

    def take():
        nonlocal at
        at += 1
        return tokens[at - 1]

    def total():
        value = product()
        while peek() in ("+", "-"):
            value = value + product() if take() == "+" else value - product()
        return value

    def product():
        value = signed()
        while peek() in ("*", "/", "%"):
            sign = take()
            right = signed()
            value = value * right if sign == "*" else value // right if sign == "/" else value % right
        return value

    def signed():
        if peek() in ("+", "-"):
            return -signed() if take() == "-" else signed()
        return power()

    def power():
        base = atom()
        if peek() == "^":
            take()
            exponent = signed()
            if exponent < 0:
                raise ValueError("negative exponent")
            return base**exponent
        return base

    def atom():
        token = peek()
        if token is None:
            raise ValueError("unexpected end")
        take()
        if token.isdigit():
            return int(token)
        if token == "(":
            value = total()
            if peek() != ")":
                raise ValueError("missing )")
            take()
            return value
        raise ValueError(f"unexpected {token}")

    value = total()
    if at != len(tokens):
        raise ValueError("unexpected text")
    return value


EVALUATE = [
    "1+2*3", "(1+2)*3", "2^3^2", "-2^2", "(-2)^2", "2^-1", "7/2", "-7/2", "7/-2", "-7%3",
    "7%-3", "10-4-3", "100/10/5", "2*-3", "2--3", "--5", "-+-5", " 12 + 3 ", "((4))", "8%3^2",
    "2*3^2", "-(3-5)*4", "1/0", "5%0", "", "   ", "1+", "*3", "(1", "1)", "()", "1 2", "3a",
    "1..2", "2^", "4^0", "0^0", "-2^-2", "2^(1+2)*3", "-3*-3", "9-+2", "1+(2*(3+(4-1)))^2",
]

# 2. Cron --------------------------------------------------------------------------------


def next_run(expr, after):
    from datetime import datetime, timedelta

    bounds = [(0, 59), (0, 23), (1, 31), (1, 12), (0, 6)]
    fields = expr.split()
    if len(fields) != 5:
        raise ValueError("five fields")
    sets = []
    for field, (low, high) in zip(fields, bounds):
        values = set()
        for part in field.split(","):
            body, slash, step = part.partition("/")
            if slash and (not step.isdigit() or int(step) == 0):
                raise ValueError("step")
            if body == "*":
                first, last = low, high
            elif "-" in body:
                a, _, b = body.partition("-")
                if not (a.isdigit() and b.isdigit()):
                    raise ValueError("range")
                first, last = int(a), int(b)
            elif body.isdigit():
                first = int(body)
                last = high if slash else first
            else:
                raise ValueError("field")
            if not low <= first <= last <= high:
                raise ValueError("bounds")
            values.update(range(first, last + 1, int(step) if slash else 1))
        sets.append(values)
    minutes, hours, days, months, weekdays = sets
    now = datetime.strptime(after, "%Y-%m-%d %H:%M") + timedelta(minutes=1)
    day = now.replace(hour=0, minute=0)
    for _ in range(366 * 9):
        in_month = day.day in days
        in_week = (day.weekday() + 1) % 7 in weekdays
        if fields[2] != "*" and fields[4] != "*":
            right = in_month or in_week
        else:
            right = in_month and in_week
        if day.month in months and right:
            for hour in sorted(hours):
                for minute in sorted(minutes):
                    moment = day.replace(hour=hour, minute=minute)
                    if moment >= now:
                        return moment.strftime("%Y-%m-%d %H:%M")
        day += timedelta(days=1)
    return None


NEXT_RUN = [
    ("* * * * *", "2026-12-25 10:00"), ("*/15 * * * *", "2026-12-25 10:45"),
    ("0 0 1 1 *", "2026-12-25 10:00"), ("30 9 * * 1-5", "2026-12-25 09:30"),
    ("0 12 13 * 5", "2026-12-25 12:00"), ("0 0 29 2 *", "2026-03-01 00:00"),
    ("0 0 31 2 *", "2026-01-01 00:00"), ("5,10 8-10/2 * * *", "2026-12-25 08:10"),
    ("0 0 * * 0", "2026-12-26 23:59"), ("10/20 3 * * *", "2026-12-25 03:30"),
    ("0 0 31 * *", "2026-04-01 00:00"), ("59 23 31 12 *", "2026-12-31 23:59"),
    ("0 6 1-7 * 1", "2026-12-08 00:00"), ("60 * * * *", "2026-12-25 10:00"),
    ("* * *", "2026-12-25 10:00"), ("*/0 * * * *", "2026-12-25 10:00"),
    ("5-1 * * * *", "2026-12-25 10:00"), ("a * * * *", "2026-12-25 10:00"),
    ("0 0 1 */5 *", "2026-02-02 00:00"), ("0 22 * 2 3", "2026-02-28 23:00"),
]

# 3. CSV ---------------------------------------------------------------------------------


def parse_csv(text):
    rows, row, i, n = [], [], 0, len(text)
    if not text:
        return []
    while True:
        value = ""
        if i < n and text[i] == '"':
            i += 1
            while True:
                if i >= n:
                    raise ValueError("unterminated quote")
                if text[i] == '"':
                    if i + 1 < n and text[i + 1] == '"':
                        value += '"'
                        i += 2
                        continue
                    i += 1
                    break
                value += text[i]
                i += 1
            if i < n and text[i] not in ",\n" and text[i : i + 2] != "\r\n":
                raise ValueError("text after a quote")
        else:
            while i < n and text[i] not in ",\n" and text[i : i + 2] != "\r\n":
                if text[i] == '"':
                    raise ValueError("quote inside a field")
                value += text[i]
                i += 1
        row.append(value)
        if i < n and text[i] == ",":
            i += 1
            continue
        rows.append(row)
        row = []
        if i >= n:
            return rows
        i += 2 if text[i] == "\r" else 1
        if i >= n:
            return rows


CSV = [
    "", "a,b\nc,d", "a,b\n", "a,b\r\nc,d\r\n", '"a,b",c', '"a""b"', '"line\nbreak",x\ny,z',
    ",", ",,\n,", "\n", "\n\n", "a\n\nb", '"', '"abc', '"a"b', 'a"b', '""', '"",""\n', "a,",
    " a , b ", '"a"\r\n"b"', "a\rb,c", '"\r\n"', '"a" ,b', 'x,"y\n', "é,ß\n日本,語", '""""',
    'a,"b""",c', "a,b\n\r\n", '"a",',
]

# 4. Paths -------------------------------------------------------------------------------


def matches(pattern, path):
    def alternatives(text):
        start = text.find("{")
        if start < 0:
            return [text]
        end = text.index("}", start)
        rest = alternatives(text[end + 1 :])
        return [text[:start] + o + r for o in text[start + 1 : end].split(",") for r in rest]

    def segment(p, s):
        if not p:
            return not s
        if p[0] == "*":
            return any(segment(p[1:], s[i:]) for i in range(len(s) + 1))
        if not s:
            return False
        if p[0] == "?":
            return segment(p[1:], s[1:])
        if p[0] == "[":
            end = p.index("]", 2)
            body = p[1:end]
            negated = body[0] == "!"
            body = body[1:] if negated else body
            found, i = False, 0
            while i < len(body):
                if i + 2 < len(body) and body[i + 1] == "-":
                    found |= body[i] <= s[0] <= body[i + 2]
                    i += 3
                else:
                    found |= body[i] == s[0]
                    i += 1
            return found != negated and segment(p[end + 1 :], s[1:])
        return p[0] == s[0] and segment(p[1:], s[1:])

    def whole(ps, ss):
        if not ps:
            return not ss
        if ps[0] == "**":
            return any(whole(ps[1:], ss[i:]) for i in range(len(ss) + 1))
        return bool(ss) and segment(ps[0], ss[0]) and whole(ps[1:], ss[1:])

    return any(whole(p.split("/"), path.split("/")) for p in alternatives(pattern))


MATCHES = [
    ("*.py", "a.py"), ("*.py", "x/a.py"), ("**/*.py", "a.py"), ("**/*.py", "x/y/a.py"),
    ("src/**", "src"), ("src/**", "src/a/b"), ("src/**/b", "src/b"), ("src/**/b", "src/x/y/b"),
    ("a?c", "abc"), ("a?c", "a/c"), ("[a-c]x", "bx"), ("[a-c]x", "dx"), ("[!a-c]x", "dx"),
    ("[!a-c]x", "ax"), ("[abx-z]1", "y1"), ("*.{js,ts}", "m.ts"), ("*.{js,ts}", "m.py"),
    ("{a,b}/{c,d}", "b/c"), ("{a,b}/{c,d}", "b/e"), ("**", ""), ("**", "a/b"), ("*", ""),
    ("a**b", "axxb"), ("a**b", "a/b"), ("**/a/**/z", "q/a/r/s/z"), ("**/a/**/z", "q/r/z"),
    ("a.b", "axb"), ("*a*b*c*", "xxaxbxcx"), ("*a*b*c*", "xxaxcxbx"), ("{,x}y", "y"),
    ("[a-]b", "-b"), ("**/**/c", "c"), ("a/*/c", "a//c"), ("a/*/c", "a/b/c"),
]

# 5. Wrapping ----------------------------------------------------------------------------


def wrap(words, width):
    if any(len(w) > width for w in words):
        raise ValueError("too long")
    n = len(words)
    best = [None] * (n + 1)
    best[n] = (0, [])
    for i in range(n - 1, -1, -1):
        for j in range(i + 1, n + 1):
            line = " ".join(words[i:j])
            if len(line) > width:
                break
            cost = 0 if j == n else (width - len(line)) ** 3
            whole = (cost + best[j][0], [line, *best[j][1]])
            # `<=`: with equal cost the longer first line wins.
            if best[i] is None or whole[0] <= best[i][0]:
                best[i] = whole
    return best[0][1]


def _wrap_inputs() -> list[tuple]:
    rnd = random.Random(5)
    inputs = [([], 5), (["a"], 1), (["toolong"], 3), (["aaa", "bb", "cc", "ddddd"], 6)]
    for _ in range(40):
        words = ["x" * rnd.randint(1, 7) for _ in range(rnd.randint(1, 14))]
        inputs.append((words, rnd.randint(7, 14)))
    inputs.append((["x" * rnd.randint(1, 9) for _ in range(400)], 30))
    return inputs


# 6. Cache -------------------------------------------------------------------------------


def run_cache(capacity, ttl, operations):
    store, out = {}, []
    for time, kind, key, *rest in operations:
        for old in [k for k, (_, born) in store.items() if time - born >= ttl]:
            del store[old]
        if kind == "get":
            if key in store:
                store[key] = store.pop(key)
                out.append(store[key][0])
            else:
                out.append(None)
        elif kind == "put":
            if key in store:
                del store[key]
            elif len(store) >= capacity:
                if capacity == 0:
                    continue
                del store[next(iter(store))]
            store[key] = (rest[0], time)
        else:
            out.append(store.pop(key, (None,))[0])
    return out


def _cache_inputs() -> list[tuple]:
    rnd = random.Random(6)
    inputs = [(0, 5, [(0, "put", "a", 1), (1, "get", "a")])]
    for _ in range(60):
        time, operations = 0, []
        for _ in range(rnd.randint(5, 40)):
            time += rnd.randint(0, 3)
            kind = rnd.choice(["get", "get", "put", "put", "pop"])
            step = (time, kind, rnd.choice("abcde"))
            operations.append((*step, rnd.randint(1, 99)) if kind == "put" else step)
        inputs.append((rnd.randint(1, 4), rnd.randint(2, 9), operations))
    return inputs


# 7. Tilings -----------------------------------------------------------------------------


def tilings(grid):
    if not grid or not grid[0]:
        return 1
    height, width = len(grid), len(grid[0])
    states = {0: 1}
    for r in range(height):
        for c in range(width):
            following = {}
            for mask, ways in states.items():
                covered = mask & 1
                rest = mask >> 1
                if grid[r][c] == "#":
                    if not covered:
                        following[rest] = following.get(rest, 0) + ways
                    continue
                if covered:
                    following[rest] = following.get(rest, 0) + ways
                    continue
                if c + 1 < width and grid[r][c + 1] == "." and not rest & 1:
                    following[rest | 1] = following.get(rest | 1, 0) + ways
                if r + 1 < height and grid[r + 1][c] == ".":
                    down = rest | 1 << (width - 1)
                    following[down] = following.get(down, 0) + ways
            states = following
    return states.get(0, 0)


def _tiling_inputs() -> list[tuple]:
    rnd = random.Random(7)
    inputs = [([],), (["#"],), (["."],), ([".."],), (["...", "...", "..."],), (["." * 8] * 8,)]
    inputs += [(["." * 12] * 12,), (["." * 11] * 12,)]
    for _ in range(40):
        height, width = rnd.randint(1, 6), rnd.randint(1, 7)
        rows = ["".join(rnd.choice(".....#") for _ in range(width)) for _ in range(height)]
        inputs.append((rows,))
    return inputs


# 8. Schedule ----------------------------------------------------------------------------


def run_jobs(jobs, workers):
    names = {j["name"] for j in jobs}
    waiting = {j["name"]: j for j in jobs}
    if workers < 1 or len(names) != len(jobs):
        raise ValueError("jobs")
    if any(d not in names for j in jobs for d in j["after"]):
        raise ValueError("unknown job")
    finished, running, log, time = set(), [], [], 0
    free = list(range(workers))
    while waiting or running:
        ready = [j for j in waiting.values() if set(j["after"]) <= finished]
        ready.sort(key=lambda j: (-j["priority"], j["name"]))
        for job in ready[: len(free)]:
            worker = min(free)
            free.remove(worker)
            del waiting[job["name"]]
            running.append((time + job["hours"], worker, job["name"]))
            log.append((job["name"], worker, time, time + job["hours"]))
        if not running:
            raise ValueError("circular")
        time = min(end for end, _, _ in running)
        for end, worker, name in [r for r in running if r[0] == time]:
            finished.add(name)
            free.append(worker)
        running = [r for r in running if r[0] != time]
    return log


def _job_inputs() -> list[tuple]:
    rnd = random.Random(8)

    def job(name, hours, priority, after=()):
        return {"name": name, "hours": hours, "priority": priority, "after": list(after)}

    inputs: list[tuple] = [
        ([], 1), ([job("a", 1, 0)], 0), ([job("a", 1, 0, "b")], 1),
        ([job("a", 1, 0, "b"), job("b", 1, 0, "a")], 2), ([job("a", 1, 0), job("a", 2, 0)], 1),
    ]
    for _ in range(50):
        names = rnd.sample("abcdefghij", rnd.randint(1, 10))
        jobs = []
        for i, name in enumerate(names):
            after = rnd.sample(names[:i], rnd.randint(0, min(i, 2)))
            jobs.append(job(name, rnd.randint(1, 5), rnd.randint(0, 2), after))
        rnd.shuffle(jobs)
        inputs.append((jobs, rnd.randint(1, 3)))
    return inputs


def _task(name: str, spec: str, reference: Callable, inputs: list[tuple], imports: str = "") -> Task:
    return Task(
        id=f"coding-{name.replace('_', '-')}",
        family="coding",
        prompt=spec + RULES,
        check=against(name, reference, inputs),
        reference=as_reply(reference, imports=imports),
    )


TASKS = [
    _task(
        "evaluate",
        "Write `evaluate(text)`, which returns the value of an arithmetic expression as an "
        "integer, without eval or exec.\n"
        "- Numbers are runs of the digits 0-9. Spaces may stand between tokens and mean "
        "nothing, but `1 2` is malformed.\n"
        "- `+`, `-`, `*`, `/` and `%` associate to the left; the last three bind tighter than "
        "the first two. `/` and `%` round down as Python's `//` and `%` do.\n"
        "- `^` is a power. It associates to the right and binds tighter than anything else: "
        "`-2^2` is -4, and `2^3^2` is 512.\n"
        "- Any number of signs `+` or `-` may stand before a value, including after an "
        "operator: `2*-3`, `--5`, and `2^-1`, whose exponent is -1.\n"
        "- A negative exponent raises ValueError. Division or remainder by zero raises "
        "ZeroDivisionError. Anything malformed, the empty text included, raises ValueError.",
        evaluate,
        [(t,) for t in EVALUATE],
        imports="import re\n\n\n",
    ),
    _task(
        "next_run",
        "Write `next_run(expr, after)`, which returns when a cron schedule next fires.\n"
        "- `after` and the result are text such as `2026-12-25 10:00`. The result is strictly "
        "later than `after`.\n"
        "- `expr` has five fields separated by spaces: minute 0-59, hour 0-23, day of month "
        "1-31, month 1-12, weekday 0-6 where 0 is Sunday.\n"
        "- A field is a comma-separated list of parts. A part is `*`, a number, or a range "
        "`a-b`, and may end in a step `/n`, which takes every n-th value from the part's first. "
        "A single number with a step, such as `10/20`, runs from that number to the field's "
        "highest value.\n"
        "- If neither the day-of-month field nor the weekday field is exactly `*`, a day fits "
        "when either of the two fits. Otherwise a day must fit both.\n"
        "- Return None if the schedule never fires within the next 8 years.\n"
        "- Raise ValueError for a wrong number of fields, a value out of range, a range that "
        "runs backwards, a step of zero, or anything else malformed.",
        next_run,
        NEXT_RUN,
    ),
    _task(
        "parse_csv",
        "Write `parse_csv(text)`, without the csv module, which returns a list of rows, each a "
        "list of strings.\n"
        "- Fields are separated by commas and rows by `\\n` or `\\r\\n`. A `\\r` without `\\n` "
        "after it is an ordinary character. Spaces are kept.\n"
        "- One line break at the very end of the text ends the last row and starts no new one. "
        "Any other empty line is a row with one empty field. The empty text gives no rows.\n"
        "- A field whose first character is `\"` is quoted: it runs to the closing quote, may "
        "hold commas and line breaks, which are kept exactly, and writes a quote as two.\n"
        "- Raise ValueError if a quoted field never closes, if anything but a comma, a line "
        "break or the end of the text follows a closing quote, or if a quote appears inside a "
        "field that does not start with one.",
        parse_csv,
        [(t,) for t in CSV],
    ),
    _task(
        "matches",
        "Write `matches(pattern, path)`, without fnmatch, glob, pathlib or re, which says "
        "whether a whole path fits a pattern (True or False). Both are split at `/` into "
        "segments.\n"
        "- `?` is any one character of a segment, `*` any number of them, including none.\n"
        "- `[abc]`, `[a-z]` and mixtures such as `[abx-z]` are one character from the set; `[!` "
        "at the start means one character not in it. A `-` that is first or last stands for "
        "itself.\n"
        "- A pattern segment that is exactly `**` is any number of whole segments, including "
        "none, so `src/**` fits both `src` and `src/a/b`. Inside a longer segment, `**` is the "
        "same as `*`.\n"
        "- `{a,b}` is any one of the texts between the commas, one of which may be empty. "
        "Braces do not nest, but a pattern may hold several.\n"
        "- The empty path has one segment, which is empty. Patterns are always well formed.",
        matches,
        MATCHES,
    ),
    _task(
        "wrap",
        "Write `wrap(words, width)`, which breaks a list of words into lines and returns the "
        "lines as strings, words joined by single spaces.\n"
        "- Words keep their order, and no line is longer than `width` characters. Raise "
        "ValueError if a word alone is longer than that.\n"
        "- The cost of a line is the cube of its unused characters, except the last line, which "
        "costs nothing. Return the lines with the least total cost.\n"
        "- If several ways cost the same, return the one whose first line has more words; if "
        "those are equal too, the one whose second line has more words, and so on.\n"
        "- No words give no lines. It must handle 400 words in well under a second.",
        wrap,
        _wrap_inputs(),
    ),
    _task(
        "run_cache",
        "Write `run_cache(capacity, ttl, operations)`, which simulates a cache and returns the "
        "results of its lookups as a list.\n"
        "- `operations` is a list of tuples in time order: `(time, 'put', key, value)`, "
        "`(time, 'get', key)` or `(time, 'pop', key)`.\n"
        "- An entry expires `ttl` after its last put: it is gone from the moment "
        "`time - put_time >= ttl`. A get does not extend its life. Expired entries are removed "
        "before every operation and never take up room.\n"
        "- A put on a key already stored replaces its value and restarts its life. A put of a "
        "new key into a full cache first removes the least recently used entry; both get and "
        "put count as use.\n"
        "- A get adds the value, or None if the key is not stored, to the results. A pop does "
        "the same and removes the entry.\n"
        "- With capacity 0 nothing is ever stored.",
        run_cache,
        _cache_inputs(),
    ),
    _task(
        "tilings",
        "Write `tilings(grid)`, which returns in how many ways dominoes can cover all free "
        "cells of a grid exactly.\n"
        "- `grid` is a list of equally long strings: `.` is a free cell, `#` a blocked one.\n"
        "- A domino covers two free cells that share a side. Dominoes never overlap and never "
        "cover a blocked cell.\n"
        "- A grid without free cells, or without rows, can be covered in 1 way.\n"
        "- A 12 by 12 grid must take well under five seconds.",
        tilings,
        _tiling_inputs(),
    ),
    _task(
        "run_jobs",
        "Write `run_jobs(jobs, workers)`, which simulates workers doing jobs and returns the "
        "log as a list of tuples `(name, worker, start, end)` in the order the jobs start.\n"
        "- Each job is a dict with `name`, `hours` (at least 1), `priority` and `after`, a list "
        "of names of jobs that must have ended before it starts. Workers are numbered from 0.\n"
        "- Time starts at 0. Whenever at least one worker is free and at least one waiting job "
        "is ready, a job starts at once. Jobs that end at a moment count as ended before new "
        "ones are chosen at that moment.\n"
        "- Of several ready jobs the one with the highest priority starts first; equal "
        "priorities go by name. It takes the free worker with the lowest number.\n"
        "- Raise ValueError if there is no worker, if two jobs share a name, if `after` names an "
        "unknown job, or if jobs wait for each other in a circle.",
        run_jobs,
        _job_inputs(),
    ),
]
