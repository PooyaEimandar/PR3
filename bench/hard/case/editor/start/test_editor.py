import unittest

from editor import Editor


class Editing(unittest.TestCase):
    def test_undo_and_redo(self):
        editor = Editor("hello")
        editor.insert(5, " world")
        editor.delete(0, 1)
        self.assertEqual(editor.text, "ello world")
        self.assertTrue(editor.undo())
        self.assertTrue(editor.undo())
        self.assertEqual(editor.text, "hello")
        self.assertFalse(editor.undo())
        self.assertTrue(editor.redo())
        self.assertEqual(editor.text, "hello world")

    def test_typing_is_one_step(self):
        editor = Editor()
        for at, sign in enumerate("abc"):
            editor.insert(at, sign)
        editor.undo()
        self.assertEqual(editor.text, "")

    def test_a_group_that_fails_is_taken_back(self):
        editor = Editor("abc")
        with self.assertRaises(OSError):
            with editor.group():
                editor.delete(0, 2)
                raise OSError
        self.assertEqual(editor.text, "abc")
        self.assertFalse(editor.undo())

    def test_marks_move(self):
        editor = Editor("one two")
        editor.mark("two", 4)
        editor.insert(0, "> ")
        self.assertEqual(editor.where("two"), 6)
        editor.undo()
        self.assertEqual(editor.where("two"), 4)
