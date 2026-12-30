"""What a hard task is, and how its answer is checked. No model judges an answer."""

from __future__ import annotations

import re
from collections.abc import Callable
from dataclasses import dataclass, field

FAMILIES = ("control", "reason", "coding", "project", "record", "program")

#: Ends the prompt of every task whose answer is one value.
ASK = "\n\nEnd your reply with one line of this form:\nANSWER: <your answer>"


@dataclass(frozen=True)
class Tool:
    name: str
    description: str
    properties: dict
    required: tuple[str, ...] = ()
    #: Changes what other tools return.
    changes: bool = False

    def wire(self) -> dict:
        return {
            "name": self.name,
            "description": self.description,
            "parameters": {
                "type": "object",
                "properties": self.properties,
                "required": list(self.required),
            },
            "changes": self.changes,
        }


class Workspace:
    """The files a task's tools read and change, in memory."""

    tools: tuple[Tool, ...] = ()

    def call(self, name: str, arguments: dict) -> tuple[bool, str]:
        raise NotImplementedError


@dataclass(frozen=True)
class Task:
    id: str
    family: str
    prompt: str
    #: Returns why the reply is wrong, or None when it is right.
    check: Callable[[str, Workspace | None], str | None]
    #: A reply the checker must accept; the tests also make it fail wrong ones.
    reference: str = ""
    workspace: Callable[[], Workspace] | None = None
    #: Fits today's limits by design: read the prompt and answer in a few lines.
    notes: str = ""
    tags: tuple[str, ...] = field(default=())


def final_answer(reply: str) -> str | None:
    """The value after the last ANSWER:, without Markdown around it."""
    found = re.findall(r"ANSWER\s*:\s*(.+)", reply, flags=re.IGNORECASE)
    if not found:
        return None
    text = found[-1].strip()
    text = re.sub(r"[*`$]", "", text).strip()
    return text.rstrip(".").strip()


def normal(text: str) -> str:
    return re.sub(r"\s+", " ", text).strip().lower()


def exactly(expected: str) -> Callable[[str, Workspace | None], str | None]:
    """The final line gives `expected`, ignoring case and spacing."""

    def check(reply: str, _: Workspace | None) -> str | None:
        got = final_answer(reply)
        if got is None:
            return "no ANSWER line"
        return None if normal(got) == normal(expected) else f"answered {got!r}"

    return check


def names(expected: str, known: list[str]) -> Callable[[str, Workspace | None], str | None]:
    """The final line names `expected` and no other of the `known` things; the words around
    it are free."""

    def check(reply: str, _: Workspace | None) -> str | None:
        got = final_answer(reply)
        if got is None:
            return "no ANSWER line"
        words = f" {' '.join(re.findall(r'[a-z0-9]+', got.lower()))} "
        found = [k for k in known if f" {' '.join(re.findall(r'[a-z0-9]+', k.lower()))} " in words]
        return None if found == [expected] else f"answered {got!r}"

    return check


def number(expected: int | float) -> Callable[[str, Workspace | None], str | None]:
    """The final line holds one number, `expected`; a unit or a thousands comma may follow."""

    def check(reply: str, _: Workspace | None) -> str | None:
        got = final_answer(reply)
        if got is None:
            return "no ANSWER line"
        found = re.findall(r"-?\d+(?:\.\d+)?", re.sub(r"(?<=\d),(?=\d{3})", "", got))
        if len(found) != 1:
            return f"answered {got!r}"
        return None if abs(float(found[0]) - expected) < 1e-9 else f"answered {got!r}"

    return check


def members(expected: list[str]) -> Callable[[str, Workspace | None], str | None]:
    """The final line names exactly these words, in any order."""

    def check(reply: str, _: Workspace | None) -> str | None:
        got = final_answer(reply)
        if got is None:
            return "no ANSWER line"
        words = {w for w in re.split(r"[^A-Za-z0-9-]+", got.lower()) if w and w != "and"}
        return None if words == {e.lower() for e in expected} else f"answered {got!r}"

    return check
