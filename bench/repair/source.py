"""PR3's own code as the model gets it: the crates that need no model, no app and no
network, as a small Rust workspace that builds offline, inside a sandbox.

    python3 bench/repair/source.py bench/repair/result/NAME/base

The copy is made once per run and never changes, so later work on PR3 cannot move the tasks."""

from __future__ import annotations

import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(ROOT / "bench/repair"), str(ROOT / "bench/hard")]

import build  # noqa: E402

#: One build and its tests. A first build after a change in the core takes about 20 s.
SECONDS = 300
#: Compilers at once.
JOBS = 4
CRATES = (
    "pr3-core",
    "pr3-memory",
    "pr3-memory-sqlite",
    "pr3-prompt",
    "pr3-protocol",
    "pr3-tool",
)
#: Quiet, quick to build, and the same for every build, so a warning about a helper whose
#: only test is hidden cannot point at the bug.
CONFIG = """\
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "{vendor}"

[build]
rustflags = ["-Awarnings"]

[profile.dev]
debug = "line-tables-only"

[net]
offline = true
"""


def manifest() -> str:
    """PR3's workspace manifest, with only these crates and no patches or profiles."""
    text = (ROOT / "Cargo.toml").read_text(encoding="utf-8")
    members = "".join(f'    "crate/{name}",\n' for name in CRATES)
    text = re.sub(r"members = \[.*?\]\n", f"members = [\n{members}]\n", text, flags=re.DOTALL)
    text = re.sub(r"^exclude = .*\n", "", text, flags=re.MULTILINE)
    text = re.sub(r"^pr3-(?:workbook|photos) = .*\n", "", text, flags=re.MULTILINE)
    return text[: text.index("[patch.crates-io]")]


def make(base: Path) -> None:
    if base.exists():
        raise SystemExit(f"{base} is there already")
    base.mkdir(parents=True)
    for name in CRATES:
        listed = subprocess.run(
            ["git", "-C", str(ROOT), "ls-files", "-co", "--exclude-standard", f"crate/{name}"],
            capture_output=True, text=True, check=True,
        ).stdout.split("\n")
        for path in filter(None, listed):
            if (ROOT / path).is_file():
                (base / path).parent.mkdir(parents=True, exist_ok=True)
                shutil.copyfile(ROOT / path, base / path)
    (base / "Cargo.toml").write_text(manifest(), encoding="utf-8")
    shutil.copyfile(ROOT / "Cargo.lock", base / "Cargo.lock")
    if (ROOT / "clippy.toml").exists():
        shutil.copyfile(ROOT / "clippy.toml", base / "clippy.toml")
    # Dependencies come along, so the sandbox needs neither the network nor ~/.cargo.
    subprocess.run(
        ["cargo", "vendor", "--offline", "--quiet", "vendor"],
        cwd=base, stdout=subprocess.DEVNULL, check=True,
    )
    (base / ".cargo").mkdir()
    (base / ".cargo/config.toml").write_text(CONFIG.format(vendor=base / "vendor"), encoding="utf-8")
    # Built as every copy will be, all together and each crate alone (cargo picks other
    # features for one), so a copy finds nothing to build again.
    for crates in (CRATES, *((name,) for name in CRATES)):
        result, output = cargo(base, base, crates)
        if not result:
            raise SystemExit(f"PR3's own tests do not pass in {base}:\n{output[-3000:]}")


def cargo(root: Path, base: Path, crates: tuple[str, ...], pattern: str = "") -> tuple[bool | None, str]:
    """Runs the tests of `crates` in `root` inside the sandbox: whether everything passed,
    none when it did not build or took too long, and what cargo printed."""
    tools = build.toolchain() / "bin"
    command = [str(tools / "cargo"), "test", "--lib", "--no-fail-fast", "-j", str(JOBS)]
    for crate in crates:
        command += ["-p", crate]
    if pattern:
        command += ["--", pattern]
    code, out, err = build.sandboxed(
        command,
        root,
        SECONDS,
        reads=tuple({root, base / "vendor"}),
        also={
            "RUSTC": str(tools / "rustc"),
            "CARGO_HOME": str(root / "home_"),
            "RUST_BACKTRACE": "0",
        },
    )
    text = err + out
    if code is None:
        return None, text + f"\nstopped after {SECONDS} seconds"
    return (code == 0 if "test result:" in out else None), text


if __name__ == "__main__":
    make(Path(sys.argv[1]).resolve())
