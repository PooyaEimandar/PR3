"""Run all 36 offline development tasks against the native Rust host."""

import argparse
import collections
import datetime
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import shutil
import subprocess
import sys
import tempfile
import time

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
FAMILIES = ("documents", "workbooks", "photos", "memory", "interruptions", "voice")
MODELS = [
    "Qwen3.5-4B-Q4_K_M.gguf",
    "qwen3-asr/Qwen3-ASR-0.6B.Q4_K_M.gguf",
    "qwen3-asr/Qwen3-ASR-0.6B.mmproj-Q8_0.gguf",
    "lfm3-omni/LFM3-Omni-2B-Q4_K_M.gguf",
    "lfm3-omni/mmproj-LFM3-Omni-2B-Q8_0.gguf",
]


def build():
    result = subprocess.run(
        ["cargo", "test", "--locked", "--offline", "-p", "pr3-app", "--lib",
         "--no-run", "--message-format=json-render-diagnostics"],
        cwd=ROOT, text=True, stdout=subprocess.PIPE, check=True,
    )
    artifacts = [json.loads(line) for line in result.stdout.splitlines()]
    (binary,) = [a["executable"] for a in artifacts
                 if a.get("executable") and a["target"]["name"] == "pr3_app_lib"]
    return binary


def cases(listing):
    selected = {}
    for line in listing.splitlines():
        if not line.endswith(": test"):
            continue
        name = line.removesuffix(": test")
        if name.startswith("offline::"):
            _, family, task = name.split("::")
        elif name.startswith("voice_call::offline_voice::"):
            family, task = "voice", name.split("::")[-1]
        else:
            continue
        key = (family, task)
        if key in selected:
            raise ValueError(f"duplicate task {key}")
        selected[key] = name
    if collections.Counter(f for f, _ in selected) != {f: 6 for f in FAMILIES}:
        raise ValueError("expected exactly six tasks in each offline family")
    return selected


def evaluate(binary, name, timeout):
    start = time.monotonic()
    try:
        proc = subprocess.run(
            [binary, name, "--exact", "--include-ignored", "--nocapture", "--test-threads=1"],
            cwd=ROOT, timeout=timeout, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        )
        text = proc.stdout.decode(errors="replace")
        ok = proc.returncode == 0 and re.search(
            r"^test result: ok\. 1 passed; 0 failed; 0 ignored;", text, re.M)
        status = "pass" if ok else "fail"
    except subprocess.TimeoutExpired as exc:
        text = (exc.stdout or b"").decode(errors="replace")
        status = "timeout"
    result = {"status": status, "elapsed_ms": round(1000 * (time.monotonic() - start))}
    observations = []
    for line in text.splitlines():
        _, marker, payload = line.partition("PR3_OBSERVATION ")
        if marker:
            try:
                item = json.loads(payload)
                if not isinstance(item, dict) or not item.get("name") or "value" not in item:
                    raise ValueError("invalid observation")
                observations.append(item)
            except ValueError:
                if status == "pass":
                    result["status"] = "fail"
    if not observations and status == "pass":
        result["status"] = "fail"
    result["observations"] = observations
    if result["status"] != "pass":
        result["diagnostic"] = text.replace(str(ROOT), "<workspace>")[-2000:]
    return result


def summary(rows):
    counts = {}
    for family in (*FAMILIES, "overall"):
        group = [r for r in rows if family == "overall" or family == r["family"]]
        counts[family] = {
            "attempts": len(group),
            "passed": sum(r["status"] == "pass" for r in group),
            "failed": sum(r["status"] == "fail" for r in group),
            "timed_out": sum(r["status"] == "timeout" for r in group),
        }
    return counts


def digest(path):
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def metadata(binary, timeout):
    model_paths = [ROOT / "model" / name for name in MODELS]
    fixtures = [
        *HERE.glob("*.rs"), *HERE.glob("audio/*.wav"), Path(__file__).resolve(),
        ROOT / "crate/pr3-photos/tests/portfolio.png",
        ROOT / "crate/pr3-photos/tests/codes.jpg",
        ROOT / "crate/pr3-workbook/tests/trades.xlsx",
        ROOT / "crate/pr3-workbook/tests/sections.xlsx",
        ROOT / "app/pr3-app/test/fixtures/documents/archive.pdf",
        ROOT / "app/pr3-app/test/fixtures/documents/inventory.docx",
    ]
    def git(*args):
        return subprocess.check_output(["git", *args], cwd=ROOT, text=True).strip()

    return {
        "suite": "pr3-offline-development-v1",
        "started_utc": datetime.datetime.now(datetime.timezone.utc).isoformat(),
        "commit": git("rev-parse", "HEAD"),
        "working_tree_modified": bool(git("status", "--porcelain")),
        "binary_sha256": digest(Path(binary)),
        "platform": platform.system(), "os_version": platform.release(),
        "architecture": platform.machine(), "logical_cpus": os.cpu_count(),
        "permissions": {"web": False, "paired": False, "microphone": False,
                        "provider_actions": False},
        "seed": 7, "timeout_seconds_per_task": timeout,
        "models_sha256": {name: digest(p) if p.exists() else None
                          for name, p in zip(MODELS, model_paths)},
        "inputs_sha256": {str(p.relative_to(ROOT)): digest(p) for p in sorted(fixtures)},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--timeout", type=int, default=180, help="seconds per task")
    parser.add_argument("--out", type=Path, default=HERE / "result" / "latest.json")
    args = parser.parse_args()
    if args.timeout <= 0:
        parser.error("--timeout must be positive")
    if args.out.suffix != ".json":
        parser.error("--out must name a JSON file")
    # Concurrent cargo builds can replace the executable between tasks.
    # Keep a single snapshot for discovery, hashing and all 36 runs.
    built = Path(build())
    with tempfile.TemporaryDirectory(dir=built.parent) as directory:
        binary = shutil.copy(built, Path(directory) / built.name)
        return run(binary, args)


def run(binary, args):
    names = cases(subprocess.check_output([binary, "--list"], cwd=ROOT, text=True))
    report = metadata(binary, args.timeout)
    report["planned"] = len(names)
    report["tasks"] = []
    args.out.parent.mkdir(exist_ok=True, parents=True)
    for (family, task), name in names.items():
        result = evaluate(binary, name, args.timeout)
        report["tasks"].append({"family": family, "task": task, **result})
        print(f'{family}/{task}: {result["status"]} ({result["elapsed_ms"]} ms)', flush=True)
        report["summary"] = summary(report["tasks"])
        report["complete"] = len(report["tasks"]) == len(names)
        # Publish a valid partial record even if the run is interrupted.
        with tempfile.NamedTemporaryFile("w", dir=args.out.parent, delete=False,
                                         encoding="utf-8") as output:
            json.dump(report, output, ensure_ascii=False, indent=2)
            output.write("\n")
        os.replace(output.name, args.out)
    for family, scores in report["summary"].items():
        print(f'{family}: {scores["passed"]}/{scores["attempts"]}')
    print(args.out)
    return int(report["summary"]["overall"]["passed"] != 36)


if __name__ == "__main__":
    sys.exit(main())
