import difflib
import random
import unittest

from patch import PatchError, apply


def split(text):
    """The lines with their line breaks."""
    parts = text.split("\n")
    return [part + "\n" for part in parts[:-1]] + parts[-1:] * bool(parts[-1])


def diff(old, new, context=3):
    said = []
    for line in difflib.unified_diff(split(old), split(new), "a", "b", n=context):
        said.append(line if line.endswith("\n") else line + "\n\\ No newline at end of file\n")
    return "".join(said)


class Hidden(unittest.TestCase):
    def fails(self, hunk, text, patch, **more):
        with self.assertRaises(PatchError, msg=patch) as caught:
            apply(text, patch, **more)
        self.assertEqual(caught.exception.hunk, hunk, patch)

    def test_only_line_breaks_end_lines(self):
        text = "a\r\nb\x0cc\u2028d\r\n\x1ce\n"
        self.assertEqual(
            apply(text, "@@ -1,3 +1,3 @@\n a\r\n-b\x0cc\u2028d\r\n+x\x85y\n \x1ce\n"),
            "a\r\nx\x85y\n\x1ce\n",
        )
        self.fails(1, "a\r\nb\n", "@@ -1 +1 @@\n-a\n+c\n")

    def test_the_last_line(self):
        end = "\\ No newline at end of file\n"
        self.assertEqual(apply("a\nb", f"@@ -2 +2 @@\n-b\n{end}+c\n{end}"), "a\nc")
        self.assertEqual(apply("a\nb\n", f"@@ -2 +2 @@\n-b\n+c\n{end}"), "a\nc")
        self.assertEqual(apply("a\nb", f"@@ -1,2 +1,2 @@\n-a\n+c\n b\n{end}"), "c\nb")
        self.assertEqual(apply("a\nb", f"@@ -2 +2,2 @@\n-b\n{end}+b\n+c\n{end}".rstrip("\n")), "a\nb\nc")
        self.fails(1, "a\nb", "@@ -2 +2 @@\n-b\n+c\n")
        self.fails(1, "a\nb\n", f"@@ -2 +2 @@\n-b\n{end}+c\n")
        self.fails(1, "a\nb\n", f"@@ -1 +1 @@\n-a\n+c\n{end}")
        self.fails(1, "a\n", f"@@ -0,0 +1 @@\n+c\n{end}")
        self.assertEqual(apply("a", "@@ -1 +1 @@\n-a\n\\ anything\n+b"), "b\n")

    def test_empty_texts(self):
        self.assertEqual(apply("", "@@ -0,0 +1,2 @@\n+a\n+b\n"), "a\nb\n")
        self.assertEqual(apply("a\nb\n", "@@ -1,2 +0,0 @@\n-a\n-b\n"), "")
        self.assertEqual(apply("", "@@ -1,2 +0,0 @@\n-a\n-b\n", reverse=True), "a\nb\n")
        self.assertEqual(apply("a\nb\n", "@@ -1,0 +2 @@\n+x\n"), "a\nx\nb\n")
        self.assertEqual(apply("a\nb\n", "@@ -0,0 +1 @@\n+x\n"), "x\na\nb\n")
        self.assertEqual(apply("a\nb\n", "@@ -2,0 +3 @@\n+x\n"), "a\nb\nx\n")

    def test_what_a_hunk_looks_like(self):
        self.assertEqual(apply("a\n\nb\n", "@@ -1,3 +1,3 @@ def f():\n a\n\n-b\n+c\n"), "a\n\nc\n")
        self.assertEqual(apply("-- a\n", "@@ -1 +1 @@\n--- a\n+++ b\n"), "++ b\n")
        self.assertEqual(apply("@@ x\n", "@@ -1 +1 @@\n-@@ x\n+@@ -1 +1 @@\n"), "@@ -1 +1 @@\n")
        head = "diff --git a b\nindex 1..2\n-x\n+y\n z\n\n--- a\n+++ b\n"
        self.assertEqual(apply("a\n", head + "@@ -1 +1 @@\n-a\n+b\n"), "b\n")

    def test_patches_that_cannot_be_read(self):
        good = "@@ -1 +1 @@\n-a\n+b\n"
        text = "a\nb\nc\n"
        for patch in ("", "\n", "--- a\n+++ b\n", "hello"):
            self.fails(0, text, patch)
        for patch in (
            "@@ -1 @@\n-a\n", "@@ -x +1 @@\n-a\n+b\n", "@@ hello\n", "@@ -1,2 +1 @@\n-a\n+b\n",
            "@@ -1 +1,2 @@\n-a\n+b\n", "@@ -1 +1 @@\n-a\n+b\n+c\n", "@@ -1 +1 @@\n-a\n-b\n+c\n",
            "@@ -1 +1 @@\n*a\n+b\n", "@@ -1 +1 @@\n\\ No newline\n-a\n+b\n", "@@ -1 +1 @@\n",
            good + "hello\n", good + " b\n", "@@ -1,2 +1 @@\n a\n b\n",
        ):
            self.fails(1, text, patch)
        self.fails(2, text, good + "@@ -2 +2 @@\n b\n b\n")
        self.fails(2, text, good + "@@ nothing\n")
        self.fails(2, text, good + "@@ -3 +3 @@\n-x\n+y\n")

    def test_the_nearest_place(self):
        patch = "@@ -4 +4 @@\n-x\n+y\n"
        self.assertEqual(apply("a\na\nx\na\nx\na\n", patch), "a\na\ny\na\nx\na\n")
        self.assertEqual(apply("x\na\na\na\nx\na\n", patch), "x\na\na\na\ny\na\n")
        self.assertEqual(apply("x\n", patch), "y\n")
        self.assertEqual(apply("a\n" * 50 + "x\n", patch), "a\n" * 50 + "y\n")
        self.assertEqual(apply("x\n" * 5, patch), "x\nx\nx\ny\nx\n")

    def test_each_hunk_follows_the_one_before(self):
        patch = "@@ -1 +1 @@\n-a\n+b\n@@ -5 +5 @@\n-x\n+y\n"
        # The first is found 2 lines further on, so the second is expected at line 7.
        text = "0\n0\na\n0\nx\n0\n0\n0\nx\n"
        self.assertEqual(apply(text, patch), "0\n0\nb\n0\ny\n0\n0\n0\nx\n")
        text = "0\n0\na\nx\n0\n0\n0\nx\n0\n"
        self.assertEqual(apply(text, patch), "0\n0\nb\nx\n0\n0\n0\ny\n0\n")
        # Lines a hunk adds or removes do not move the next one.
        patch = "@@ -1 +1,4 @@\n-a\n+b\n+b\n+b\n+b\n@@ -3 +6 @@\n-x\n+y\n"
        self.assertEqual(apply("a\nx\nx\nx\nx\nx\n", patch), "b\nb\nb\nb\nx\ny\nx\nx\nx\n")

    def test_never_before_the_end_of_the_last_hunk(self):
        patch = "@@ -3 +3 @@\n-x\n+y\n@@ -4 +4 @@\n-x\n+z\n"
        self.assertEqual(apply("x\n0\nx\n0\n0\n0\nx\n", patch), "x\n0\ny\n0\n0\n0\nz\n")
        self.fails(2, "x\n0\nx\n0\n0\n", patch)
        # Not in what the hunk before has put in, either.
        patch = "@@ -1 +1,2 @@\n-a\n+x\n+x\n@@ -2 +3 @@\n-x\n+z\n"
        self.fails(2, "a\nb\n", patch)
        patch = "@@ -1,2 +1,2 @@\n-a\n+b\n x\n@@ -3 +3 @@\n-x\n+z\n"
        self.fails(2, "a\nx\n0\n", patch)

    def test_taking_back(self):
        patch = "@@ -1,0 +2,2 @@\n+x\n+y\n@@ -3,2 +5 @@\n-c\n-d\n+e\n"
        old, new = "a\nb\nc\nd\n", "a\nx\ny\nb\ne\n"
        self.assertEqual(apply(old, patch), new)
        self.assertEqual(apply(new, patch, reverse=True), old)
        self.fails(1, old, patch, reverse=True)

    def test_any_patch_there_and_back(self):
        rnd = random.Random(11)
        for _ in range(600):
            def lines(most):
                return "".join(rnd.choice("abcd") + rnd.choice(["\n", "\r\n", "\n\n"])
                               for _ in range(rnd.randint(0, most)))

            old = lines(12)
            parts = split(old)
            for _ in range(rnd.randint(0, 4)):
                at = rnd.randint(0, len(parts))
                parts[at : at + rnd.randint(0, 2)] = split(lines(2))
            new = "".join(parts)
            if rnd.random() < 0.3:
                old = old.removesuffix("\n")
            if rnd.random() < 0.3:
                new = new.removesuffix("\n")
            if old == new:
                continue
            patch = diff(old, new, rnd.randint(0, 3))
            self.assertEqual(apply(old, patch), new, (old, patch))
            self.assertEqual(apply(new, patch, reverse=True), old, (new, patch))
