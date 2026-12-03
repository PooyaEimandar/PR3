"""Compare native file lookup using only the bundled synthetic dispute form.

Build pr3-bench-documents and pass a clean OpenJarvis checkout and a local GGUF.
The OpenJarvis environment needs its agent dependencies, fastapi, python-multipart
and pdfplumber. Both arms use the same local inference engine and seed.
"""
import argparse
import asyncio
import hashlib
import io
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from run import Bridge, ROOT

REVISION = "b70395464f69dab93b7c901bf2bf1745f529906a"
FIXTURE = ROOT / "app/pr3-app/test/fixtures/documents/dispute-form.pdf"
CASES = [
    ("identify", "What are these?", False),
    ("identical", "Are these identical?", False),
    ("different", "Are these identical?", True),
    ("contents", "What should I attach?", False),
]


def upstream(files, path, engine):
    from fastapi import UploadFile
    from unittest.mock import patch
    from openjarvis.agents.native_react import NativeReActAgent
    from openjarvis.connectors.store import KnowledgeStore
    from openjarvis.engine._stubs import InferenceEngine
    from openjarvis.server import upload_router
    from openjarvis.tools.knowledge_search import KnowledgeSearchTool
    from openjarvis.tools.knowledge_sql import KnowledgeSQLTool

    class LocalEngine(InferenceEngine):
        engine_id = "matched-llamacpp"

        def generate(self, messages, **kwargs):
            result = engine.call(op="generate", messages=[
                dict(role=m.role.value, content=m.content) for m in messages])
            if "error" in result:
                raise RuntimeError(result["error"])
            return result

        async def stream(self, *args, **kwargs):
            raise NotImplementedError
            yield

        def list_models(self):
            return ["matched-gguf"]

        def health(self):
            return True

    store = KnowledgeStore(db_path=path)
    with patch.object(upload_router, "_get_store", return_value=store):
        asyncio.run(upload_router.ingest_files(
            [UploadFile(filename=name, file=io.BytesIO(data)) for name, data in files], title=None))
    ignored = {"id", "doc_id", "created_at", "last_synced"}
    rows = store._conn.execute("SELECT * FROM knowledge_chunks ORDER BY title, chunk_index")
    fields = [c[0] for c in rows.description]
    evidence = [{k: v for k, v in zip(fields, row) if k not in ignored} for row in rows]
    for row in evidence:
        metadata = json.loads(row["metadata"])
        for generated_id in ("chunk_id", "doc_id"):
            metadata.pop(generated_id, None)
        row["metadata"] = metadata
    agent = NativeReActAgent(LocalEngine(), "matched-gguf",
                             tools=[KnowledgeSearchTool(store), KnowledgeSQLTool(store)],
                             max_turns=5, temperature=.7, max_tokens=512)
    return agent, evidence


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--upstream", type=Path, required=True)
    p.add_argument("--model", type=Path, required=True)
    p.add_argument("--out", type=Path, required=True)
    a = p.parse_args()
    if subprocess.check_output(["git", "-C", a.upstream, "rev-parse", "HEAD"], text=True).strip() != REVISION or subprocess.check_output(["git", "-C", a.upstream, "status", "--porcelain"], text=True).strip():
        raise ValueError("Use a clean checkout of " + REVISION)
    sys.path.insert(0, str(a.upstream.resolve() / "src"))
    pdf = FIXTURE.read_bytes()
    results = dict(upstream=REVISION, model=a.model.name, seed=37,
                   fixture_sha256=hashlib.sha256(pdf).hexdigest(), cases={})
    with tempfile.TemporaryDirectory() as tmp, a.out.open("x") as output:
        root = Path(tmp)
        os.environ.update(OPENJARVIS_HOME=tmp, DO_NOT_TRACK="1")
        fingerprints = {}
        for case, q, changed in CASES:
            files = [("first.pdf", pdf), ("copy.pdf", pdf + (b"% metadata revision\n" if changed else b""))]
            documents = []
            for filename, data in files:
                path = root / filename
                path.write_bytes(data)
                documents.append(dict(name=filename, file=str(path)))
            question = "Search my documents: " + q
            row = results["cases"][case] = dict(question=question)
            for side in ["pr3", "openjarvis"]:
                with (root / "engine.log").open("a") as log:
                    b = Bridge(ROOT / "target/debug/pr3-bench-documents", log)
                    try:
                        init = b.call(op="init", side=side, model=str(a.model.resolve()),
                                      documents=documents if side == "pr3" else [], seed=37)
                        if "error" in init:
                            raise RuntimeError(init["error"])
                        if side == "pr3":
                            result = b.call(op="run", question=question, chat=True)
                            if result.get("error"):
                                raise RuntimeError(result["error"])
                            answer = result["answer"]
                            row["pr3_steps"] = [{k: e[k] for k in ("name","arguments","success","output")} for e in result["events"] if e["type"] == "tool"]
                            row["pr3_tools"] = [e["name"] for e in result["events"] if e["type"] == "tool"]
                            row["pr3_ms"] = round(result["seconds"] * 1000)
                        else:
                            agent, evidence = upstream(files, root / (case + ".db"), b)
                            fingerprints[case] = evidence
                            answer = agent.run(question).content
                        row[side] = answer
                        print(case, side, answer, flush=True)
                    finally:
                        b.close()
                        output.seek(0)
                        json.dump(results, output, indent=2)
                        output.truncate()
                        output.flush()
        results["upstream_stored_evidence_equal_for_opposite_cases"] = fingerprints["identical"] == fingerprints["different"]
        output.seek(0)
        json.dump(results, output, indent=2)
        output.truncate()


if __name__ == "__main__":
    main()
