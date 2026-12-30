"""Text with undo, redo and marks. The README holds the rules."""

from contextlib import contextmanager


class Editor:
    def __init__(self, text="", limit=100):
        self.text = text
        self.limit = limit
        self.marks = {}
        self.done = []
        self.undone = []

    def insert(self, at, text):
        self.done.append(self.text)
        self.text = self.text[:at] + text + self.text[at:]
        for name, place in self.marks.items():
            if place >= at:
                self.marks[name] = place + len(text)

    def delete(self, start, end):
        self.done.append(self.text)
        self.text = self.text[:start] + self.text[end:]
        for name, place in self.marks.items():
            if place >= end:
                self.marks[name] = place - (end - start)

    def undo(self):
        if not self.done:
            return False
        self.undone.append(self.text)
        self.text = self.done.pop()
        return True

    def redo(self):
        if not self.undone:
            return False
        self.done.append(self.text)
        self.text = self.undone.pop()
        return True

    @contextmanager
    def group(self):
        steps = len(self.done)
        yield
        del self.done[steps + 1 :]

    def mark(self, name, at, after=False):
        self.marks[name] = at

    def where(self, name):
        return self.marks[name]
