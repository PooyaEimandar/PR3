"""The project as the model sees it, its tools, and the judge.

Every build and test runs inside `sandbox-exec` (macOS only) in a copy of the frozen base:
no network, nothing under /Users readable but the Rust toolchain and the vendored
dependencies, nothing writable but the copy."""

from __future__ import annotations

import re
import shutil
import subprocess
import tempfile
from pathlib import Path

from source import CRATES, build, cargo  # first: it makes the other suites importable

from bug import Bug, without_tests
from project import read_lines
from task import Tool, Workspace

#: Matches of a search shown to the model.
FOUND = 60

TESTS = re.compile(
    r"^#\[cfg\(test\)\]\n(?:#\[[^\]]*\]\n)*(?:pub(?:\(crate\))? )?mod \w+ \{\n.*?^\}\n",
    re.MULTILINE | re.DOTALL,
)


def sources(base: Path) -> dict[str, str]:
    """The files the model may read and change."""
    found = {}
    for crate in CRATES:
        folder = base / "crate" / crate
        for path in [folder / "Cargo.toml", *sorted((folder / "src").rglob("*.rs"))]:
            found[str(path.relative_to(base))] = path.read_text(encoding="utf-8")
    return found


class Copy:
    """A copy of the base to build in. Use as a context manager; the folder goes with it."""

    def __init__(self, base: Path) -> None:
        if not shutil.which("sandbox-exec"):
            raise SystemExit("sandbox-exec is missing: model-written code runs only inside it")
        self.base = base
        self.folder = tempfile.TemporaryDirectory(prefix="pr3-repair-", dir="/private/tmp")
        self.root = Path(self.folder.name).resolve()
        # Clones on APFS: instant, and keeping the times cargo compares.
        for name in ("Cargo.toml", "Cargo.lock", "crate", "target", ".cargo"):
            subprocess.run(["cp", "-Rcp", str(base / name), str(self.root / name)], check=True)
        self.written = sources(base)

    def put(self, files: dict[str, str]) -> None:
        for path in self.written.keys() - files.keys():
            (self.root / path).unlink()
        for path, text in files.items():
            if self.written.get(path) != text:
                (self.root / path).parent.mkdir(parents=True, exist_ok=True)
                (self.root / path).write_text(text, encoding="utf-8")
        self.written = dict(files)

    def test(self, crates: tuple[str, ...], pattern: str = "") -> tuple[bool | None, str]:
        return cargo(self.root, self.base, crates, pattern)

    def __enter__(self) -> Copy:
        return self

    def __exit__(self, *_: object) -> None:
        self.folder.cleanup()


def failures(output: str) -> set[str]:
    return set(re.findall(r"^test (\S+)(?: - should panic)? \.\.\. FAILED$", output, re.MULTILINE))


def passed(output: str) -> int:
    return sum(int(n) for n in re.findall(r"^test result: .*? (\d+) passed;", output, re.MULTILINE))


def told(result: bool | None, output: str) -> str:
    """What the model reads of a test run: the compiler's errors, or the failed tests with
    their messages, without cargo's own lines."""
    if result:
        return f"All {passed(output)} tests pass."
    if result is None:
        found = re.search(r"^(?:error|warning: unused).*", output, re.MULTILINE)
        text = output[found.start() :] if found else output
        return "It does not build.\n" + build.shorten(text)
    details = re.findall(r"^---- (\S+) stdout ----\n(.*?)\n(?=\n|----)", output, re.MULTILINE | re.DOTALL)
    parts = [f"{len(failures(output))} tests fail, {passed(output)} pass."]
    parts += [f"{name}:\n{text.strip()}" for name, text in details]
    text = re.sub(r"\nnote: run with `RUST_BACKTRACE=.*", "", "\n\n".join(parts))
    return build.shorten(text)


class Repair(Workspace):
    tools = (
        Tool("list_files", "List the project's files with their line counts.", {}),
        Tool(
            "search",
            f"Find the lines that contain a text, letter for letter. Shows at most {FOUND}.",
            {
                "text": {"type": "string"},
                "path": {"type": "string", "description": "Only files whose path contains this"},
            },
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
        Tool(
            "run_tests",
            "Build one crate and run its tests. Shows compiler errors or the tests that fail.",
            {
                "crate": {"type": "string", "description": f"One of: {', '.join(CRATES)}"},
                "name": {
                    "type": "string",
                    "description": "Only tests whose name contains this; all of them if left out",
                },
            },
            ("crate",),
        ),
    )

    def __init__(self, bug: Bug, base: Path) -> None:
        self.given = bug.broken(sources(base))
        self.files = dict(self.given)
        self.copy = Copy(base)

    def changed(self) -> dict[str, str | None]:
        """The files that differ from what the model was given, none for a deleted one."""
        return {p: t for p, t in self.files.items() if self.given.get(p) != t}

    def close(self) -> None:
        self.copy.folder.cleanup()

    def call(self, name: str, arguments: dict) -> tuple[bool, str]:
        if name == "list_files":
            return True, "\n".join(
                f"{path} ({text.count(chr(10))} lines)" for path, text in sorted(self.files.items())
            )
        if name == "search":
            return self._search(arguments["text"], arguments.get("path") or "")
        if name == "run_tests":
            crate = arguments["crate"]
            if crate not in CRATES:
                return False, f"no crate {crate}; the crates are: {', '.join(CRATES)}"
            pattern = arguments.get("name") or ""
            if pattern and not re.fullmatch(r"\w[\w:]*", pattern):
                return False, "`name` must be a test's name or a part of it"
            self.copy.put(self.files)
            result, output = self.copy.test((crate,), pattern)
            if result and not passed(output):
                return True, f"No test's name contains {pattern}." if pattern else "There are no tests."
            return True, told(result, output)
        path = arguments["path"].removeprefix("./")
        if name == "write_file":
            if not re.fullmatch(rf"crate/(?:{'|'.join(CRATES)})/src/(?:\w+/)*\w+\.rs", path):
                return False, "only Rust files in a crate's src folder can be written"
            self.files[path] = arguments["content"]
            return True, f"Wrote {path}."
        if path not in self.files:
            return False, f"no file {path}; list_files shows the files"
        text = self.files[path]
        if name == "read_file":
            return True, read_lines(text, arguments)
        if path.endswith(".toml"):
            return False, "only Rust files can be changed"
        count = text.count(arguments["old"]) if arguments["old"] else 0
        if count != 1:
            return False, f"`old` occurs {count} times in {path}, not once; nothing changed"
        self.files[path] = text.replace(arguments["old"], arguments["new"])
        return True, f"Changed {path}."

    def _search(self, text: str, within: str) -> tuple[bool, str]:
        if not text.strip() or "\n" in text:
            return False, "`text` must be a piece of one line"
        found = [
            f"{path}:{number}: {line.strip()[:160]}"
            for path, content in sorted(self.files.items())
            if within in path
            for number, line in enumerate(content.split("\n"), 1)
            if text in line
        ]
        if not found:
            return True, "Nothing found."
        more = f"\n[{len(found) - FOUND} more]" if len(found) > FOUND else ""
        return True, "\n".join(found[:FOUND]) + more


def with_real_tests(files: dict[str, str], originals: dict[str, str]) -> dict[str, str]:
    """The model's code with PR3's own test modules, whatever it did to them."""
    final = dict(files)
    for path, original in originals.items():
        text = TESTS.sub("", final.get(path, ""))
        modules = "\n".join(m[0] for m in TESTS.finditer(original))
        if modules:
            final[path] = text.rstrip("\n") + "\n\n" + modules
    return final


def judge(bug: Bug, changed: dict[str, str], base: Path) -> tuple[str | None, str]:
    """Why the repair is wrong, or none, and what PR3's own tests, the hidden ones among
    them, say about the model's code."""
    originals = sources(base)
    files = {**bug.broken(originals), **changed}
    tests = without_tests(originals, bug.crate, bug.dropped)
    with Copy(base) as copy:
        copy.put(with_real_tests(files, tests))
        result, output = copy.test(CRATES)
    if result is not False:
        return "does not build with PR3's own tests" if result is None else None, told(result, output)
    failed = failures(output)
    hidden = failed & set(bug.hidden)
    other = sorted(failed - hidden)
    why = [f"still wrong: {', '.join(sorted(hidden))}"] if hidden else []
    why += [f"broke: {', '.join(other)}"] if other else []
    return "; ".join(why) or "cargo failed", told(result, output)
