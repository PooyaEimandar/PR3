"""Applies unified patches. The README holds the rules."""

import re

HEAD = re.compile(r"@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@", re.ASCII)


class PatchError(Exception):
    """The patch does not fit."""

    def __init__(self, message, hunk):
        super().__init__(message)
        self.hunk = hunk


def split(text):
    """The lines with their line breaks."""
    parts = text.split("\n")
    lines = [part + "\n" for part in parts[:-1]]
    return lines + [parts[-1]] if parts[-1] else lines


def read(patch):
    """The hunks: where the old and the new lines start, and both."""
    lines = patch.split("\n")
    if not lines[-1]:
        lines.pop()
    at = 0
    while at < len(lines) and not lines[at].startswith("@@"):
        at += 1
    hunks = []
    while at < len(lines):
        number = len(hunks) + 1
        found = HEAD.match(lines[at])
        if not found:
            # Anything but a wrong first line is one line too many of the hunk before.
            wrong = number if lines[at].startswith("@@") else number - 1
            raise PatchError(f"no hunk begins with {lines[at]!r}", wrong)
        at += 1
        counts = [1 if count is None else int(count) for count in found.group(2, 4)]
        sides = [], []
        while [len(side) for side in sides] != counts:
            line = lines[at] if at < len(lines) else None
            signs = {" ": (0, 1), "-": (0,), "+": (1,)}
            if line is None or (line and line[0] not in signs):
                raise PatchError(f"the hunk goes on with {line!r}", number)
            at += 1
            piece = line[1:] + "\n"
            if at < len(lines) and lines[at].startswith("\\"):
                piece = piece[:-1]
                at += 1
            for side in signs[line[:1] or " "]:
                sides[side].append(piece)
                if len(sides[side]) > counts[side]:
                    raise PatchError("the hunk has too many lines", number)
        # The line after which an empty side goes is the place itself.
        starts = [int(found[g]) - bool(count) for g, count in zip((1, 3), counts)]
        hunks.append((*starts, *sides))
    if not hunks:
        raise PatchError("there is no hunk", 0)
    return hunks


def apply(text, patch, reverse=False):
    lines = split(text)
    result, done, shift = [], 0, 0
    last = []
    for number, (start, new_start, old, new) in enumerate(read(patch), 1):
        if reverse:
            start, old, new = new_start, new, old
        places = [
            at for at in range(done, len(lines) - len(old) + 1) if lines[at : at + len(old)] == old
        ]
        if not places:
            raise PatchError("the old lines are not there", number)
        at = min(places, key=lambda at: (abs(at - start - shift), at))
        shift = at - start
        result += lines[done:at] + new
        done = at + len(old)
        last += [number] * (len(result) - len(last))
    result += lines[done:]
    for number, line in zip(last, result[:-1]):
        if not line.endswith("\n"):
            raise PatchError("a line without a line break is not the last one", number)
    return "".join(result)
