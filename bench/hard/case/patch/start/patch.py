"""Applies unified patches. The README holds the rules."""

import re


class PatchError(Exception):
    """The patch does not fit."""

    def __init__(self, message, hunk):
        super().__init__(message)
        self.hunk = hunk


def apply(text, patch, reverse=False):
    lines = text.splitlines()
    shift = 0
    number = 0
    parts = patch.splitlines()
    at = 0
    while at < len(parts):
        found = re.match(r"@@ -(\d+),(\d+) \+(\d+),(\d+) @@", parts[at])
        at += 1
        if not found:
            continue
        number += 1
        start = int(found[1]) - 1 + shift
        old, new = [], []
        while at < len(parts) and not parts[at].startswith("@@"):
            sign, line = parts[at][0], parts[at][1:]
            if sign in " -":
                old.append(line)
            if sign in " +":
                new.append(line)
            at += 1
        if lines[start : start + len(old)] != old:
            raise PatchError("the old lines are not there", number)
        lines[start : start + len(old)] = new
        shift += len(new) - len(old)
    return "\n".join(lines) + "\n"
