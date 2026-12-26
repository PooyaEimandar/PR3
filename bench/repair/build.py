"""Runs the Rust tools and what they build inside `sandbox-exec`: without network, and
writing only to the run's own folder. macOS only. Nothing in it can read /Users, but for
the Rust toolchain itself and the folders a run names."""

from __future__ import annotations

import os
import resource
import subprocess
from collections.abc import Callable
from functools import cache
from pathlib import Path

PROFILE = """(version 1)
(deny default)
(allow process-exec*)
(allow process-fork)
(allow sysctl-read)
(allow mach-lookup)
(allow signal (target self))
(allow file-read*)
(deny file-read* (subpath "/Users"))
{readable}
(deny network*)
(allow file-write* (subpath (param "WORK")))
(allow file-write* (literal "/dev/null"))
"""

#: Longest output shown to the model.
SHOWN = 6_000


def _output(*command: str) -> str:
    return subprocess.run(command, capture_output=True, text=True, check=True).stdout.strip()


@cache
def toolchain() -> Path:
    return Path(_output("rustc", "--print", "sysroot")).resolve()


@cache
def _sdk() -> str:
    """The SDK the linker needs, so that the sandbox needs no `xcrun`."""
    return _output("xcrun", "--show-sdk-path")


def versions() -> dict[str, str]:
    return {"rustc": _output("rustc", "--version"), "clang": _output("clang", "--version").split("\n")[0]}


def _limits(cpu: int) -> Callable[[], None]:
    def apply() -> None:
        resource.setrlimit(resource.RLIMIT_CPU, (cpu, cpu))
        resource.setrlimit(resource.RLIMIT_CORE, (0, 0))

    return apply


def sandboxed(
    command: list[str],
    root: Path,
    seconds: int,
    reads: tuple[Path, ...] = (),
    also: dict[str, str] | None = None,
) -> tuple[int | None, str, str]:
    """The exit code, none when the time ran out, and what was printed. Folders in `reads`
    can be read besides the system's own, and `also` joins the environment."""
    readable = ""
    for folder in (toolchain(), *reads):
        readable += f'\n(allow file-read* (subpath "{folder}"))'
        # Path lookups need the folders above it, but not what they hold.
        for parent in folder.parents:
            if str(parent).startswith("/Users"):
                readable += f'\n(allow file-read-metadata (literal "{parent}"))'
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": str(root),
        "TMPDIR": str(root),
        "LC_ALL": "en_US.UTF-8",
        "DEVELOPER_DIR": "/Applications/Xcode.app/Contents/Developer",
        "SDKROOT": _sdk(),
        **(also or {}),
    }
    with (root / "out_").open("wb") as out, (root / "err_").open("wb") as err:
        ran = subprocess.Popen(
            ["sandbox-exec", "-D", f"WORK={root}", "-p", PROFILE.format(readable=readable), *command],
            cwd=root,
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=out,
            stderr=err,
            preexec_fn=_limits(seconds + 5),
            start_new_session=True,
        )
        code: int | None
        try:
            code = ran.wait(timeout=seconds)
        except subprocess.TimeoutExpired:
            os.killpg(ran.pid, 9)
            ran.wait()
            code = None
    texts = []
    for name in ("out_", "err_"):
        with (root / name).open("rb") as file:
            text = file.read(1 << 20).decode("utf-8", "replace")
        texts.append(text.replace(str(root) + "/", "").replace(str(toolchain()), "rust"))
    return code, texts[0], texts[1]


def shorten(text: str, limit: int = SHOWN) -> str:
    text = text.strip()
    if len(text) <= limit:
        return text
    return text[: limit * 2 // 3] + "\n[...]\n" + text[-limit // 3 :]
