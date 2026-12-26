"""Six questions over folders of made-up records, answered with tools that list, search and
read files. The folders are generated from fixed seeds and the answers computed from the
same data."""

from __future__ import annotations

import random

from project import read_lines
from task import ASK, Task, Tool, Workspace, exactly, members, names, number

FIRST = "Ada Bo Cem Dora Eva Finn Gus Hana Ivo Jun Kai Lena Mika Nora Omar Pia Quin Rosa Sami Tove".split()
LAST = "Berg Castro Dahl Evans Fuchs Grau Holm Ito Jansen Koch Lund Moss Novak Okoye Popov Roth".split()


class Records(Workspace):
    tools = (
        Tool("list_files", "List the files with their line counts.", {}),
        Tool(
            "search_files",
            "Find the lines, in every file or in one, that contain a text; upper and lower "
            "case count as the same. Shows at most 40 lines.",
            {"text": {"type": "string"}, "path": {"type": "string"}},
            ("text",),
        ),
        Tool(
            "read_file",
            "Read lines of a file. Reads 80 lines unless told otherwise, at most 300.",
            {
                "path": {"type": "string"},
                "start": {"type": "integer", "description": "First line, from 1"},
                "lines": {"type": "integer", "description": "How many lines"},
            },
            ("path",),
        ),
    )

    def __init__(self, files: dict[str, str]) -> None:
        self.files = files

    def call(self, name: str, arguments: dict) -> tuple[bool, str]:
        if name == "list_files":
            return True, "\n".join(
                f"{p} ({t.count(chr(10))} lines)" for p, t in sorted(self.files.items())
            )
        path = arguments.get("path", "").removeprefix("./")
        if (path or name == "read_file") and path not in self.files:
            return False, f"no file {path}; list_files shows the names"
        if name == "read_file":
            return True, read_lines(self.files[path], arguments)
        wanted = arguments["text"].lower()
        if not wanted.strip():
            return False, "give a text to search for"
        found = [
            f"{p}:{i}: {line}"
            for p, t in sorted(self.files.items())
            if not path or p == path
            for i, line in enumerate(t.splitlines(), 1)
            if wanted in line.lower()
        ]
        more = f"\n[{len(found) - 40} more lines]" if len(found) > 40 else ""
        return True, "\n".join(found[:40]) + more if found else "no line contains that text"


PROMPT = " Use the tools to look in the files." + ASK


def lines(rows: list[str]) -> str:
    return "\n".join(rows) + "\n"


# 1. Which invoices count, joined over three files ---------------------------------------


def invoices() -> tuple[dict[str, str], float]:
    rnd = random.Random(21)
    names = rnd.sample([f"{f} {l}" for f in FIRST for l in LAST], 24)
    offices = ["Oslo", "Bergen", "Turin", "Porto"]
    staff = [(f"E{100 + i}", n, rnd.choice(offices), rnd.choice(["manager", "clerk", "clerk"]))
             for i, n in enumerate(names)]
    suppliers = [(f"S{10 + i}", s, rnd.choice(["NO", "IT", "PT"]))
                 for i, s in enumerate("Arvo Brill Corda Delta Edda Falk Gemma Hydra".split())]
    rows, total = [], 0
    for i in range(170):
        supplier, person = rnd.choice(suppliers), rnd.choice(staff)
        month, cents = rnd.randint(1, 6), rnd.randint(900, 99900)
        status = rnd.choice(["paid", "paid", "paid", "cancelled"])
        rows.append(f"INV-{4000 + i},2026-{month:02d}-{rnd.randint(1, 28):02d},{supplier[0]},"
                    f"{person[0]},{cents // 100}.{cents % 100:02d},{status}")
        if (month == 3 and status == "paid" and person[2] == "Oslo" and person[3] == "manager"):
            total += cents
    files = {
        "staff.csv": lines(["id,name,office,role", *(",".join(s) for s in staff)]),
        "suppliers.csv": lines(["id,name,country", *(",".join(s) for s in suppliers)]),
        "invoices.csv": lines(["number,date,supplier,approved_by,amount,status", *rows]),
    }
    return files, total / 100


# 2. A chain of handovers ----------------------------------------------------------------


def handovers() -> tuple[dict[str, str], str, list[str]]:
    rnd = random.Random(22)
    places = rnd.sample(["the boat house", "the old mill", "locker 19", "the print shop", "gate C",
                         "the north store", "room 214", "the tram depot", "the greenhouse",
                         "the archive", "dock 7", "the workshop"], 12)
    people = rnd.sample(FIRST, 12)
    numbers = rnd.sample(range(100, 999), 40)
    chain = numbers[:8]
    files = {}
    for i, n in enumerate(chain):
        text = [f"Slip {n}", f"Signed by {people[i]}."]
        if i < 7:
            text.append(f"I left the case at {places[i]}. What happened next is on slip {chain[i + 1]}.")
        else:
            text.append(f"I took the case from there to {places[i]}, and it is still there.")
        files[f"slip-{n}.txt"] = lines(text)
    for n in numbers[8:]:
        other = rnd.choice(numbers[8:])
        files[f"slip-{n}.txt"] = lines([
            f"Slip {n}", f"Signed by {rnd.choice(people)}.",
            f"I left the crate at {rnd.choice(places)}. What happened next is on slip {other}.",
        ])
    files["index.txt"] = lines(["The case was handed over for the first time on slip "
                                f"{chain[0]}. The crates are a different matter."])
    return files, places[7], places


# 3. Rules changed by later rules --------------------------------------------------------


def policy() -> tuple[dict[str, str], float]:
    rnd = random.Random(23)
    topics = ["parking", "visitors", "badges", "printing", "plants", "lost property", "bicycles",
              "music", "kitchen use", "recycling", "post", "keys", "heating", "lighting", "lifts"]

    def filler(start: int, count: int) -> list[str]:
        return [f"{start + i}. On {rnd.choice(topics)}: requests go to the front desk at least "
                f"{rnd.randint(2, 9)} days ahead, and form {rnd.choice('ABCDEF')}"
                f"{rnd.randint(1, 40)} is kept for {rnd.randint(1, 7)} years." for i in range(count)]

    base = [
        "TRAVEL AND OFFICE RULES, in force from 1 January 2024", "", *filler(1, 24),
        "25. Staff on a work trip receive a meal allowance of 48.00 for each full day.",
        "26. A day on which a trip starts or ends is a half day and gives half the allowance.",
        "27. For each breakfast the hotel provides, 20 percent of the full-day allowance is taken off.",
        *filler(28, 22),
        "50. For trips abroad the full-day allowance is 1.5 times that of rule 25.",
        *filler(51, 20),
    ]
    files = {
        "rules-2024.txt": lines(base),
        "change-1.txt": lines(["CHANGE 1, in force from 1 July 2024", "", *filler(1, 14),
                               "15. In rule 25 the amount 48.00 becomes 52.00.", *filler(16, 9)]),
        "change-2.txt": lines(["CHANGE 2, in force from 1 March 2025", "", *filler(1, 8),
                               "9. Rule 26 no longer applies to the day a trip ends, which gives the "
                               "full allowance if the return is after 18:00 and nothing otherwise.",
                               *filler(10, 12)]),
        "change-3.txt": lines(["CHANGE 3, in force from 1 January 2026", "", *filler(1, 17),
                               "18. In rule 27 the share of 20 percent becomes 25 percent.",
                               "19. The factor of rule 50 becomes 1.25.", *filler(20, 6)]),
        "change-4.txt": lines(["CHANGE 4, in force from 1 June 2026", "", *filler(1, 11),
                               "12. In rule 25 as changed, 52.00 becomes 60.00.",
                               "13. Change 3, item 18 is withdrawn.", *filler(14, 9)]),
    }
    # Lisbon, 11 May (start) to 15 May 2026, back at 20:15; three hotel breakfasts.
    day = 52.00 * 1.25
    total = day / 2 + 3 * day + day - 3 * 0.25 * day
    return files, round(total, 2)


# 4. Overlapping outages -----------------------------------------------------------------


def outages() -> tuple[dict[str, str], int]:
    rnd = random.Random(24)
    services = ["login", "search", "billing", "mail", "maps"]
    events, spans, number_ = [], [], 700
    for _ in range(46):
        number_ += 1
        service = rnd.choice(services)
        day, start = rnd.choice([3, 3, 4, 5]), rnd.randint(0, 1300)
        length = rnd.randint(4, 120)
        severity = rnd.choice(["down", "down", "slow"])
        events.append((day, start, f"incident {number_} opened: {service} {severity}"))
        events.append((day, start + length, f"incident {number_} closed"))
        if service == "billing" and severity == "down" and day == 3:
            spans.append((start, start + length))
    # Two that overlap for certain, so adding up lengths is wrong.
    for start, length in ((610, 95), (660, 80)):
        number_ += 1
        events.append((3, start, f"incident {number_} opened: billing down"))
        events.append((3, start + length, f"incident {number_} closed"))
        spans.append((start, start + length))
    events.sort()
    down = {m for a, b in spans for m in range(a, b)}
    log = [f"2026-02-{d:02d} {m // 60:02d}:{m % 60:02d} {text}" for d, m, text in events]
    return {"status.log": lines(log)}, len(down)


# 5. Something the files do not say ------------------------------------------------------


def lease() -> dict[str, str]:
    rnd = random.Random(25)
    rooms = ["hall", "cellar", "attic", "garden", "garage", "laundry room", "stairs", "roof"]

    def filler(start: int, count: int) -> list[str]:
        return [f"{start + i}. The {rnd.choice(rooms)} is inspected every {rnd.randint(2, 24)} "
                f"months, and defects are put right within {rnd.randint(5, 60)} days."
                for i in range(count)]

    return {
        "lease.txt": lines([
            "LEASE of the shop at 14 Harbour Street", "", *filler(1, 18),
            "19. The rent is 2,450.00 a month, due on the third working day.",
            "20. The tenant pays a deposit of three months' rent.", *filler(21, 25),
            "46. The tenant may end the lease with four months' notice to the end of a quarter.",
            "47. The landlord returns the deposit within 60 days of the end of the lease.",
            *filler(48, 17),
        ]),
        "addendum.txt": lines([
            "ADDENDUM of 2 May 2025", "", *filler(1, 9),
            "10. The notice of clause 46 becomes six months.",
            "11. For late rent the tenant pays a reminder fee as agreed in the price list.",
            *filler(12, 8),
        ]),
        "price-list.txt": lines([
            "PRICE LIST", "", "Second key: 35.00", "Bicycle space: 12.00 a month",
            "Copy of the lease: 8.50", "Parking space: 95.00 a month",
        ]),
    }


# 6. Deliveries that break their orders --------------------------------------------------


def deliveries() -> tuple[dict[str, str], list[str]]:
    rnd = random.Random(26)
    parts = {f"P{20 + i}": (rnd.choice([5, 10, 12, 25]), rnd.randint(3, 9)) for i in range(14)}
    orders, notes, wrong = [], [], []
    for i in range(60):
        order, part = f"D-{310 + i}", rnd.choice(list(parts))
        box, days = parts[part]
        boxes, start = rnd.randint(1, 8), rnd.randint(1, 14)
        orders.append(f"{order},2026-09-{start:02d},{part},{box * boxes}")
        units, took = box * boxes, rnd.randint(1, days)
        fault = {7: "late", 19: "short", 33: "late", 41: "box", 52: "short"}.get(i)
        if fault == "late":
            took = days + rnd.randint(1, 2)
        elif fault == "short":
            units -= box
            boxes -= 1
        elif fault == "box":
            boxes += 1
        if fault:
            wrong.append(order)
        notes.append((start + took, f"2026-09-{start + took:02d} received {order}: {units} units in "
                                    f"{boxes} boxes"))
    notes.sort()
    return {
        "parts.csv": lines(["part,units_per_box,delivery_days",
                            *(f"{p},{b},{d}" for p, (b, d) in parts.items())]),
        "orders.csv": lines(["order,ordered_on,part,units", *orders]),
        "received.log": lines([n for _, n in notes]),
        "README.txt": lines([
            "An order is correct when it arrives at most `delivery_days` days after it was ordered,",
            "with exactly the ordered number of units, in exactly units / units_per_box boxes.",
        ]),
    }, wrong


_INVOICES, _TOTAL = invoices()
_SLIPS, _PLACE, _PLACES = handovers()
_POLICY, _ALLOWANCE = policy()
_LOG, _MINUTES = outages()
_LEASE = lease()
_DELIVERIES, _WRONG = deliveries()

TASKS = [
    Task(
        id="record-invoices",
        family="record",
        prompt="What is the total amount of all paid invoices dated March 2026 that were approved "
        "by a manager of the Oslo office?" + PROMPT,
        check=number(_TOTAL),
        reference=f"ANSWER: {_TOTAL:.2f}",
        workspace=lambda: Records(_INVOICES),
    ),
    Task(
        id="record-handovers",
        family="record",
        prompt="Where is the case now? index.txt says where its story starts." + PROMPT,
        check=names(_PLACE, _PLACES),
        reference=f"ANSWER: {_PLACE}",
        workspace=lambda: Records(_SLIPS),
        notes="Followed slip by slip this takes eight rounds; a search for the case finds them at once.",
    ),
    Task(
        id="record-policy",
        family="record",
        prompt="Kim lives in Norway and went to Lisbon for work, leaving on Monday 11 May 2026 and "
        "coming back on Friday 15 May 2026 at 20:15. The hotel provided three breakfasts. Under the "
        "rules in force during that trip, how much meal allowance does Kim receive in total?"
        + PROMPT,
        check=number(_ALLOWANCE),
        reference=f"ANSWER: {_ALLOWANCE:.2f}",
        workspace=lambda: Records(_POLICY),
    ),
    Task(
        id="record-outages",
        family="record",
        prompt="On 3 February 2026, for how many minutes in all was the billing service down? Count "
        "minutes covered by several incidents once, and do not count incidents where it was only "
        "slow." + PROMPT,
        check=number(_MINUTES),
        reference=f"ANSWER: {_MINUTES} minutes",
        workspace=lambda: Records(_LOG),
    ),
    Task(
        id="record-lease",
        family="record",
        prompt="How much is the reminder fee for late rent? If the files do not say, answer NOT "
        "STATED." + PROMPT,
        check=exactly("not stated"),
        reference="ANSWER: NOT STATED",
        workspace=lambda: Records(_LEASE),
    ),
    Task(
        id="record-deliveries",
        family="record",
        prompt="Which orders were not delivered correctly? README.txt says what correct means. List "
        "their numbers, separated by commas." + PROMPT,
        check=members(_WRONG),
        reference="ANSWER: " + ", ".join(_WRONG),
        workspace=lambda: Records(_DELIVERIES),
    ),
]
