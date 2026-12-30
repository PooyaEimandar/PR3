"""Six small Python projects to repair or extend with tools. A README holds the rules, the
visible tests show some of them failing, and hidden tests check all of them on the files
the model leaves behind, with the original tests put back."""

from __future__ import annotations

import json
import subprocess
import tempfile
from pathlib import Path

import sandbox
from task import Task, Tool, Workspace

SUITE = """
import io, unittest
suite = unittest.defaultTestLoader.discover('.', pattern={pattern!r})
out = io.StringIO()
result = unittest.TextTestRunner(stream=out, verbosity=0).run(suite)
print(out.getvalue())
print(result.testsRun, 'tests,', len(result.failures) + len(result.errors), 'failed')
if result.testsRun and result.wasSuccessful():
    done()
"""


class Project(Workspace):
    tools = (
        Tool("list_files", "List the project's files with their line counts.", {}),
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
        Tool(
            "replace_text",
            "Replace a piece of a file. `old` must match the file exactly and only once.",
            {
                "path": {"type": "string"},
                "old": {"type": "string"},
                "new": {"type": "string"},
            },
            ("path", "old", "new"),
            changes=True,
        ),
        Tool(
            "write_file",
            "Create a file or replace its whole contents.",
            {"path": {"type": "string"}, "content": {"type": "string"}},
            ("path", "content"),
            changes=True,
        ),
        Tool("run_tests", "Run the project's tests and show the failures.", {}),
    )

    def __init__(self, files: dict[str, str]) -> None:
        self.files = dict(files)

    def call(self, name: str, arguments: dict) -> tuple[bool, str]:
        if name == "list_files":
            return True, "\n".join(
                f"{path} ({text.count(chr(10))} lines)" for path, text in sorted(self.files.items())
            )
        if name == "run_tests":
            passed, output = sandbox.run(self.files, SUITE.format(pattern="test_*.py"))
            return True, ("All tests pass.\n" if passed else "Tests fail.\n") + output
        path = arguments["path"].removeprefix("./")
        if name == "write_file":
            if not path or path.startswith("/") or ".." in path.split("/"):
                return False, "the path must stay inside the project"
            self.files[path] = arguments["content"]
            return True, f"Wrote {path}."
        if path not in self.files:
            return False, f"no file {path}; the files are: {', '.join(sorted(self.files))}"
        text = self.files[path]
        if name == "read_file":
            return True, read_lines(text, arguments)
        count = text.count(arguments["old"]) if arguments["old"] else 0
        if count != 1:
            return False, f"`old` occurs {count} times in {path}, not once; nothing changed"
        self.files[path] = text.replace(arguments["old"], arguments["new"])
        return True, f"Changed {path}."


class Ability(Project):
    """The same files in a folder, with the Programming ability's own tools: its copy of the
    folder, its box and its check, as the app runs them."""

    def __init__(self, files: dict[str, str], helper: Path) -> None:
        super().__init__(files)
        self.folder = tempfile.TemporaryDirectory()
        self.mine = Path(self.folder.name) / "mine"
        for path, text in files.items():
            (self.mine / path).parent.mkdir(parents=True, exist_ok=True)
            (self.mine / path).write_text(text, encoding="utf-8")
        self.process = subprocess.Popen(
            [str(helper), self.folder.name],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )
        self.tools = tuple(
            Tool(
                t["name"],
                t["description"],
                t["parameters"]["properties"],
                tuple(t["parameters"]["required"]),
                changes=t["changes"],
            )
            for t in self.receive()["tools"]
        )

    def receive(self) -> dict:
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError("the helper with the ability's tools ended")
        return json.loads(line)

    def ask(self, request: dict) -> tuple[bool, str]:
        self.process.stdin.write(json.dumps(request) + "\n")
        self.process.stdin.flush()
        said = self.receive()
        return said["success"], said["output"]

    def call(self, name: str, arguments: dict) -> tuple[bool, str]:
        return self.ask({"name": name, "arguments": arguments})

    def apply(self) -> None:
        """What the user gets by applying the changes."""
        done, said = self.ask({"apply": True})
        if not done:
            raise RuntimeError(said)
        self.files = {
            str(p.relative_to(self.mine)): p.read_text(encoding="utf-8")
            for p in sorted(self.mine.rglob("*"))
            if p.is_file()
        }

    def close(self) -> None:
        self.process.stdin.close()
        self.process.wait(30)
        self.process.stdout.close()
        self.folder.cleanup()


def read_lines(text: str, arguments: dict) -> str:
    lines = text.splitlines()
    start = max(1, int(arguments.get("start", 1)))
    count = min(300, max(1, int(arguments.get("lines", 80))))
    chosen = lines[start - 1 : start - 1 + count]
    end = start - 1 + len(chosen)
    more = f"\n[lines {start}-{end} of {len(lines)}]"
    return "\n".join(chosen) + more


def hidden(files: dict[str, str], tests: str):
    """Runs `tests` and the original visible tests on what the model left."""
    originals = {p: t for p, t in files.items() if p.startswith("test_")}

    def check(_: str, workspace: Workspace | None) -> str | None:
        assert isinstance(workspace, Project)
        left = {p: t for p, t in workspace.files.items() if not p.startswith("test_")}
        final = {**left, **originals, "test_hidden.py": tests}
        passed, output = sandbox.run(final, SUITE.format(pattern="test_*.py"), 15)
        return None if passed else output[-900:] or "failed without output"

    return check


PROMPT = (
    "\n\nThe project's README.md holds its rules, and its tests show only some of them. Use the "
    "tools to read the files, change the code and run the tests. Do not change the tests. "
    "Finish when the code follows every rule in the README, and then say in one or two "
    "sentences what you changed."
)

# 1. One wrong comparison and one wrong rounding, in one short file ----------------------

STOCK = {
    "README.md": """\
# Stock
`order_for(item)` says how many units to order.
- Nothing is ordered while the stock is above the item's `minimum`. At the minimum or
  below, an order is due.
- An order brings the stock up to at least `target`.
- Suppliers sell whole packs of `pack` units, so the order is the smallest number of whole
  packs that reaches the target.
""",
    "stock.py": '''\
"""Reordering."""


def order_for(item):
    """Units to order of `item`: a dict with stock, minimum, target and pack."""
    if item["stock"] >= item["minimum"]:
        return 0
    missing = item["target"] - item["stock"]
    packs = missing // item["pack"]
    return packs * item["pack"]
''',
    "test_stock.py": """\
import unittest
from stock import order_for


class Orders(unittest.TestCase):
    def test_full_shelf(self):
        self.assertEqual(order_for(dict(stock=9, minimum=5, target=20, pack=6)), 0)

    def test_at_the_minimum(self):
        self.assertEqual(order_for(dict(stock=5, minimum=5, target=20, pack=5)), 15)
""",
}
STOCK_HIDDEN = """\
import unittest
from stock import order_for


class Hidden(unittest.TestCase):
    def test_all(self):
        for stock in range(0, 30):
            for pack in (1, 4, 6, 7):
                got = order_for(dict(stock=stock, minimum=8, target=25, pack=pack))
                want = 0 if stock > 8 else -(-(25 - stock) // pack) * pack
                self.assertEqual(got, want, (stock, pack))
"""
STOCK_FIX = {
    "stock.py": STOCK["stock.py"]
    .replace('item["stock"] >= item', 'item["stock"] > item')
    .replace('missing // item["pack"]', '-(-missing // item["pack"])')
}

# 2. A ledger with four broken rules over three files ------------------------------------

LEDGER = {
    "README.md": """\
# Ledger
Amounts are whole cents everywhere inside the program.

## Money (`money.py`)
- `parse("12.5")` is 1250 and `parse("-0.50")` is -50. A comma between thousands is
  allowed: `parse("1,234.56")` is 123456.
- More than two decimals, or text that is no amount, raises ValueError.
- `show(-5)` is `-0.05` and `show(123456)` is `1,234.56`.

## Accounts (`ledger.py`)
- `open(name, limit=0)` adds an account; a second one with the same name raises ValueError.
  `limit` is how far below zero its balance may go, in cents.
- `transfer(day, source, target, cents, note="")` moves money. The amount must be positive
  and the accounts different and known, else ValueError.
- A transfer the source cannot afford raises `Refused`. A transfer that raises anything
  leaves every account and the history as they were.

## Statements (`statement.py`)
- `statement(ledger, name)` lists the account's transfers by day, and transfers of one day
  in the order they were made.
- Each line is `day  amount  balance  note`, two spaces between fields, with the amount
  negative when money left the account, the balance after that line, and no spaces at the
  end of a line when there is no note.
""",
    "money.py": '''\
"""Amounts of money as whole cents."""


def parse(text):
    """The cents in `text`, such as "1,234.56"."""
    text = text.strip().replace(",", "")
    whole, _, part = text.partition(".")
    if not whole.lstrip("-").isdigit() or (part and not part.isdigit()):
        raise ValueError(f"not an amount: {text!r}")
    return int(whole) * 100 + int(part.ljust(2, "0")[:2] or 0)


def show(cents):
    """The text for `cents`, such as 1,234.56."""
    return f"{cents // 100:,}.{cents % 100:02d}"
''',
    "ledger.py": '''\
"""Accounts and the transfers between them."""

from dataclasses import dataclass


class Refused(Exception):
    """The source account cannot afford the transfer."""


@dataclass
class Transfer:
    day: str
    source: str
    target: str
    cents: int
    note: str


class Ledger:
    def __init__(self):
        self.balances = {}
        self.limits = {}
        self.history = []

    def open(self, name, limit=0):
        self.balances[name] = 0
        self.limits[name] = limit

    def deposit(self, name, cents):
        """Starting money; not part of the history."""
        self.balances[name] += cents

    def transfer(self, day, source, target, cents, note=""):
        self.history.append(Transfer(day, source, target, cents, note))
        self.balances[source] -= cents
        if self.balances[source] < self.limits[source]:
            raise Refused(f"{source} cannot pay {cents}")
        self.balances[target] += cents
''',
    "statement.py": '''\
"""Account statements."""

from money import show


def statement(ledger, name):
    """The lines of an account's statement."""
    lines = []
    balance = 0
    for t in sorted(ledger.history, key=lambda t: (t.day, t.cents)):
        if name not in (t.source, t.target):
            continue
        change = t.cents if t.target == name else -t.cents
        lines.append(f"{t.day}  {show(change)}  {show(balance)}  {t.note}")
        balance += change
    return lines
''',
    "test_ledger.py": """\
import unittest
from ledger import Ledger, Refused
from money import parse, show
from statement import statement


class LedgerTests(unittest.TestCase):
    def setUp(self):
        self.ledger = Ledger()
        self.ledger.open("cash")
        self.ledger.open("shop", limit=5000)

    def test_amounts(self):
        self.assertEqual(parse("12.5"), 1250)
        self.assertEqual(parse("-0.50"), -50)
        self.assertEqual(show(123456), "1,234.56")

    def test_a_shop_may_go_below_zero(self):
        self.ledger.transfer("2026-01-02", "shop", "cash", 5000)
        self.assertEqual(self.ledger.balances, {"cash": 5000, "shop": -5000})

    def test_a_refused_transfer_changes_nothing(self):
        with self.assertRaises(Refused):
            self.ledger.transfer("2026-01-02", "cash", "shop", 1)
        self.assertEqual(self.ledger.balances, {"cash": 0, "shop": 0})

    def test_statement(self):
        self.ledger.transfer("2026-01-02", "shop", "cash", 300, "float")
        self.assertEqual(statement(self.ledger, "cash"), ["2026-01-02  3.00  3.00  float"])
""",
}
LEDGER_HIDDEN = """\
import copy, unittest
from ledger import Ledger, Refused
from money import parse, show
from statement import statement


class Hidden(unittest.TestCase):
    def ledger(self):
        l = Ledger()
        l.open("a")
        l.open("b", limit=1000)
        return l

    def test_parse(self):
        for text, cents in {"0": 0, "-1.05": -105, "1,234.56": 123456, "-0.05": -5, "7": 700,
                            "-3": -300, "0.5": 50}.items():
            self.assertEqual(parse(text), cents, text)
        for text in ("1.234", "abc", "", "1.2.3", "--1", "1.-5", "-", "1.x"):
            with self.assertRaises(ValueError, msg=text):
                parse(text)

    def test_show(self):
        for cents, text in {-5: "-0.05", -100: "-1.00", 0: "0.00", -123456: "-1,234.56",
                            99: "0.99"}.items():
            self.assertEqual(show(cents), text)

    def test_open_twice(self):
        l = self.ledger()
        with self.assertRaises(ValueError):
            l.open("a")

    def test_bad_transfers_change_nothing(self):
        l = self.ledger()
        l.transfer("2026-01-01", "b", "a", 400)
        before = copy.deepcopy((l.balances, l.limits, l.history))
        for source, target, cents, error in [
            ("a", "b", 401, Refused), ("b", "a", 601, Refused), ("a", "a", 1, ValueError),
            ("a", "b", 0, ValueError), ("a", "b", -5, ValueError), ("a", "zz", 5, ValueError),
            ("zz", "a", 5, ValueError),
        ]:
            with self.assertRaises(error, msg=(source, target, cents)):
                l.transfer("2026-01-02", source, target, cents)
            self.assertEqual((l.balances, l.limits, l.history), before)
        l.transfer("2026-01-02", "b", "a", 600)
        self.assertEqual(l.balances["b"], -1000)

    def test_statement(self):
        l = self.ledger()
        l.transfer("2026-01-05", "b", "a", 500, "late")
        l.transfer("2026-01-02", "b", "a", 300, "big")
        l.transfer("2026-01-02", "a", "b", 100)
        self.assertEqual(statement(l, "a"), [
            "2026-01-02  3.00  3.00  big", "2026-01-02  -1.00  2.00", "2026-01-05  5.00  7.00  late",
        ])
        self.assertEqual(statement(l, "b")[-1], "2026-01-05  -5.00  -7.00  late")
"""
LEDGER_FIX = {
    "money.py": '''\
import re


def parse(text):
    text = text.strip()
    if not re.fullmatch(r"-?(\\d+|\\d{1,3}(,\\d{3})+)(\\.\\d{1,2})?", text):
        raise ValueError(f"not an amount: {text!r}")
    sign = -1 if text.startswith("-") else 1
    whole, _, part = text.lstrip("-").replace(",", "").partition(".")
    return sign * (int(whole) * 100 + int(part.ljust(2, "0") or 0))


def show(cents):
    sign = "-" if cents < 0 else ""
    return f"{sign}{abs(cents) // 100:,}.{abs(cents) % 100:02d}"
''',
    "ledger.py": LEDGER["ledger.py"]
    .replace(
        "        self.balances[name] = 0\n",
        '        if name in self.balances:\n            raise ValueError("open")\n'
        "        self.balances[name] = 0\n",
    )
    .replace(
        "        self.history.append(Transfer(day, source, target, cents, note))\n"
        "        self.balances[source] -= cents\n"
        "        if self.balances[source] < self.limits[source]:\n",
        "        known = source in self.balances and target in self.balances\n"
        "        if cents <= 0 or source == target or not known:\n"
        '            raise ValueError("transfer")\n'
        "        if self.balances[source] - cents < -self.limits[source]:\n",
    )
    .replace(
        "        self.balances[target] += cents\n",
        "        self.history.append(Transfer(day, source, target, cents, note))\n"
        "        self.balances[source] -= cents\n        self.balances[target] += cents\n",
    ),
    "statement.py": LEDGER["statement.py"]
    .replace("(t.day, t.cents)", "t.day")
    .replace(
        '        lines.append(f"{t.day}  {show(change)}  {show(balance)}  {t.note}")\n'
        "        balance += change\n",
        "        balance += change\n"
        '        lines.append(f"{t.day}  {show(change)}  {show(balance)}  {t.note}".rstrip())\n',
    ),
}

# 3. A template language to extend -------------------------------------------------------

TEMPLATE = {
    "README.md": """\
# Templates
`render(text, values)` fills in a template.
- `{{ name }}` becomes the value as text. Names may have dots: `{{ user.name }}` looks up
  `name` in the dict `user`. A missing name is the empty text.
- `{{ name | upper }}` passes the value through a filter. Filters are `upper`, `lower` and
  `trim`, and several may follow each other. An unknown filter raises TemplateError.
- `{% if name %}...{% endif %}` keeps its content when the value is truthy.
  `{% if not name %}` turns the test around.
- `{% else %}` may split an `if` into the part for true and the part for false.
- `{% for item in name %}...{% endfor %}` repeats its content for each element. A missing
  name is an empty list. `{{ loop.index }}` counts from 1 and `{{ loop.last }}` is `True` in
  the last round. In nested loops `loop` is the inner one, and after an inner loop ends the
  outer one's `loop` and `item` are back.
- `{% empty %}` may split a `for`: its second part is used once if there are no elements.
- Blocks nest to any depth. A block that is not closed, a stray `else`, `empty`, `endif` or
  `endfor`, a second `else` or `empty` in one block, or an unknown tag raises TemplateError.

What works today: names, dots, and plain `if`. Everything else above is to be added.
""",
    "errors.py": '''\
class TemplateError(Exception):
    """The template is wrong."""
''',
    "lexer.py": '''\
"""Cuts a template into tokens."""

import re

TOKEN = re.compile(r"({{.*?}}|{%.*?%})", re.DOTALL)


def tokens(text):
    """Yields ("text", s), ("name", s) and ("tag", s)."""
    for part in TOKEN.split(text):
        if part.startswith("{{"):
            yield "name", part[2:-2].strip()
        elif part.startswith("{%"):
            yield "tag", part[2:-2].strip()
        elif part:
            yield "text", part
''',
    "parser.py": '''\
"""Builds a tree of nodes from tokens."""

from errors import TemplateError
from lexer import tokens


def parse(text):
    stream = iter(tokens(text))
    return _block(stream, None)


def _block(stream, end):
    nodes = []
    for kind, value in stream:
        if kind != "tag":
            nodes.append((kind, value))
        elif value == end:
            return nodes
        elif value.startswith("if "):
            nodes.append(("if", value[3:].strip(), _block(stream, "endif")))
        else:
            raise TemplateError(f"unexpected tag {value}")
    return nodes
''',
    "render.py": '''\
"""Renders templates."""

from parser import parse


def render(text, values):
    return _nodes(parse(text), values)


def _nodes(nodes, values):
    out = []
    for node in nodes:
        if node[0] == "text":
            out.append(node[1])
        elif node[0] == "name":
            out.append(str(_look_up(node[1], values)))
        elif node[0] == "if" and _look_up(node[1], values):
            out.append(_nodes(node[2], values))
    return "".join(out)


def _look_up(name, values):
    for part in name.split("."):
        if not isinstance(values, dict) or part not in values:
            return ""
        values = values[part]
    return values
''',
    "test_render.py": """\
import unittest
from render import render


class Rendering(unittest.TestCase):
    def test_names(self):
        self.assertEqual(render("Hi {{ user.name }}!", {"user": {"name": "Ada"}}), "Hi Ada!")

    def test_if(self):
        self.assertEqual(render("{% if a %}x{% endif %}", {"a": 1}), "x")

    def test_else(self):
        self.assertEqual(render("{% if a %}x{% else %}y{% endif %}", {}), "y")

    def test_for(self):
        text = "{% for n in names %}{{ loop.index }}{{ n | upper }} {% endfor %}"
        self.assertEqual(render(text, {"names": ["a", "b"]}), "1A 2B ")
""",
}
TEMPLATE_HIDDEN = """\
import unittest
from errors import TemplateError
from render import render


class Hidden(unittest.TestCase):
    def same(self, text, values, want):
        self.assertEqual(render(text, values), want, text)

    def test_filters(self):
        self.same("[{{ a | trim | upper }}]", {"a": " x "}, "[X]")
        self.same("{{ a|lower }}{{ b }}", {"a": "QQ", "b": 0}, "qq0")
        with self.assertRaises(TemplateError):
            render("{{ a | nope }}", {"a": "x"})

    def test_if(self):
        self.same("{% if not a %}1{% else %}2{% endif %}", {"a": []}, "1")
        self.same("{% if not a %}1{% else %}2{% endif %}", {"a": 3}, "2")
        text = "{% if a %}{% if b %}1{% else %}2{% endif %}{% else %}3{% endif %}"
        for a, b, want in ((1, 1, "1"), (1, 0, "2"), (0, 1, "3")):
            self.same(text, {"a": a, "b": b}, want)

    def test_for(self):
        self.same("{% for x in l %}{{ x }}{% empty %}none{% endfor %}", {"l": []}, "none")
        self.same("{% for x in l %}{{ x }}{% empty %}none{% endfor %}", {}, "none")
        self.same("{% for x in l %}{{ x }}{% endfor %}", {}, "")
        self.same("{% for x in l %}{{ x }}{% if not loop.last %}, {% endif %}{% endfor %}",
                  {"l": [1, 2, 3]}, "1, 2, 3")
        self.same("{% for r in rows %}{% for c in r.cells %}{{ loop.index }}{{ c }}{% endfor %}"
                  "/{{ loop.index }}{{ loop.last }};{% endfor %}",
                  {"rows": [{"cells": "ab"}, {"cells": "c"}]}, "1a2b/1False;1c/2True;")
        self.same("{% for x in l %}{% for x in m %}{{ x }}{% endfor %}{{ x }}{% endfor %}{{ x }}",
                  {"l": [1, 2], "m": [9], "x": "out"}, "9192out")
        self.same("{% for x in l %}{% for y in x %}{{ y }}{% empty %}-{% endfor %}{% endfor %}",
                  {"l": [[1], [], [2, 3]]}, "1-23")

    def test_values_are_left_alone(self):
        values = {"l": [1], "x": 5}
        render("{% for x in l %}{{ x }}{% endfor %}", values)
        self.assertEqual(values, {"l": [1], "x": 5})

    def test_errors(self):
        for text in ("{% if a %}x", "{% for x in l %}x", "{% else %}", "{% empty %}", "{% endif %}",
                     "{% endfor %}", "{% if a %}{% else %}{% else %}{% endif %}",
                     "{% for x in l %}{% empty %}{% empty %}{% endfor %}", "{% what %}",
                     "{% if a %}{% endfor %}", "{% for x in l %}{% else %}{% endfor %}",
                     "{% if a %}{% empty %}{% endif %}"):
            with self.assertRaises(TemplateError, msg=text):
                render(text, {"a": 1, "l": [1]})
"""
TEMPLATE_FIX = {
    "parser.py": '''\
from errors import TemplateError
from lexer import tokens


def parse(text):
    nodes, _ = _block(iter(tokens(text)), ())
    return nodes


def _block(stream, ends):
    nodes = []
    for kind, value in stream:
        if kind != "tag":
            nodes.append((kind, value))
        elif value in ends:
            return nodes, value
        elif value.startswith("if "):
            nodes.append(("if", value[3:].strip(), *_two(stream, "else", "endif")))
        elif value.startswith("for ") and len(value.split()) == 4 and value.split()[2] == "in":
            _, item, _, name = value.split()
            nodes.append(("for", item, name, *_two(stream, "empty", "endfor")))
        else:
            raise TemplateError(f"unexpected tag {value}")
    if ends:
        raise TemplateError("a block is not closed")
    return nodes, None


def _two(stream, middle, end):
    first, stop = _block(stream, (middle, end))
    second = _block(stream, (end,))[0] if stop == middle else []
    return first, second
''',
    "render.py": '''\
from errors import TemplateError
from parser import parse

FILTERS = {"upper": str.upper, "lower": str.lower, "trim": str.strip}


def render(text, values):
    return _nodes(parse(text), values)


def _nodes(nodes, values):
    out = []
    for node in nodes:
        if node[0] == "text":
            out.append(node[1])
        elif node[0] == "name":
            name, *filters = [p.strip() for p in node[1].split("|")]
            text = str(_look_up(name, values))
            for f in filters:
                if f not in FILTERS:
                    raise TemplateError(f"unknown filter {f}")
                text = FILTERS[f](text)
            out.append(text)
        elif node[0] == "if":
            name = node[1]
            wanted = not name.startswith("not ")
            true = bool(_look_up(name.removeprefix("not ").strip(), values))
            out.append(_nodes(node[2] if true == wanted else node[3], values))
        else:
            _, item, name, body, empty = node
            elements = list(_look_up(name, values) or [])
            for i, element in enumerate(elements, 1):
                loop = {"index": i, "last": i == len(elements)}
                out.append(_nodes(body, {**values, item: element, "loop": loop}))
            if not elements:
                out.append(_nodes(empty, values))
    return "".join(out)


def _look_up(name, values):
    for part in name.split("."):
        if not isinstance(values, dict) or part not in values:
            return ""
        values = values[part]
    return values
''',
}

# 4. Repeating dates ---------------------------------------------------------------------

DATES = {
    "README.md": """\
# Repeating events
`occurrences(event, first, last)` lists the dates of an event from `first` to `last`, both
included, in order and without duplicates. An event is a dict:
- `start`: its first date. Nothing happens before it.
- `every`: `"day"`, `"week"`, `"month"` or `"year"`, and `step` (default 1): every step-th one.
- `weekdays`: only for `"week"`, a list of 0 (Monday) to 6. Weeks run Monday to Sunday, and
  every step-th week counts from the week of `start`. Without it, the weekday of `start`.
- A monthly or yearly event falls on the start's day of the month, or on the month's last
  day if the month is shorter. January 31 is followed by February 28 and then March 31.
- `until`: no date after it; the date itself still counts.
- `count`: at most this many dates in all, counted from `start`, also those before `first`
  and those skipped.
- `skip`: dates left out.
""",
    "events.py": '''\
"""Dates of repeating events."""

from datetime import timedelta

from months import add_months


def occurrences(event, first, last):
    """The event's dates from `first` to `last`."""
    found = []
    for date in dates(event):
        if date > last:
            break
        if "until" in event and date >= event["until"]:
            break
        if "count" in event and len(found) >= event["count"]:
            break
        if date in event.get("skip", ()):
            continue
        if date >= first:
            found.append(date)
    return found


def dates(event):
    """All dates of the event from its start on, without an end."""
    date = event["start"]
    step = event.get("step", 1)
    while True:
        yield date
        if event["every"] == "day":
            date += timedelta(days=step)
        elif event["every"] == "week":
            date += timedelta(weeks=step)
        elif event["every"] == "month":
            date = add_months(date, step)
        else:
            date = add_months(date, 12 * step)
''',
    "months.py": '''\
"""Months."""

import calendar


def add_months(date, months):
    """The same day `months` later, or that month's last day if it is shorter."""
    index = date.year * 12 + date.month - 1 + months
    year, month = divmod(index, 12)
    last = calendar.monthrange(year, month + 1)[1]
    return date.replace(year=year, month=month + 1, day=min(date.day, last))
''',
    "test_events.py": """\
import unittest
from datetime import date
from events import occurrences

JAN, DEC = date(2027, 1, 1), date(2027, 12, 31)


class Occurrences(unittest.TestCase):
    def test_daily(self):
        event = dict(start=date(2027, 1, 30), every="day", step=2, count=3)
        self.assertEqual(occurrences(event, JAN, DEC),
                         [date(2027, 1, 30), date(2027, 2, 1), date(2027, 2, 3)])

    def test_end_of_month(self):
        event = dict(start=date(2027, 1, 31), every="month", count=3)
        self.assertEqual(occurrences(event, JAN, DEC),
                         [date(2027, 1, 31), date(2027, 2, 28), date(2027, 3, 31)])

    def test_weekdays(self):
        event = dict(start=date(2027, 1, 6), every="week", weekdays=[0, 2], count=3)
        self.assertEqual(occurrences(event, JAN, DEC),
                         [date(2027, 1, 6), date(2027, 1, 11), date(2027, 1, 13)])
""",
}
DATES_HIDDEN = """\
import unittest
from datetime import date as d
from events import occurrences


class Hidden(unittest.TestCase):
    def same(self, event, first, last, want):
        self.assertEqual(occurrences(event, first, last), want, event)

    def test_until_counts(self):
        self.same(dict(start=d(2027, 5, 1), every="day", until=d(2027, 5, 3)), d(2027, 1, 1),
                  d(2027, 12, 31), [d(2027, 5, 1), d(2027, 5, 2), d(2027, 5, 3)])

    def test_count_includes_earlier_and_skipped(self):
        event = dict(start=d(2027, 5, 1), every="day", count=5, skip=[d(2027, 5, 4)])
        self.same(event, d(2027, 5, 3), d(2027, 12, 31), [d(2027, 5, 3), d(2027, 5, 5)])

    def test_leap_years(self):
        event = dict(start=d(2024, 2, 29), every="year")
        self.same(event, d(2025, 1, 1), d(2028, 12, 31),
                  [d(2025, 2, 28), d(2026, 2, 28), d(2027, 2, 28), d(2028, 2, 29)])

    def test_every_second_month(self):
        event = dict(start=d(2026, 12, 31), every="month", step=2)
        self.same(event, d(2027, 1, 1), d(2027, 8, 31),
                  [d(2027, 2, 28), d(2027, 4, 30), d(2027, 6, 30), d(2027, 8, 31)])

    def test_second_weeks(self):
        event = dict(start=d(2027, 1, 7), every="week", step=2, weekdays=[4, 0, 3, 0])
        self.same(event, d(2027, 1, 1), d(2027, 2, 4),
                  [d(2027, 1, 7), d(2027, 1, 8), d(2027, 1, 18), d(2027, 1, 21), d(2027, 1, 22),
                   d(2027, 2, 1), d(2027, 2, 4)])

    def test_start_need_not_be_a_listed_weekday(self):
        event = dict(start=d(2027, 1, 6), every="week", weekdays=[1], count=2)
        self.same(event, d(2027, 1, 1), d(2027, 12, 31), [d(2027, 1, 12), d(2027, 1, 19)])

    def test_plain_week(self):
        event = dict(start=d(2027, 1, 6), every="week", step=3, count=2)
        self.same(event, d(2027, 1, 1), d(2027, 12, 31), [d(2027, 1, 6), d(2027, 1, 27)])

    def test_nothing_in_range(self):
        self.same(dict(start=d(2027, 5, 1), every="day"), d(2027, 1, 1), d(2027, 4, 30), [])
"""
DATES_FIX = {
    "events.py": '''\
from datetime import timedelta
from itertools import count

from months import add_months


def occurrences(event, first, last):
    found = []
    for made, date in enumerate(dates(event)):
        if date > last or ("until" in event and date > event["until"]):
            break
        if "count" in event and made >= event["count"]:
            break
        if date >= first and date not in event.get("skip", ()):
            found.append(date)
    return found


def dates(event):
    start = event["start"]
    step = event.get("step", 1)
    if event["every"] == "week":
        monday = start - timedelta(days=start.weekday())
        days = sorted(set(event.get("weekdays", [start.weekday()])))
        for i in count():
            for day in days:
                date = monday + timedelta(weeks=i * step, days=day)
                if date >= start:
                    yield date
    for i in count():
        if event["every"] == "day":
            yield start + timedelta(days=i * step)
        else:
            yield add_months(start, i * step * (12 if event["every"] == "year" else 1))
'''
}

# 5. Layered settings --------------------------------------------------------------------

SETTINGS = {
    "README.md": """\
# Settings
`load(defaults, files, environment)` merges settings and returns a new dict. Later sources
win: first `defaults`, then each dict in `files` in order, then `environment`. None of the
arguments is ever changed.
- Dicts merge key by key at every depth. Any other value replaces the one before it.
- A list replaces the earlier list, unless its key is written with a leading `+`, as in
  `"+plugins": ["x"]`: then its elements are added at the end, leaving out those already
  there. With no earlier list the elements become the list. The `+` never appears in the
  result.
- A value of None removes the key.
- `environment` is a dict of strings. Only names that start with `APP_` count. The rest of
  the name is a path in lower case with `__` between its parts: `APP_DB__PORT` is `port`
  inside `db`.
- An environment value takes the type of the value it replaces: `int`, `float`, `bool`
  (`true`, `1`, `yes`, `on` or `false`, `0`, `no`, `off`, in any case) or a list, whose
  elements are separated by commas with spaces around them removed; an empty text is an
  empty list. If there is no earlier value it stays text.
- A value that cannot be converted, or a path that goes through something that is not a
  dict, raises SettingsError whose message contains the variable's full name.
""",
    "errors.py": '''\
class SettingsError(Exception):
    """A setting is wrong."""
''',
    "merge.py": '''\
"""Merging of dicts."""


def merge(base, extra):
    """`extra` laid over `base`."""
    for key, value in extra.items():
        if isinstance(value, dict):
            base[key] = merge(base.get(key, {}), value)
        else:
            base[key] = value
    return base
''',
    "convert.py": '''\
"""Conversion of environment text."""


def convert(text, old):
    """`text` as the type of `old`."""
    if old is None:
        return text
    return type(old)(text)
''',
    "settings.py": '''\
"""Loads settings from several sources."""

from convert import convert
from merge import merge

PREFIX = "APP_"


def load(defaults, files, environment):
    result = defaults
    for settings in files:
        result = merge(result, settings)
    for name, text in environment.items():
        path = name[len(PREFIX):].lower().split("__")
        place = result
        for part in path[:-1]:
            place = place[part]
        place[path[-1]] = convert(text, place.get(path[-1]))
    return result
''',
    "test_settings.py": """\
import unittest
from settings import load


class Loading(unittest.TestCase):
    def test_files_win(self):
        got = load({"db": {"host": "a", "port": 1}}, [{"db": {"port": 2}}], {})
        self.assertEqual(got, {"db": {"host": "a", "port": 2}})

    def test_environment_types(self):
        got = load({"db": {"port": 1}, "debug": True}, [], {"APP_DB__PORT": "7", "APP_DEBUG": "off"})
        self.assertEqual(got, {"db": {"port": 7}, "debug": False})

    def test_added_elements(self):
        got = load({"plugins": ["a"]}, [{"+plugins": ["b", "a"]}], {})
        self.assertEqual(got, {"plugins": ["a", "b"]})

    def test_arguments_stay_as_they_were(self):
        defaults = {"db": {"port": 1}}
        load(defaults, [{"db": {"port": 2}}], {})
        self.assertEqual(defaults, {"db": {"port": 1}})
""",
}
SETTINGS_HIDDEN = """\
import copy, unittest
from errors import SettingsError
from settings import load


class Hidden(unittest.TestCase):
    def same(self, want, *arguments):
        before = copy.deepcopy(arguments)
        got = load(*arguments)
        self.assertEqual(got, want)
        self.assertEqual(repr(got), repr(got).replace("'+", "'"))
        self.assertEqual(arguments, before)
        return got

    def test_merging(self):
        self.same({"a": {"b": {"c": 2, "d": 1}}}, {"a": {"b": {"c": 1, "d": 1}}},
                  [{"a": {"b": {"c": 2}}}], {})
        self.same({"a": {"b": 1}}, {"a": 5}, [{"a": {"b": 1}}], {})
        self.same({"a": 5}, {"a": {"b": 1}}, [{"a": 5}], {})
        self.same({"a": 3}, {"a": 1}, [{"a": 2}, {"a": 3}], {})

    def test_lists(self):
        self.same({"l": [3]}, {"l": [1, 2]}, [{"l": [3]}], {})
        self.same({"l": [1]}, {}, [{"+l": [1]}], {})
        self.same({"x": {"l": [1]}}, {}, [{"x": {"+l": [1]}}], {})
        self.same({"l": [1, 2, 3]}, {"l": [1]}, [{"+l": [2]}, {"+l": [3, 2]}], {})

    def test_removal(self):
        self.same({"b": 1}, {"a": 1, "b": 1}, [{"a": None}], {})
        self.same({"d": {}}, {"d": {"a": 1}}, [{"d": {"a": None, "zz": None}}], {})
        self.same({"n": {"b": 1}}, {}, [{"n": {"a": None, "b": 1}}], {})

    def test_result_is_a_copy(self):
        defaults, extra = {"l": [1], "d": {"x": [1]}}, {"e": {"y": [2]}}
        got = load(defaults, [extra], {})
        got["l"].append(9)
        got["d"]["x"].append(9)
        got["e"]["y"].append(9)
        self.assertEqual((defaults, extra), ({"l": [1], "d": {"x": [1]}}, {"e": {"y": [2]}}))

    def test_environment(self):
        base = {"i": 1, "f": 1.5, "b": False, "l": ["a"], "s": "x", "d": {"k": 1}}
        got = self.same({"i": -3, "f": 2.0, "b": True, "l": ["p", "q r"], "s": "9", "d": {"k": 2}},
                        base, [], {"APP_I": "-3", "APP_F": "2", "APP_B": "YES", "APP_L": " p , q r",
                                   "APP_S": "9", "APP_D__K": "2", "PATH": "/bin", "XAPP_I": "5"})
        self.assertIs(type(got["f"]), float)
        self.assertIs(got["b"], True)
        self.same({"l": []}, {"l": [1]}, [], {"APP_L": ""})
        self.same({"new": {"deep": "1"}}, {}, [], {"APP_NEW__DEEP": "1"})

    def test_errors_name_the_variable(self):
        for name, text in {"APP_I": "x", "APP_B": "maybe", "APP_I__K": "1", "APP_F": "1,5"}.items():
            with self.assertRaises(SettingsError) as caught:
                load({"i": 1, "b": True, "f": 1.0}, [], {name: text})
            self.assertIn(name, str(caught.exception))
"""
SETTINGS_FIX = {
    "merge.py": '''\
from copy import deepcopy


def merge(base, extra):
    result = deepcopy(base)
    for key, value in extra.items():
        if value is None:
            result.pop(key, None)
        elif key.startswith("+"):
            old = result.get(key[1:])
            items = list(old) if isinstance(old, list) else []
            for item in value:
                if item not in items:
                    items.append(deepcopy(item))
            result[key[1:]] = items
        elif isinstance(value, dict):
            old = result.get(key)
            result[key] = merge(old if isinstance(old, dict) else {}, value)
        else:
            result[key] = deepcopy(value)
    return result
''',
    "convert.py": '''\
WORDS = {w: True for w in ("true", "1", "yes", "on")} | {w: False for w in ("false", "0", "no", "off")}


def convert(text, old):
    if isinstance(old, bool):
        if text.strip().lower() not in WORDS:
            raise ValueError("not a bool")
        return WORDS[text.strip().lower()]
    if isinstance(old, list):
        return [p.strip() for p in text.split(",")] if text.strip() else []
    if isinstance(old, (int, float)):
        return type(old)(text)
    return text
''',
    "settings.py": '''\
from convert import convert
from errors import SettingsError
from merge import merge

PREFIX = "APP_"


def load(defaults, files, environment):
    result = merge({}, defaults)
    for settings in files:
        result = merge(result, settings)
    for name, text in environment.items():
        if not name.startswith(PREFIX):
            continue
        path = name[len(PREFIX):].lower().split("__")
        place = result
        for part in path[:-1]:
            place = place.setdefault(part, {})
            if not isinstance(place, dict):
                raise SettingsError(f"{name}: {part} is not a group")
        try:
            place[path[-1]] = convert(text, place.get(path[-1]))
        except ValueError as error:
            raise SettingsError(f"{name}: {error}") from error
    return result
''',
}

# 6. A slow and wrong search -------------------------------------------------------------

TRAINS = {
    "README.md": """\
# Trains
`best_trip(lines, start, goal, leave)` finds the best trip and returns a list of legs
`(line, from, to, departs, arrives)`, or None if the goal cannot be reached. Times are whole
minutes.
- `lines` maps a line's name to a list of trains. A train is a list of stops
  `(station, arrives, departs)` in travel order. All trains run once.
- The first leg departs at `leave` or later. Changing trains at a station takes at least
  `CHANGE` minutes (3) between arriving and departing; staying on the same train takes none
  and stays one leg.
- The best trip arrives earliest. Among those it has the fewest legs, and among those it
  departs latest.
- If start and goal are the same station the trip is an empty list.
- A timetable has up to 200 trains of 20 stops, and a search must finish within two seconds.
""",
    "trains.py": '''\
"""Trip search."""

CHANGE = 3


def best_trip(lines, start, goal, leave):
    trips = list(_trips(lines, start, goal, leave, []))
    if not trips:
        return None
    return min(trips, key=lambda trip: (trip[-1][4], len(trip)))


def _trips(lines, at, goal, time, legs):
    """Every trip from `at` to `goal`."""
    if at == goal:
        yield legs
        return
    for line, trains in lines.items():
        for train in trains:
            for i, (station, _, departs) in enumerate(train):
                if station != at or departs < time:
                    continue
                for to, arrives, _ in train[i + 1 :]:
                    leg = (line, at, to, departs, arrives)
                    yield from _trips(lines, to, goal, arrives, [*legs, leg])
''',
    "test_trains.py": """\
import unittest
from trains import best_trip

LINES = {
    "red": [[("A", 0, 5), ("B", 10, 11), ("C", 20, 21)], [("A", 30, 35), ("B", 40, 41), ("C", 50, 51)]],
    "blue": [[("B", 0, 12), ("D", 18, 18)], [("B", 0, 14), ("D", 25, 25)]],
}


class Trips(unittest.TestCase):
    def test_direct(self):
        self.assertEqual(best_trip(LINES, "A", "C", 0), [("red", "A", "C", 5, 20)])

    def test_a_change_takes_three_minutes(self):
        self.assertEqual(best_trip(LINES, "A", "D", 0),
                         [("red", "A", "B", 5, 10), ("blue", "B", "D", 14, 25)])

    def test_same_station(self):
        self.assertEqual(best_trip(LINES, "A", "A", 0), [])
""",
}
TRAINS_HIDDEN = '''\
import random, time, unittest
from trains import best_trip


def slow(lines, start, goal, leave):
    """Checks trips by trying all of them; small timetables only."""
    best = None
    stack = [(start, leave, [], frozenset())]
    while stack:
        at, ready, legs, used = stack.pop()
        if at == goal:
            key = (legs[-1][4], len(legs), -legs[0][3])
            best = key if best is None else min(best, key)
            continue
        for line, trains in lines.items():
            for n, train in enumerate(trains):
                if (line, n) in used:
                    continue
                for i, (station, _, departs) in enumerate(train):
                    if station == at and departs >= ready:
                        for to, arrives, _ in train[i + 1:]:
                            stack.append((to, arrives + 3, [*legs, (line, at, to, departs, arrives)],
                                          used | {(line, n)}))
    return best


def timetable(rnd, lines, trains, stops, stations, span):
    table = {}
    for l in range(lines):
        route = rnd.sample(stations, stops)
        table[f"L{l}"] = []
        for _ in range(trains):
            now, train = rnd.randint(0, span), []
            for station in route:
                train.append((station, now, now + rnd.randint(0, 2)))
                now = train[-1][2] + rnd.randint(1, 6)
            table[f"L{l}"].append(train)
    return table


class Hidden(unittest.TestCase):
    def valid(self, lines, trip, start, goal, leave):
        at, ready = start, leave
        for line, a, b, departs, arrives in trip:
            self.assertEqual(a, at)
            self.assertGreaterEqual(departs, ready)
            self.assertTrue(any((a, departs) in [(s, d) for s, _, d in t]
                                and (b, arrives) in [(s, r) for s, r, _ in t] for t in lines[line]))
            at, ready = b, arrives + 3
        self.assertEqual(at, goal)

    def test_small_timetables(self):
        rnd = random.Random(11)
        for _ in range(150):
            lines = timetable(rnd, 3, 2, 4, "ABCDEF", 25)
            start, goal = rnd.sample("ABCDEF", 2)
            leave = rnd.randint(0, 15)
            want = slow(lines, start, goal, leave)
            got = best_trip(lines, start, goal, leave)
            if want is None:
                self.assertIsNone(got)
                continue
            self.valid(lines, got, start, goal, leave)
            self.assertEqual((got[-1][4], len(got), -got[0][3]), want)

    def test_large_timetable(self):
        rnd = random.Random(12)
        stations = [f"S{i}" for i in range(60)]
        lines = timetable(rnd, 20, 10, 20, stations, 600)
        began = time.monotonic()
        for goal in stations[1:4]:
            self.valid(lines, best_trip(lines, "S0", goal, 100), "S0", goal, 100)
        self.assertLess(time.monotonic() - began, 6)
'''
TRAINS_FIX = {
    "trains.py": '''\
CHANGE = 3


def best_trip(lines, start, goal, leave):
    if start == goal:
        return []
    trains = [(line, train) for line, all_ in lines.items() for train in all_]
    # Per station: Pareto labels (arrival, first departure, legs) after each number of legs.
    layer = {start: [(leave - CHANGE, None, [])]}
    best = None
    for legs in range(1, len(trains) + 1):
        found = {}
        for line, train in trains:
            boarded = []
            for station, arrives, departs in train:
                for first, trip, at, left in boarded:
                    leg = (line, at, station, left, arrives)
                    found.setdefault(station, []).append((arrives, first, [*trip, leg]))
                for ready, first, trip in layer.get(station, ()):
                    if departs >= ready + CHANGE:
                        boarded.append((departs if first is None else first, trip, station, departs))
                kept = {}
                for item in boarded:
                    if item[0] not in kept:
                        kept[item[0]] = item
                boarded = [kept[max(kept)]] if kept else []
        layer = {}
        for station, labels in found.items():
            labels.sort(key=lambda l: (l[0], -l[1]))
            kept, latest = [], None
            for label in labels:
                if latest is None or label[1] > latest:
                    kept.append(label)
                    latest = label[1]
            layer[station] = kept
        for arrives, first, trip in layer.get(goal, ()):
            key = (arrives, legs, -first)
            if best is None or key < best[0]:
                best = (key, trip)
        if not layer or legs > 12:
            break
    return best and best[1]
'''
}


def _task(name: str, prompt: str, files: dict, tests: str, notes: str = "") -> Task:
    return Task(
        id=f"project-{name}",
        family="project",
        prompt=prompt + PROMPT,
        check=hidden(files, tests),
        reference="Done.",
        workspace=lambda: Project(files),
        notes=notes,
    )


FIXES = {
    "project-stock": STOCK_FIX,
    "project-ledger": LEDGER_FIX,
    "project-template": TEMPLATE_FIX,
    "project-dates": DATES_FIX,
    "project-settings": SETTINGS_FIX,
    "project-trains": TRAINS_FIX,
}

TASKS = [
    _task("stock", "The reorder amounts are wrong. Please fix them.", STOCK, STOCK_HIDDEN),
    _task("ledger", "My small ledger breaks several of its own rules. Please fix it.", LEDGER, LEDGER_HIDDEN),
    _task("template", "Please finish this template language.", TEMPLATE, TEMPLATE_HIDDEN),
    _task("dates", "Repeating events come out wrong. Please fix them.", DATES, DATES_HIDDEN),
    _task("settings", "Please make the settings loader follow its README.", SETTINGS, SETTINGS_HIDDEN),
    _task("trains", "The trip search is wrong and far too slow. Please fix it.", TRAINS, TRAINS_HIDDEN),
]
