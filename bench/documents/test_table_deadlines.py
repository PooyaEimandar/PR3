import unittest

from table_deadlines import score, verified_location


class DeadlineScoring(unittest.TestCase):
    def test_equivalent_date_forms_and_neighboring_dates(self):
        date = "2032-05-21"
        self.assertTrue(score("May 21, 2032 (2032-05-21)", date))
        self.assertFalse(score("2032-05-21 or 2032-05-13", date))
        self.assertFalse(score("That deadline is missing. Another date is May 13, 2032.", None))
        self.assertTrue(score("The requested cell is blank.", None))

    def test_correct_date_cannot_verify_a_heading_from_the_wrong_page(self):
        source = "[document:1:8:" + "a" * 32 + "]"
        answer = "\n\n".join(
            f"> {quote}\n\nSource: schedule.pdf · page 2, lines {line}–{line} {source}"
            for quote, line in [("2032-05-21", 9), ("Harbor East", 9), ("Appeal deadline", 7)]
        )
        case = dict(name="second_page", fixture="base.pdf", expected="2032-05-21")
        for text, expected in [(answer, True), (answer.replace("page 2, lines 7", "page 1, lines 7"), False)]:
            case.update(answer=text, steps=[dict(name="answer_documents", success=True, output=text)])
            self.assertEqual(verified_location(case), expected)
