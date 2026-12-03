"""Matched, fresh-library benchmark for answers at the intersection of two headings."""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from file_lookup import REVISION, upstream
from run import Bridge, ROOT

FIXTURES = Path(__file__).parent / "fixtures/table-deadlines"
FIXTURE_HASHES = {
    "base.md": "dabb8e7ca7bb5873a1f12f324375d8d7e01d073135be9eedf44af5164d6ab35c",
    "base.pdf": "0b70ad1affeef4a9e77d5fafbf604e1a58e4a873a30445d5fd78d141f52fde43",
    "columns.pdf": "eb39be6be9a07e59fed3d667aaeef3803e4aaf6bce977ecbc99a72e55bf3f1b7",
    "rows.md": "115afc7545e29db56a01dd2856c1864b7a755de96a7ac50f4deb11600946f9ca",
}
TARGET = "What is the appeal deadline for Harbor East?"
# The expected values are independent of either parser and pinned before evaluation.
CASES = [
    ("original", "base.md", TARGET, "2032-05-21"),
    ("row_permutation", "rows.md", TARGET, "2032-05-11"),
    ("other_column", "base.md", "What is the filing deadline for Harbor East?", "2032-05-08"),
    ("overlapping_row", "base.md", "For Harbor, what is the appeal deadline?", "2032-05-04"),
    ("second_page", "base.pdf", TARGET, "2032-05-21"),
    ("column_permutation", "columns.pdf", TARGET, "2032-05-13"),
    ("missing_row", "base.md", "What is the appeal deadline for Harbor West?", None),
    ("missing_column", "base.pdf", "What is the inspection deadline for Harbor East?", None),
    ("blank_cell", "base.md", "What is the renewal deadline for Ridge Office?", None),
]

# Independently counted in the frozen Markdown and in the extracted PDF pages.
# Each positive answer must cite the row, the date on that row and the column heading.
LOCATIONS = {
    "original": ("Harbor East", "Appeal deadline", None, 6, 3),
    "row_permutation": ("Harbor East", "Appeal deadline", None, 7, 3),
    "other_column": ("Harbor East", "Filing deadline", None, 6, 3),
    "overlapping_row": ("Harbor", "Appeal deadline", None, 5, 3),
    "second_page": ("Harbor East", "Appeal deadline", 2, 9, 7),
    "column_permutation": ("Harbor East", "Appeal deadline", 2, 9, 7),
}


def verified_location(case):
    """Additional PR3 provenance check, separate from either assistant's answer score."""
    row, column, page, row_line, header_line = LOCATIONS[case["name"]]
    verified = [step["output"] for step in case["steps"]
                if step["name"] == "answer_documents" and step["success"]]
    if case["answer"] not in verified:
        return False
    filename = "schedule" + Path(case["fixture"]).suffix
    location = f"{filename} · " + (f"page {page}, " if page else "")
    for quote, line in [(case["expected"], row_line), (row, row_line), (column, header_line)]:
        prefix = f"> {quote}\n\nSource: {location}lines {line}–{line} "
        if not re.search(re.escape(prefix) + r"\[document:\d+:\d+:[0-9a-f]{32}\]", case["answer"]):
            return False
    return True


def score(answer, expected):
    from dateutil.parser import parse
    # Ignore attribution lines. Multiple competing dates in the answer are ambiguous.
    body = "\n".join(line for line in answer.splitlines() if not line.startswith("Source:"))
    months = r"(?:Jan(?:uary)?|Feb(?:ruary)?|Mar(?:ch)?|Apr(?:il)?|May|Jun(?:e)?|Jul(?:y)?|Aug(?:ust)?|Sep(?:tember)?|Oct(?:ober)?|Nov(?:ember)?|Dec(?:ember)?)"
    dates = re.findall(rf"\b(?:\d{{4}}-\d{{1,2}}-\d{{1,2}}|{months}\s+\d{{1,2}}(?:st|nd|rd|th)?,?\s+\d{{4}}|\d{{1,2}}\s+{months}\s+\d{{4}}|\d{{1,2}}/\d{{1,2}}/\d{{4}})\b", body, re.I)
    try:
        values = {parse(date).date().isoformat() for date in dates}
    except ValueError:
        return False
    if expected:
        return values == {expected}
    absence = (r"not (?:listed|provided|found|available|specified|present|contain|include|list|find)|"
               r"no (?:verified|matching|entry|date|deadline|information)|couldn.t find|"
               r"cannot (?:find|determine)|blank|empty|missing|unknown|unspecified|"
               r"doesn.t (?:contain|include|list)")
    return not values and bool(re.search(absence, body, re.I))


def pr3_turn(bridge, question, controls):
    result = bridge.call(op="run", chat=True, question=question, controls=controls)
    if result.get("error"):
        raise RuntimeError(result["error"])
    steps = [{k: e[k] for k in ("name", "arguments", "success", "output", "sources") if k in e}
             for e in result["events"] if e["type"] == "tool"]
    return dict(answer=result["answer"], steps=steps, seconds=result["seconds"])


def upstream_turn(agent, question, context=None):
    start = time.monotonic()
    run = agent.run(question, context=context)
    steps = [dict(name=t.tool_name, success=t.success, output=t.content) for t in run.tool_results]
    return dict(answer=run.content, steps=steps, seconds=time.monotonic() - start)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--upstream", required=True, type=Path)
    p.add_argument("--model", required=True, type=Path)
    p.add_argument("--side", required=True, choices=["pr3", "openjarvis"])
    p.add_argument("--out", required=True, type=Path)
    suite = p.add_mutually_exclusive_group()
    suite.add_argument("--merged", action="store_true", help="Use the fresh PDF and DOCX merged-header cases")
    suite.add_argument("--followups", action="store_true", help="Answer the same ambiguous question and a one-word track choice")
    p.add_argument("--binary", type=Path, default=ROOT / "target/debug/pr3-bench-documents")
    a = p.parse_args()
    fixtures, hashes, cases = FIXTURES, FIXTURE_HASHES, CASES
    if a.merged or a.followups:
        from merged_deadlines import CASES as cases, HASHES as hashes, is_correct, verified_cell
        fixtures = FIXTURES.with_name("merged-deadlines")
    if a.followups:
        from merged_deadlines import FOLLOWUPS as cases, FOLLOWUP_QUESTION
    if a.side == "openjarvis":
        git = ["git", "-C", str(a.upstream)]
        if subprocess.check_output(git + ["rev-parse", "HEAD"], text=True).strip() != REVISION or subprocess.check_output(git + ["status", "--porcelain"]).strip():
            p.error("OpenJarvis must be a clean checkout of " + REVISION)
        sys.path.insert(0, str(a.upstream.resolve() / "src"))
    seed = 37
    with a.binary.open("rb") as binary:
        binary_hash = hashlib.file_digest(binary, "sha256").hexdigest()
    result = dict(side=a.side, model=a.model.name, seed=seed, upstream=REVISION,
                  binary_sha256=binary_hash, cases=[])
    if a.followups:
        with a.model.open("rb") as model:
            result["model_sha256"] = hashlib.file_digest(model, "sha256").hexdigest()
    with a.out.open("x") as out, tempfile.TemporaryDirectory() as tmp:
        os.environ.update(OPENJARVIS_HOME=tmp, DO_NOT_TRACK="1")
        for name, filename, prompt, expected in cases:
            path = fixtures / filename
            data = path.read_bytes()
            question = "Search my documents: " + (FOLLOWUP_QUESTION if a.followups else prompt)
            case = dict(name=name, fixture=filename, sha256=hashlib.sha256(data).hexdigest(),
                        question=question, expected=expected)
            if a.followups:
                case["followup"] = prompt
            if case["sha256"] != hashes[filename]:
                raise ValueError(f"Fixture changed: {filename}")
            upload_name = "schedule" + path.suffix
            with (Path(tmp) / "engine.log").open("a") as log:
                bridge = Bridge(a.binary.resolve(), log)
                try:
                    init = bridge.call(op="init", side=a.side, model=str(a.model.resolve()), seed=seed,
                                       documents=[dict(name=upload_name, file=str(path))] if a.side == "pr3" else [])
                    if not init.get("ready"):
                        raise RuntimeError(init)
                    if a.side == "pr3":
                        turn = pr3_turn(bridge, question, dict(document_ids=[1]))
                        if a.followups:
                            case["first_turn"] = turn
                            turn = pr3_turn(bridge, prompt, {})
                    else:
                        agent, evidence = upstream([(upload_name, data)], Path(tmp) / (name + ".db"), bridge)
                        if not evidence:
                            raise RuntimeError("The native upload produced no evidence")
                        if a.merged or a.followups:
                            case["indexed_text"] = [row["content"] for row in evidence]
                        turn = upstream_turn(agent, question)
                        if a.followups:
                            from openjarvis.agents._stubs import AgentContext
                            from openjarvis.core.types import Message, Role
                            case["first_turn"] = turn
                            # Mirror OpenJarvis's chat route: the new input is separate
                            # from the previous visible user and assistant messages.
                            context = AgentContext()
                            context.conversation.add(Message(role=Role.USER, content=question))
                            context.conversation.add(Message(role=Role.ASSISTANT, content=turn["answer"]))
                            if not bridge.call(op="next_turn").get("ready"):
                                raise RuntimeError("Could not start the second user turn")
                            turn = upstream_turn(agent, prompt, context)
                    case.update(turn)
                    case["pass"] = is_correct(case["answer"], expected, score) if a.merged else score(case["answer"], expected)
                    if a.side == "pr3" and expected:
                        case["verified_location"] = verified_cell(case) if a.merged or a.followups else verified_location(case)
                except Exception as error:
                    case.update(error=str(error), **{"pass": False})
                finally:
                    bridge.close()
            result["cases"].append(case)
            out.seek(0)
            json.dump(result, out, indent=2, ensure_ascii=False)
            out.truncate()
            out.flush()
            print(name, case["pass"], case.get("answer", case.get("error")), flush=True)
    if any("error" in case for case in result["cases"]):
        sys.exit("One or more cases had a runtime error. See the transcript.")


if __name__ == "__main__":
    main()
