import hashlib
import json
from pathlib import Path
import unittest

from merged_deadlines import CASES, FOLLOWUPS, HASHES, is_correct, labeled_alternatives, verified_cell
from table_deadlines import score


class MergedTableChecks(unittest.TestCase):
    def test_frozen_inputs_and_inverse_answers(self):
        fixtures = Path(__file__).parent / "fixtures/merged-deadlines"
        for filename, digest in HASHES.items():
            self.assertEqual(hashlib.sha256((fixtures / filename).read_bytes()).hexdigest(), digest)
        cases = {name: (prompt, expected) for name, _, prompt, expected in CASES}
        self.assertEqual(len(cases), 14)
        for name in ["named", "verb", "row_first", "transfer"]:
            pdf, word = cases[f"pdf_{name}"], cases[f"docx_{name}"]
            self.assertEqual(pdf[0], word[0])
            self.assertNotEqual(pdf[1], word[1])

    def test_clarification_and_equivalent_abstentions(self):
        for answer in ["Which column group should I use?", "No relevant information was found."]:
            self.assertTrue(is_correct(answer, None, score))
            self.assertFalse(is_correct(answer + " Another date is 2034-08-14.", None, score))
            self.assertFalse(is_correct(answer, "2034-08-14", score))
        self.assertFalse(is_correct("Maximum turns reached without a final answer.", None, score))

    def test_each_one_word_choice_identifies_opposite_dates_in_the_two_files(self):
        keys = {(file, choice): expected for _, file, choice, expected in FOLLOWUPS}
        self.assertEqual(len(keys), 4)
        for choice, opposite in [("standard", "expedited"), ("expedited", "standard")]:
            expected = keys["district.pdf", choice]
            self.assertEqual(expected, keys["district.docx", opposite])
            self.assertNotEqual(expected, keys["district.docx", choice])
            self.assertFalse(score(f"{expected} or {keys['district.pdf', opposite]}", expected))

    def test_followup_citation_joins_the_right_row_and_parent_column(self):
        date = "2034-08-14"
        title = "Standard / Appeal deadline"
        passage = dict(source="r", name="schedule.pdf", page=1, first_line=6,
                       text=f"| Site | Filing | {title} | Other |\n\n\n| Alder Bay | A | {date} | B |")
        cites = [dict(source="r", line=line, quote=quote)
                 for line, quote in [(9, date), (9, "Alder Bay"), (6, title)]]
        case = dict(name="pdf_standard", expected=date, answer="verified", steps=[
            dict(name="search_documents", success=True, output=json.dumps([passage])),
            dict(name="answer_documents", success=True, output="verified", arguments=json.dumps({"citations": cites})),
        ])
        self.assertTrue(verified_cell(case))
        passage["text"] = passage["text"].replace(f"| A | {date} |", f"| {date} | A |")
        case["steps"][0]["output"] = json.dumps([passage])
        self.assertFalse(verified_cell(case))

    def test_both_labeled_tracks_are_reported_separately_from_an_abstention(self):
        case = dict(name="pdf_ambiguous", fixture="district.pdf",
                    answer="Standard: August 14, 2034\nExpedited: August 23, 2034")
        self.assertTrue(labeled_alternatives(case, score))
        self.assertFalse(is_correct(case["answer"], None, score))
        case["fixture"] = "district.docx"
        self.assertFalse(labeled_alternatives(case, score))
