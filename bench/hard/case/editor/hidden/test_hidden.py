import random
import unittest

from editor import Editor


def typed(text, start=""):
    editor = Editor(start)
    for sign in text:
        editor.insert(len(editor.text), sign)
    return editor


def steps(editor):
    """Every text on the way back, and all the way forward again."""
    back = []
    while editor.undo():
        back.append(editor.text)
    while editor.redo():
        pass
    return back


class Hidden(unittest.TestCase):
    def test_places(self):
        editor = Editor("abc")
        editor.insert(3, "d")
        editor.undo()
        for wrong in (
            lambda: editor.insert(4, "x"), lambda: editor.insert(-1, "x"), lambda: editor.insert(9, ""),
            lambda: editor.delete(2, 1), lambda: editor.delete(-1, 1), lambda: editor.delete(0, 4),
            lambda: editor.mark("m", 4), lambda: editor.mark("m", -1),
        ):
            with self.assertRaises(ValueError):
                wrong()
        with self.assertRaises(KeyError):
            editor.where("m")
        self.assertEqual(editor.text, "abc")
        self.assertFalse(editor.undo())
        self.assertTrue(editor.redo(), "a refused change drops nothing")
        self.assertEqual(editor.text, "abcd")

    def test_no_change_is_no_step(self):
        editor = Editor("abc")
        editor.insert(1, "x")
        editor.undo()
        editor.insert(1, "")
        editor.delete(2, 2)
        self.assertFalse(editor.undo())
        self.assertTrue(editor.redo())
        self.assertEqual(editor.text, "axbc")

    def test_typing(self):
        self.assertEqual(steps(typed("ab\ncd\n\ne")), ["ab\ncd\n\n", "ab\ncd\n", "ab\n", ""])
        editor = typed("ab")
        editor.insert(0, "x")
        editor.insert(1, "y")
        self.assertEqual(steps(editor), ["ab", ""])
        editor = typed("ab")
        editor.insert(1, "x")
        self.assertEqual(steps(editor), ["ab", ""])
        editor = Editor()
        editor.insert(0, "ab")
        editor.insert(2, "c")
        editor.insert(3, "d")
        editor.insert(4, "ef")
        editor.insert(6, "g")
        self.assertEqual(steps(editor), ["abcdef", "abcd", "ab", ""])

    def test_deleting(self):
        editor = Editor("abcdef")
        for end in (6, 5, 4):
            editor.delete(end - 1, end)
        self.assertEqual(steps(editor), ["abcdef"])
        editor = Editor("abcdef")
        editor.delete(2, 3)
        editor.delete(2, 3)
        self.assertEqual(steps(editor), ["abdef", "abcdef"])
        editor = Editor("abcdef")
        editor.delete(4, 6)
        editor.delete(3, 4)
        editor.delete(2, 3)
        self.assertEqual(steps(editor), ["abcd", "abcdef"])
        editor = Editor("a\nb")
        for end in (3, 2, 1):
            editor.delete(end - 1, end)
        self.assertEqual(steps(editor), ["a\nb"])
        editor = typed("abc")
        editor.delete(2, 3)
        editor.insert(2, "d")
        editor.insert(3, "e")
        self.assertEqual(steps(editor), ["ab", "abc", ""])

    def test_nothing_joins_across_undo(self):
        editor = typed("ab")
        editor.undo()
        editor.redo()
        editor.insert(2, "c")
        self.assertEqual(steps(editor), ["ab", ""])
        editor = typed("ab")
        editor.insert(0, "xy")
        editor.undo()
        editor.insert(2, "c")
        self.assertEqual(steps(editor), ["ab", ""])
        editor = typed("ab")
        editor.redo()
        editor.mark("m", 0)
        editor.where("m")
        editor.insert(2, "c")
        self.assertEqual(steps(editor), [""])

    def test_a_new_step_drops_redo(self):
        editor = typed("ab")
        editor.undo()
        editor.insert(0, "x")
        self.assertFalse(editor.redo())
        self.assertEqual(steps(editor), [""])

    def test_limit(self):
        editor = Editor(limit=2)
        for text in ("aa", "bb", "cc", "dd"):
            editor.insert(0, text)
        self.assertEqual(steps(editor), ["ccbbaa", "bbaa"])
        self.assertEqual(editor.text, "ddccbbaa")
        editor = Editor(limit=1)
        with editor.group():
            editor.insert(0, "aa")
            editor.insert(0, "bb")
        self.assertEqual(steps(editor), [""])

    def test_groups(self):
        editor = typed("ab")
        with editor.group():
            editor.insert(2, "c")
            with editor.group():
                editor.delete(0, 1)
            with editor.group():
                pass
        editor.insert(2, "d")
        editor.insert(3, "e")
        self.assertEqual(steps(editor), ["bc", "ab", ""])
        with editor.group():
            editor.mark("m", 1)
        self.assertEqual(steps(editor), ["bc", "ab", ""])
        with editor.group():
            editor.insert(4, "f")
        editor.insert(5, "g")
        self.assertEqual(steps(editor)[:2], ["bcdef", "bcde"])
        editor = typed("ab")
        with editor.group():
            pass
        editor.insert(2, "c")
        self.assertIn(steps(editor), ([""], ["ab", ""]))

    def test_undo_inside_a_group(self):
        editor = typed("ab")
        with editor.group():
            for wrong in (editor.undo, editor.redo):
                with self.assertRaises(RuntimeError):
                    wrong()
            editor.insert(0, "x")
        self.assertEqual(steps(editor), ["ab", ""])

    def test_failing_groups(self):
        editor = Editor("abc")
        editor.insert(3, "def")
        editor.undo()
        editor.mark("m", 2)
        with self.assertRaises(OSError):
            with editor.group():
                editor.insert(0, "xx")
                editor.mark("m", 0)
                editor.mark("new", 1)
                raise OSError
        self.assertEqual((editor.text, editor.where("m")), ("abc", 2))
        with self.assertRaises(KeyError):
            editor.where("new")
        self.assertTrue(editor.redo())
        self.assertEqual(editor.text, "abcdef")
        with editor.group():
            editor.insert(0, "1")
            try:
                with editor.group():
                    editor.delete(0, 5)
                    raise OSError
            except OSError:
                pass
            self.assertEqual((editor.text, editor.where("m")), ("1abcdef", 3))
            editor.insert(1, "2")
        self.assertEqual(editor.text, "12abcdef")
        self.assertEqual(steps(editor), ["abcdef", "abc"])
        with self.assertRaises(OSError):
            with editor.group():
                with editor.group():
                    editor.insert(0, "3")
                raise OSError
        self.assertEqual(steps(editor), ["abcdef", "abc"])
        editor.insert(0, "4")
        self.assertEqual(steps(editor), ["12abcdef", "abcdef", "abc"])

    def test_marks(self):
        editor = Editor("abcdef")
        editor.mark("before", 3)
        editor.mark("after", 3, after=True)
        editor.insert(3, "xx")
        self.assertEqual((editor.where("before"), editor.where("after")), (3, 5))
        editor.insert(4, "y")
        self.assertEqual((editor.where("before"), editor.where("after")), (3, 6))
        editor.delete(2, 7)
        self.assertEqual((editor.where("before"), editor.where("after")), (2, 2))
        editor.undo()
        self.assertEqual((editor.where("before"), editor.where("after")), (3, 6))
        editor.undo()
        editor.undo()
        self.assertEqual((editor.where("before"), editor.where("after")), (3, 3))
        for _ in range(3):
            editor.redo()
        self.assertEqual((editor.text, editor.where("before"), editor.where("after")), ("abef", 2, 2))
        editor.mark("end", 3)
        editor.delete(3 - 1, 3)
        self.assertEqual(editor.where("end"), 2)

    def test_marks_set_since(self):
        editor = Editor("abcdef")
        editor.mark("m", 5)
        editor.delete(1, 4)
        self.assertEqual(editor.where("m"), 2)
        editor.mark("m", 1)
        editor.mark("n", 2)
        editor.undo()
        self.assertEqual((editor.where("m"), editor.where("n")), (1, 5))
        editor.mark("n", 3)
        editor.redo()
        self.assertEqual((editor.where("m"), editor.where("n")), (1, 1))
        editor.undo()
        self.assertEqual((editor.where("m"), editor.where("n")), (1, 1))

    def test_any_changes_come_back(self):
        rnd = random.Random(3)
        for _ in range(300):
            start = "abc\ndef"[: rnd.randint(0, 7)]
            editor = Editor(start, limit=1000)
            places = {name: rnd.randint(0, len(start)) for name in "xyz"}
            for name, at in places.items():
                editor.mark(name, at, after=name == "z")

            def change():
                size = len(editor.text)
                if rnd.random() < 0.6 or not size:
                    editor.insert(rnd.randint(0, size), rnd.choice(["q", "\n", "rst"]))
                else:
                    at = rnd.randrange(size)
                    editor.delete(at, min(size, at + rnd.choice([1, 1, 3])))

            for _ in range(rnd.randint(1, 15)):
                if rnd.random() < 0.2:
                    with editor.group():
                        change()
                        change()
                else:
                    change()
            now = editor.text, [editor.where(name) for name in "xyz"]
            while editor.undo():
                pass
            self.assertEqual(editor.text, start)
            self.assertEqual({name: editor.where(name) for name in "xyz"}, places)
            while editor.redo():
                pass
            self.assertEqual((editor.text, [editor.where(name) for name in "xyz"]), now)
