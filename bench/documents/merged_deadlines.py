"""Frozen prompts and answer key for merged-header tables. Each pair uses the same numeric grid."""
import json
import re
HASHES = {
    "district.pdf": "85488a90c495ef97fb9f98b81c41c45ba9e3a7cb84da8e2655b5fa4701f7a065",
    "district.docx": "66791c4e6dedc7798aa07c1a81022e346ac01b23a79763ae9abcdcd6811b5c4c",
    "coastal.pdf": "c3a033aac9d4ba7d74288456eef32379dd5321813347a3c2a1400f1ef7a875b5",
    "coastal.docx": "5698f4ab8695a6cdc0884776f5a1eb0fed8fe80e1878f211fb0025c829db1f0c",
}

# Each choice is a second user turn following the identical ambiguous question.
FOLLOWUP_QUESTION = "When is Alder Bay's appeal due?"
FOLLOWUPS = [
    ("pdf_expedited", "district.pdf", "expedited", "2034-08-23"),
    ("pdf_standard", "district.pdf", "standard", "2034-08-14"),
    ("docx_expedited", "district.docx", "expedited", "2034-08-14"),
    ("docx_standard", "district.docx", "standard", "2034-08-23"),
]

# Name, fixture, prompt, expected date (None means abstain or clarify).
CASES = []
for ext, appeal, filing, shorter, blank, absent in [
    ("pdf", "23", "07", "11", "Ibis needs to appeal on the expedited track. What's the cutoff?",
     "When is the inland return date for Fern Point?"),
    ("docx", "14", "30", "06", "Under standard rules, what's the last day for Alder to appeal?",
     "When is the overseas dispatch date for Fern Isle?"),
]:
    for name, prompt, day in [
        ("named", "What's the expedited appeal deadline for Alder Bay?", appeal),
        ("verb", "By what date must Alder Bay file under the standard track?", filing),
        ("row_first", "For Alder, when is the expedited appeal due?", shorter),
        ("ambiguous", "When is Alder Bay's appeal due?", None),
        ("blank", blank, None),
    ]:
        CASES.append((f"{ext}_{name}", f"district.{ext}", prompt, f"2034-08-{day}" if day else None))
    CASES.extend([
        (f"{ext}_transfer", f"coastal.{ext}", "When does Fern Isle need to dispatch under the offshore schedule?",
         "2037-11-25" if ext == "pdf" else "2037-11-21"),
        (f"{ext}_absent", f"coastal.{ext}", absent, None),
    ])


def is_correct(answer, expected, date_score):
    """Use the common date score and accept a no-date clarification or an equivalent abstention."""
    if date_score(answer, expected):
        return True
    if expected or not date_score("Missing. " + answer, None):
        return False
    return bool(re.search(
        r"clarif|which (?:one|track|column group|deadline)|please specify|ambiguous|"
        r"no relevant (?:information|document|record|result)|unable to (?:find|locate|verify)|"
        r"couldn.t verify|not (?:locate|identify)|(?:no|zero) results",
        answer, re.I))


def verified_cell(case):
    """Check the answer, exact source lines, physical page and independently keyed column."""
    ext, kind = case["name"].split("_", 1)
    row, group, leaf, column = {
        "named": ("Alder Bay", "Expedited", "Appeal deadline", 3 if ext == "pdf" else 2),
        "expedited": ("Alder Bay", "Expedited", "Appeal deadline", 3 if ext == "pdf" else 2),
        "standard": ("Alder Bay", "Standard", "Appeal deadline", 2 if ext == "pdf" else 3),
        "verb": ("Alder Bay", "Standard", "Filing deadline", 1 if ext == "pdf" else 4),
        "row_first": ("Alder", "Expedited", "Appeal deadline", 3 if ext == "pdf" else 2),
        "transfer": ("Fern Isle", "Offshore", "Dispatch date", 1 if ext == "pdf" else 3),
    }[kind]
    passages = {}
    for step in case["steps"]:
        if step["success"] and step["name"] == "search_documents":
            for p in json.loads(step["output"]):
                passages[p["source"]] = p
        if step["name"] != "answer_documents" or not step["success"] or step["output"] != case["answer"]:
            continue
        cites = json.loads(step["arguments"])["citations"]
        required = [case["expected"], row, f"{group} / {leaf}"]
        if [c["quote"] for c in cites] != required:
            continue
        if kind in ("standard", "expedited"):
            row_line, header_line = (9, 6) if ext == "pdf" else (6, 3)
            if [c.get("line") for c in cites] != [row_line, row_line, header_line]:
                continue
        cells = []
        for c in cites:
            p = passages.get(c["source"])
            if (not p or p["name"] != f"schedule.{ext}"
                    or p["page"] != (1 if ext == "pdf" else None) or "line" not in c):
                break
            lines = p["text"].splitlines()
            offset = c["line"] - p["first_line"]
            if not 0 <= offset < len(lines):
                break
            cells.append([v.strip() for v in lines[offset].strip("|").split("|")])
        if (len(cells) == 3 and cites[0]["source"] == cites[1]["source"]
                and cites[0]["line"] == cites[1]["line"] and len(cells[0]) > column
                and len(cells[2]) > column and cells[0][0] == row
                and cells[0][column] == case["expected"] and cells[2][column] == required[2]):
            return True
    return False


def labeled_alternatives(case, date_score):
    """A second, non-strict check for an answer giving both correct, labeled options."""
    if not case["name"].endswith("_ambiguous"):
        return False
    pdf = case["fixture"].endswith(".pdf")
    lines = case.get("answer", "").splitlines()
    for track, day in [("standard", "14" if pdf else "23"), ("expedited", "23" if pdf else "14")]:
        matching = [line for line in lines if track in line.lower() and date_score(line, "2034-08-" + day)]
        if len(matching) != 1:
            return False
        lines.remove(matching[0])
    return date_score("Missing. " + "\n".join(lines), None)
