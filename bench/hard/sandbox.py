"""Runs Python a model wrote. macOS only: `sandbox-exec` denies the network, every write
outside the run's own folder and every read under /Users, and the run has a time limit."""

from __future__ import annotations

import os
import resource
import secrets
import shutil
import subprocess
import sys
import tempfile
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
(deny network*)
(allow file-write* (subpath (param "WORK")))
(allow file-write* (literal "/dev/null"))
"""

#: Longest output kept of a run.
OUTPUT = 4000


def python() -> str:
    """An interpreter outside /Users, which the sandbox cannot read."""
    for path in (sys.executable, "/opt/homebrew/bin/python3", "/usr/bin/python3"):
        real = os.path.realpath(path)
        if not real.startswith("/Users/") and os.access(real, os.X_OK):
            return real
    raise SystemExit("no python3 outside /Users for the sandbox")


def _limits() -> None:
    resource.setrlimit(resource.RLIMIT_CPU, (30, 30))
    resource.setrlimit(resource.RLIMIT_FSIZE, (1 << 24, 1 << 24))
    resource.setrlimit(resource.RLIMIT_CORE, (0, 0))


def run(files: dict[str, str], script: str, timeout: float = 20) -> tuple[bool, str]:
    """Runs `script` beside `files`. It passed only if it reached its own end: the script
    must finish by calling `done()`, which prints a word chosen for this run, so a program
    that exits early or prints a success message earns nothing."""
    if not shutil.which("sandbox-exec"):
        raise SystemExit("sandbox-exec is missing: model-written code runs only inside it")
    word = secrets.token_hex(16)
    with tempfile.TemporaryDirectory(prefix="pr3-hard-", dir="/private/tmp") as folder:
        root = Path(folder).resolve()
        for name, text in files.items():
            path = root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        main = (
            "import sys\n"
            "sys.path.insert(0, '.')\n"
            "sys.dont_write_bytecode = True\n"
            f"def done(): print({word!r})\n" + script
        )
        (root / "main_check_.py").write_text(main, encoding="utf-8")
        command = ["sandbox-exec", "-D", f"WORK={root}", "-p", PROFILE]
        command += [python(), "-I", "main_check_.py"]
        try:
            ran = subprocess.run(
                command,
                cwd=root,
                env={"PATH": "/usr/bin:/bin", "HOME": str(root), "LC_ALL": "en_US.UTF-8"},
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE,
                stderr=subprocess.STDOUT,
                timeout=timeout,
                preexec_fn=_limits,
                start_new_session=True,
                check=False,
            )
        except subprocess.TimeoutExpired:
            return False, f"stopped after {timeout:g} seconds"
        text = ran.stdout.decode("utf-8", "replace")
        passed = ran.returncode == 0 and text.rstrip().endswith(word)
        text = text.replace(word, "").replace(str(root), ".").strip()
        if len(text) > OUTPUT:
            text = text[: OUTPUT // 2] + "\n[...]\n" + text[-OUTPUT // 2 :]
        return passed, text
