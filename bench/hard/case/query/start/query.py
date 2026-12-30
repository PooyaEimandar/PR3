"""A small query language over lists of dicts. The README holds its rules."""

import re


class QueryError(Exception):
    """The query is wrong."""


def query(text, rows):
    found = re.fullmatch(
        r"SELECT (.+?)(?: WHERE (.+?))?(?: ORDER BY (\w+)( DESC)?)?(?: LIMIT (\d+))?", text
    )
    if not found:
        raise QueryError("cannot read the query")
    items, where, order, down, limit = found.groups()
    if where:
        rows = [row for row in rows if holds(where, row)]
    if order:
        rows = sorted(rows, key=lambda row: row[order], reverse=bool(down))
    if limit:
        rows = rows[: int(limit)]
    if items == "*":
        return rows
    names = [name.strip() for name in items.split(",")]
    return [{name: row[name] for name in names} for row in rows]


def holds(condition, row):
    if " OR " in condition:
        return any(holds(part, row) for part in condition.split(" OR "))
    if " AND " in condition:
        return all(holds(part, row) for part in condition.split(" AND "))
    left, sign, right = condition.split(" ", 2)
    left, right = value(left, row), value(right, row)
    if sign == "=":
        return left == right
    if sign == "!=":
        return left != right
    if sign == "<":
        return left < right
    if sign == ">":
        return left > right
    raise QueryError(f"unknown sign {sign}")


def value(text, row):
    if text.startswith("'"):
        return text.strip("'")
    if text.isdigit():
        return int(text)
    return row[text]
