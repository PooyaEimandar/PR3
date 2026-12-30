"""A small query language over lists of dicts. The README holds its rules."""

import operator
import re

WORDS = set(
    "SELECT WHERE GROUP ORDER BY LIMIT AS ASC DESC AND OR NOT IN IS NULL TRUE FALSE "
    "COUNT SUM MIN MAX AVG".split()
)
TOTALS = ("COUNT", "SUM", "MIN", "MAX", "AVG")
TOKEN = re.compile(
    r"\s*(?:(?P<number>-?\d+(?:\.\d+)?(?![.\w]))"
    r"|(?P<text>'(?:[^']|'')*')"
    r"|(?P<name>[A-Za-z_]\w*)|(?P<sign><=|>=|!=|[=<>(),*]))",
    re.ASCII,
)
ORDER = {"<": operator.lt, "<=": operator.le, ">": operator.gt, ">=": operator.ge}


class QueryError(Exception):
    """The query is wrong."""


def query(text, rows):
    return Query(text).run(rows)


def kind(value):
    if isinstance(value, bool):
        return "truth value"
    return "text" if isinstance(value, str) else "number"


def compare(sign, left, right):
    """True, False or None for unknown."""
    if left is None or right is None:
        return None
    same = kind(left) == kind(right)
    if sign in ("=", "!="):
        return (same and left == right) == (sign == "=")
    if not same:
        raise QueryError(f"a {kind(left)} is not compared with a {kind(right)}")
    return ORDER[sign](left, right)


def opposite(truth):
    return None if truth is None else not truth


def either(truths):
    truths = list(truths)
    return True if True in truths else None if None in truths else False


def one_kind(values):
    if len({kind(value) for value in values}) > 1:
        raise QueryError("values of two kinds")
    return values


def total(name, column, rows):
    if column is None:
        return len(rows)
    values = [row.get(column) for row in rows if row.get(column) is not None]
    if name == "COUNT":
        return len(values)
    if name in ("SUM", "AVG") and any(kind(value) != "number" for value in values):
        raise QueryError(f"{name} takes numbers")
    one_kind(values)
    if not values:
        return None
    if name == "AVG":
        return float(sum(values) / len(values))
    return {"SUM": sum, "MIN": min, "MAX": max}[name](values)


class Query:
    def __init__(self, text):
        self.tokens, at = [], 0
        text = text.rstrip()
        while at < len(text):
            found = TOKEN.match(text, at)
            if not found:
                raise QueryError(f"cannot read {text[at:at + 20]!r}")
            what, piece = found.lastgroup, found[found.lastgroup]
            if what == "name" and piece.upper() in WORDS:
                what, piece = "word", piece.upper()
            self.tokens.append((what, piece))
            at = found.end()
        self.at = 0
        self.need("SELECT")
        self.items = None if self.take("*") else self.many(self.item)
        self.where = self.either() if self.take("WHERE") else None
        self.groups = self.by("GROUP", self.name)
        self.keys = self.by("ORDER", self.key) or []
        self.limit = self.number_of_rows() if self.take("LIMIT") else None
        if self.at < len(self.tokens):
            raise QueryError(f"{self.tokens[self.at][1]!r} is left over")
        self.check()

    # Reading

    def peek(self):
        return self.tokens[self.at] if self.at < len(self.tokens) else ("end", "the end")

    def take(self, *wanted):
        what, piece = self.peek()
        if what in ("word", "sign") and piece in wanted:
            self.at += 1
            return piece
        return None

    def need(self, wanted):
        if not self.take(wanted):
            raise QueryError(f"{wanted} is missing before {self.peek()[1]!r}")

    def many(self, one):
        found = [one()]
        while self.take(","):
            found.append(one())
        return found

    def by(self, word, one):
        if not self.take(word):
            return None
        self.need("BY")
        return self.many(one)

    def name(self):
        what, piece = self.peek()
        if what != "name":
            raise QueryError(f"a column name is missing before {piece!r}")
        self.at += 1
        return piece

    def item(self):
        name = self.take(*TOTALS)
        if name:
            self.need("(")
            column = None if name == "COUNT" and self.take("*") else self.name()
            self.need(")")
        else:
            column = self.name()
        shown = f"{name}({column or '*'})" if name else column
        return (self.name() if self.take("AS") else shown), name, column

    def key(self):
        name = self.name()
        return name, self.take("ASC", "DESC") == "DESC"

    def number_of_rows(self):
        what, piece = self.peek()
        if what != "number" or not piece.isdigit():
            raise QueryError("LIMIT takes a whole number")
        self.at += 1
        return int(piece)

    def value(self):
        what, piece = self.peek()
        self.at += 1
        if what == "number":
            return float(piece) if "." in piece else int(piece)
        if what == "text":
            return piece[1:-1].replace("''", "'")
        if what == "word" and piece in ("TRUE", "FALSE", "NULL"):
            return {"TRUE": True, "FALSE": False}.get(piece)
        raise QueryError(f"a value is missing before {piece!r}")

    def side(self):
        if self.peek()[0] == "name":
            column = self.name()
            return lambda row: row.get(column)
        value = self.value()
        return lambda row: value

    def either(self):
        parts = [self.both()]
        while self.take("OR"):
            parts.append(self.both())
        return lambda row: either([part(row) for part in parts])

    def both(self):
        parts = [self.opposite()]
        while self.take("AND"):
            parts.append(self.opposite())
        return lambda row: opposite(either([opposite(part(row)) for part in parts]))

    def opposite(self):
        if self.take("NOT"):
            part = self.opposite()
            return lambda row: opposite(part(row))
        if self.take("("):
            part = self.either()
            self.need(")")
            return part
        left = self.side()
        if self.take("IS"):
            wanted = not self.take("NOT")
            self.need("NULL")
            return lambda row: (left(row) is None) == wanted
        turned = self.take("NOT")
        if turned or self.peek() == ("word", "IN"):
            self.need("IN")
            self.need("(")
            values = self.many(self.value)
            self.need(")")
            found = lambda row: either([compare("=", left(row), value) for value in values])
            return (lambda row: opposite(found(row))) if turned else found
        sign = self.take("=", "!=", "<", "<=", ">", ">=")
        if not sign:
            raise QueryError(f"a comparison is missing before {self.peek()[1]!r}")
        right = self.side()
        return lambda row: compare(sign, left(row), right(row))

    def check(self):
        self.grouped = self.groups is not None or any(item[1] for item in self.items or [])
        if self.items is None:
            if self.grouped:
                raise QueryError("* does not go with GROUP BY")
            return
        names = [name for name, _, _ in self.items]
        if len(set(names)) < len(names):
            raise QueryError("two items have the same name")
        for name, _ in self.keys:
            if name not in names:
                raise QueryError(f"the result has no {name}")
        for _, name, column in self.items:
            if self.grouped and not name and column not in (self.groups or []):
                raise QueryError(f"{column} is not in GROUP BY")

    # Running

    def run(self, rows):
        if self.where:
            rows = [row for row in rows if self.where(row) is True]
        if self.grouped:
            groups = {} if self.groups else {(): []}
            for row in rows:
                values = [row.get(column) for column in self.groups or []]
                key = tuple((value is not None and kind(value), value) for value in values)
                groups.setdefault(key, []).append(row)
            result = [
                {
                    shown: total(name, column, group) if name else group[0].get(column)
                    for shown, name, column in self.items
                }
                for group in groups.values()
            ]
        elif self.items is None:
            result = [dict(row) for row in rows]
        else:
            result = [{shown: row.get(column) for shown, _, column in self.items} for row in rows]
        for name, down in reversed(self.keys):
            one_kind([row[name] for row in result if row.get(name) is not None])
            result.sort(
                key=lambda row: (row.get(name) is not None, row.get(name) or 0)
                if not isinstance(row.get(name), str)
                else (True, row[name]),
                reverse=down,
            )
        return result if self.limit is None else result[: self.limit]
