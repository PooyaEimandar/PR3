import unittest

from patch import PatchError, apply

TEXT = "one\ntwo\nthree\nfour\n"
PATCH = """\
--- a
+++ b
@@ -1,3 +1,3 @@
 one
-two
+2
 three
"""


class Patches(unittest.TestCase):
    def test_a_change(self):
        self.assertEqual(apply(TEXT, PATCH), "one\n2\nthree\nfour\n")

    def test_taking_back(self):
        self.assertEqual(apply("one\n2\nthree\nfour\n", PATCH, reverse=True), TEXT)

    def test_a_text_that_has_moved(self):
        self.assertEqual(apply("zero\n" + TEXT, PATCH), "zero\none\n2\nthree\nfour\n")

    def test_lines_that_are_not_there(self):
        with self.assertRaises(PatchError) as caught:
            apply("one\nthree\n", PATCH)
        self.assertEqual(caught.exception.hunk, 1)

    def test_no_line_break_at_the_end(self):
        patch = "@@ -1 +1 @@\n-a\n\\ No newline at end of file\n+b\n"
        self.assertEqual(apply("a", patch), "b\n")
