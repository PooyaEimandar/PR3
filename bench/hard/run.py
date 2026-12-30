#!/usr/bin/env python3
"""Runs the hard tasks on one model under several settings of PR3's limits.

    python3 bench/hard/run.py --model model/MODEL.gguf --out bench/hard/result/NAME

Each setting but the last adds to the one before it, so the difference between two
neighbours is what that one change did. `deep` is deep work as the app ships it, and
`programming` the ability of that name, on the project and program tasks only. Results are written after
every task; the same command resumes."""

from __future__ import annotations

import argparse
import fnmatch
import hashlib
import json
import os
import platform
import re
import selectors
import subprocess
import sys
import time
from pathlib import Path

import coding
import control
import program
import project
import reason
import record
from task import FAMILIES, Task

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
APP = ROOT / "app/pr3-app/src-tauri/src"
GUIDE = ROOT / "ability/programming.md"
SOURCES = (
    "task.py", "sandbox.py", "control.py", "reason.py", "coding.py", "project.py", "record.py", "program.py",
)

TASKS: list[Task] = [
    *control.TASKS, *reason.TASKS, *coding.TASKS, *project.TASKS, *record.TASKS, *program.TASKS,
]

#: Ends a runaway task the same way in every setting.
STOP = {"max_task_tokens": 60_000, "max_task_seconds": 1_500}

ROOM = {
    "n_ctx": 65_536,
    "max_new_tokens": 8_192,
    "max_input_bytes": 262_144,
    "max_history": 512,
    "max_tool_args_bytes": 65_536,
    "max_tool_output_bytes": 32_768,
}
STEPS = {"max_tool_rounds": 40, "max_tool_calls_per_round": 16, "max_tool_calls_per_turn": 200}
THINK = {
    "think_always": True,
    "max_thinking": 16_384,
    "max_new_tokens": 16_384,
    # Qwen4's own recommendation for thinking.
    "temperature": 1.0,
    "top_p": 0.95,
    "presence_penalty": 0.0,
}


def app_texts() -> dict:
    """What the app itself tells the model, read from its source so it cannot drift."""

    def constant(path: Path, name: str) -> str:
        source = path.read_text(encoding="utf-8")
        found = re.search(rf'const {name}: &str\s*=\s*"((?:[^"\\]|\\.)*)";', source, re.DOTALL)
        if not found:
            raise SystemExit(f"{path} no longer has {name}")
        text = re.sub(r"\\\n\s*", "", found.group(1))
        return text.replace('\\"', '"').replace("\\n", "\n").replace("\\\\", "\\")

    effort = APP / "llama/effort.rs"
    limit = re.search(r"const MAX_THINKING: u32 = (\d+);", effort.read_text(encoding="utf-8"))
    if not limit:
        raise SystemExit(f"{effort} no longer has MAX_THINKING")
    return {
        "system": constant(APP / "shaping.rs", "SYSTEM_PROMPT"),
        "classifier": {"prompt": constant(effort, "PROMPT"), "grammar": constant(effort, "GRAMMAR")},
        "max_thinking": int(limit.group(1)),
        # The guide as `shaping.rs` joins it to PR3's own instructions.
        "guide": f"{constant(APP / 'ability.rs', 'GUIDE_OPENING')}Programming. Use only the tools "
        f"offered now.\n\n{GUIDE.read_text(encoding='utf-8').strip()}",
    }


def settings(texts: dict) -> dict[str, dict]:
    today = {**STOP, "max_thinking": texts["max_thinking"]}
    return {
        "today": today,
        "room": {**today, **ROOM},
        "steps": {**today, **ROOM, **STEPS},
        "think": {**today, **ROOM, **STEPS, **THINK},
        # What the app ships, from the crates. It ends a long turn itself, with an answer,
        # so the benchmark's own stop leaves it room to.
        "deep": {**today, "deep_work": True, "max_task_tokens": 90_000},
        # The ability has the room and the steps of deep work, its own tools and its guide.
        "programming": {**today, "deep_work": True, "max_task_tokens": 90_000},
    }


class Bridge:
    """The Rust process that holds the model."""

    def __init__(self, binary: Path, model: Path, limits: dict, log: Path) -> None:
        self.log = log.open("a", encoding="utf-8")
        self.process = subprocess.Popen(
            [str(binary), str(model), json.dumps(limits)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self.log,
            text=True,
            bufsize=1,
        )
        self.selector = selectors.DefaultSelector()
        self.selector.register(self.process.stdout, selectors.EVENT_READ)
        self.ready = self.receive(900)
        if self.ready["type"] != "ready":
            raise RuntimeError(f"unexpected {self.ready}")

    def send(self, message: dict) -> None:
        self.process.stdin.write(json.dumps(message) + "\n")
        self.process.stdin.flush()

    def receive(self, timeout: float) -> dict:
        # One message at a time crosses the pipe, so no line waits in Python's buffer.
        if not self.selector.select(timeout):
            self.close()
            raise RuntimeError(f"the bridge gave no answer in {timeout:g} seconds")
        line = self.process.stdout.readline()
        if not line:
            raise RuntimeError(f"the bridge ended; see {self.log.name}")
        return json.loads(line)

    def close(self) -> None:
        if self.process.poll() is None:
            self.process.stdin.close()
            try:
                self.process.wait(30)
            except subprocess.TimeoutExpired:
                self.process.kill()
        self.log.close()


def run_task(bridge: Bridge, task: Task, texts: dict, helper: Path | None) -> dict:
    """`helper` runs the Programming ability's own tools in place of the task's."""
    workspace = task.workspace() if task.workspace else None
    if helper:
        workspace = project.Ability(workspace.files, helper)
    try:
        return answer(bridge, task, texts, workspace, helper is not None)
    finally:
        if helper:
            workspace.close()


def answer(bridge: Bridge, task: Task, texts: dict, workspace, ability: bool) -> dict:
    bridge.send(
        {
            "type": "run",
            "system": f"{texts['system']}\n\n{texts['guide']}" if ability else texts["system"],
            "classifier": texts["classifier"],
            "prompt": task.prompt,
            "tools": [t.wire() for t in workspace.tools] if workspace else [],
        }
    )
    calls = []
    while True:
        message = bridge.receive(STOP["max_task_seconds"] + 600)
        if message["type"] == "done":
            break
        arguments = message["arguments"]
        try:
            success, output = workspace.call(message["name"], arguments)
        except (KeyError, TypeError, ValueError, AttributeError) as error:
            success, output = False, f"bad arguments: {error}"
        calls.append(
            {"tool": message["name"], "arguments": arguments, "success": success, "output": output}
        )
        bridge.send(
            {"type": "tool_result", "id": message["id"], "success": success, "output": output}
        )
    if ability:
        workspace.apply()
    # A project counts by the files left behind, even if the turn was cut off; every other
    # task needs its reply.
    failed = message["failed"]
    if failed and not isinstance(workspace, project.Project):
        wrong = f"no reply: {failed}"
    else:
        wrong = task.check(message["reply"], workspace)
    return {
        "task": task.id,
        "family": task.family,
        "passed": wrong is None,
        "wrong": wrong,
        "failed": failed,
        "reply": message["reply"],
        "calls": calls,
        "files": workspace.files if isinstance(workspace, project.Project) else None,
        "stats": message["stats"],
    }


def digest(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def record_of(args: argparse.Namespace, name: str, limits: dict, texts: dict) -> dict:
    def git(*command: str) -> str:
        return subprocess.run(
            ["git", "-C", str(ROOT), *command], capture_output=True, text=True, check=True
        ).stdout.strip()

    return {
        "setting": name,
        "seed": args.seed,
        "asked_limits": limits,
        "model_file": args.model.name,
        "model_bytes": sum(
            p.stat().st_size
            for p in args.model.parent.glob(args.model.name.replace("-00001-of-", "-*-of-"))
        ),
        "commit": git("rev-parse", "HEAD"),
        "bridge_sha256": digest(args.bridge),
        **({"helper_sha256": digest(args.helper)} if name == "programming" else {}),
        "task_sha256": {n: digest(HERE / n) for n in SOURCES} | {"case": program.digest()},
        "app_texts": texts,
        "machine": {"platform": platform.platform(), "python": platform.python_version()},
    }


def save(path: Path, report: dict) -> None:
    fresh = path.with_suffix(".tmp")
    fresh.write_text(json.dumps(report, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    os.replace(fresh, path)


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--model", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True, help="folder for the reports")
    parser.add_argument("--bridge", type=Path, default=ROOT / "target/release/pr3-bench-hard")
    parser.add_argument("--helper", type=Path, default=ROOT / "target/release/pr3-bench-project")
    parser.add_argument(
        "--setting",
        action="append",
        choices=["today", "room", "steps", "think", "deep", "programming"],
    )
    parser.add_argument("--seed", type=int, default=7)
    parser.add_argument("--task", action="append", help="only tasks whose id fits this pattern")
    args = parser.parse_args()
    args.model = args.model.resolve()
    args.bridge = args.bridge.resolve()
    args.helper = args.helper.resolve()
    texts = app_texts()
    known = settings(texts)
    chosen = [
        t for t in TASKS if not args.task or any(fnmatch.fnmatch(t.id, p) for p in args.task)
    ]
    if not chosen:
        raise SystemExit("no task fits")
    args.out.mkdir(parents=True, exist_ok=True)
    every = chosen
    for name in args.setting or list(known):
        ability = name == "programming"
        chosen = [
            t for t in every if t.family in (("project", "program") if ability else FAMILIES[:-1])
        ]
        limits = {**known[name], "seed": args.seed}
        path = args.out / f"{name}-seed{args.seed}.json"
        about = record_of(args, name, limits, texts)
        report = {**about, "results": []}
        if path.exists():
            earlier = json.loads(path.read_text(encoding="utf-8"))
            for key, value in about.items():
                if json.loads(json.dumps(value)) != earlier.get(key):
                    raise SystemExit(f"{path} was made with another {key}; use a new --out")
            report = earlier
        have = {r["task"] for r in report["results"]}
        left = [t for t in chosen if t.id not in have]
        if not left:
            continue
        bridge = Bridge(args.bridge, args.model, limits, args.out / "bridge.log")
        report["in_force"] = bridge.ready["limits"]
        report["model"] = bridge.ready["model"]
        print(f"{name}: {bridge.ready['model']} loaded in {bridge.ready['load_seconds']:.0f} s", flush=True)
        try:
            for task in left:
                result = run_task(bridge, task, texts, args.helper if ability else None)
                result["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
                report["results"].append(result)
                save(path, report)
                stats = result["stats"]
                why = "" if result["passed"] else " - " + result["wrong"].strip().split("\n")[-1][:110]
                print(
                    f"{name} {'pass' if result['passed'] else 'FAIL'} {task.id} "
                    f"{stats['completion_tokens']} tokens {stats['seconds']:.0f} s "
                    f"{len(result['calls'])} calls{why}",
                    flush=True,
                )
        finally:
            bridge.close()
    return 0


if __name__ == "__main__":
    sys.exit(main())
