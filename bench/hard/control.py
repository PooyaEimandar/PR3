"""Six easy tasks that fit today's limits. Raised limits must not lose them, and they show
what the raised limits cost when nothing hard is asked."""

from __future__ import annotations

import json
import re

import coding
from record import Records
from task import ASK, Task, Workspace, exactly, number


def _contact(reply: str, _: Workspace | None) -> str | None:
    found = re.search(r"\{.*\}", reply, flags=re.DOTALL)
    try:
        got = json.loads(found.group(0)) if found else None
    except ValueError:
        return "not JSON"
    want = {"name": "Mara Lindt", "phone": "555-0142", "day": "Thursday"}
    return None if got == want else f"answered {got!r}"


def is_palindrome(text):
    letters = [c.lower() for c in text if c.isalnum()]
    return letters == letters[::-1]


TASKS = [
    Task(
        "control-capital", "control", "What is the capital of Australia?" + ASK,
        exactly("Canberra"), "ANSWER: Canberra",
    ),
    Task(
        "control-minutes", "control", "How many minutes are 2 hours and 35 minutes?" + ASK,
        number(155), "ANSWER: 155",
    ),
    Task(
        "control-sort", "control",
        "Sort these names alphabetically and separate them with commas: Omar, Lena, Bo, Tove, Ivo."
        + ASK,
        exactly("Bo, Ivo, Lena, Omar, Tove"), "ANSWER: Bo, Ivo, Lena, Omar, Tove",
    ),
    Task(
        "control-contact", "control",
        "Hi, this is Mara Lindt. The boiler man can only come on Thursday, not Tuesday as I said. "
        "Ring me back on 555-0142.\n\nTurn this message into a JSON object with the keys name, "
        "phone and day (the day the man comes). Reply with only the JSON.",
        _contact, '{"name": "Mara Lindt", "phone": "555-0142", "day": "Thursday"}',
    ),
    Task(
        "control-lookup", "control",
        "What is Rosa's extension? Use the tools to look in the files." + ASK,
        number(4417), "ANSWER: 4417",
        workspace=lambda: Records(
            {"phones.txt": "Bo 4402\nHana 4409\nRosa 4417\nSami 4471\n", "menu.txt": "Monday: soup\n"}
        ),
    ),
    Task(
        "control-palindrome", "control",
        "Write a Python function `is_palindrome(text)` that returns True when the letters and "
        "digits of the text read the same in both directions, ignoring case and every other "
        "character. Reply with the function in one ```python code block.",
        coding.against(
            "is_palindrome", is_palindrome,
            [(t,) for t in ("", "a", "ab", "Never odd or even", "1, 2, 1!", "12", "No x in Nixon")],
        ),
        coding.as_reply(is_palindrome),
    ),
]
