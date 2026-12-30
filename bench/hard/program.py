"""Ten larger programs for the Programming ability, in the languages it is made for: four in
Rust, four in Python and two in TypeScript. As in `project.py`, a README holds the rules, the
visible tests show some of them and hidden tests check all of them. They run only under the
`programming` setting, with the ability's own tools and check.

`case/NAME` has one folder for each part: `start` is what the model gets, `hidden` the hidden
tests, and `fix` the files of a right solution, which proves that the task can be solved."""

from __future__ import annotations

import fnmatch
import hashlib
from pathlib import Path

import project
from task import Task, Workspace

CASES = Path(__file__).resolve().parent / "case"
HELPER = Path(__file__).resolve().parents[2] / "target/release/pr3-bench-project"

#: What the ability calls a test of the project. Tests inside a Rust file stay with it.
TESTS = ("tests/*.rs", "test*.py", "*_test.py", "*.test.ts")

ASKS = {
    "cave": "The rules of my small game are only half done, and some are wrong. Please finish them.",
    "codec": "This format does not work yet, and it must never crash on bad bytes. Please finish it.",
    "editor": "Undo, groups and marks do not do what they should. Please make them work.",
    "ignore": "This decides wrongly which files are ignored. Please make it follow its rules.",
    "patch": "My patch tool fails on most real patches. Please fix it.",
    "query": "Please finish this small query language.",
    "sheet": "Please finish the formulas of this spreadsheet.",
    "signal": "These signals run too often and at the wrong time. Please make them right.",
    "table": "The reader breaks when the text is cut in odd places. Please make it right.",
    "workshop": "The plans of the workshop are wrong. Please make them follow the rules.",
}


def files(case: str, part: str) -> dict[str, str]:
    folder = CASES / case / part
    return {
        str(p.relative_to(folder)): p.read_text(encoding="utf-8")
        for p in sorted(folder.rglob("*"))
        if p.is_file() and "__pycache__" not in p.parts
    }


def digest() -> str:
    """Of all cases, for the record of a run."""
    parts = [
        (case, part, files(case, part)) for case in sorted(ASKS) for part in ("start", "hidden")
    ]
    return hashlib.sha256(repr(parts).encode()).hexdigest()


def is_test(path: str) -> bool:
    return any(fnmatch.fnmatch(path, pattern) for pattern in TESTS)


def hidden(case: str):
    """The project's tests as they were and the hidden ones, run by the ability's own check on
    what the model left. Tests it added in files of their own do not count."""

    def check(_: str, workspace: Workspace | None) -> str | None:
        assert isinstance(workspace, project.Project)
        left = {p: t for p, t in workspace.files.items() if not is_test(p)}
        visible = {p: t for p, t in files(case, "start").items() if is_test(p)}
        judge = project.Ability({**left, **visible, **files(case, "hidden")}, HELPER)
        try:
            passed, said = judge.call("run_check", {})
        finally:
            judge.close()
        # Clippy comes after the tests and has no say here.
        passed = passed or said.startswith("The tests pass, but Clippy")
        return None if passed else said[-900:] or "failed without output"

    return check


def _task(case: str) -> Task:
    return Task(
        id=f"program-{case}",
        family="program",
        prompt=f"{ASKS[case]}{project.PROMPT}",
        check=hidden(case),
        reference="Done.",
        workspace=lambda: project.Project(files(case, "start")),
    )


TASKS = [_task(case) for case in ASKS]
