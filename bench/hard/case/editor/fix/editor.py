"""Text with undo, redo and marks. The README holds the rules."""

from contextlib import contextmanager
from dataclasses import dataclass, field


@dataclass
class Mark:
    at: int
    after: bool


@dataclass
class Step:
    #: Each is a place, the text removed there and the text put in.
    changes: list = field(default_factory=list)
    #: Places of the marks right before and right after, by the mark itself and not its name.
    before: list = field(default_factory=list)
    after: list = field(default_factory=list)
    #: More typing may join.
    open: bool = False


class Editor:
    def __init__(self, text="", limit=100):
        self.text = text
        self._limit = limit
        self._marks = {}
        self._done = []
        self._undone = []
        self._group = None

    def _place(self, at):
        if not 0 <= at <= len(self.text):
            raise ValueError(f"{at} is outside the text")

    def insert(self, at, text):
        self._place(at)
        if text:
            self._change(at, "", text)

    def delete(self, start, end):
        self._place(start)
        self._place(end)
        if start > end:
            raise ValueError("the start is after the end")
        if start < end:
            self._change(start, self.text[start:end], "")

    def _change(self, at, old, new):
        step = self._group
        if step is None:
            step = self._done[-1] if self._done else None
            if not (step and step.open and self._joins(step.changes[-1], at, old, new)):
                step = Step(before=self._places(), open=len(old) + len(new) == 1)
                self._add(step)
        self._apply(at, old, new)
        step.changes.append((at, old, new))
        step.after = self._places()

    @staticmethod
    def _joins(last, at, old, new):
        last_at, last_old, last_new = last
        if len(old) + len(new) != 1 or bool(new) != bool(last_new):
            return False
        return at == last_at + 1 and last_new != "\n" if new else at + 1 == last_at

    def _add(self, step):
        self._done.append(step)
        del self._done[: -self._limit]
        self._undone.clear()

    def _apply(self, at, old, new):
        self.text = self.text[:at] + new + self.text[at + len(old) :]
        for mark in self._marks.values():
            if mark.at > at:
                mark.at = max(at, mark.at - len(old))
            if mark.at > at or (mark.at == at and mark.after):
                mark.at += len(new)

    def _places(self):
        return [(mark, mark.at) for mark in self._marks.values()]

    def undo(self):
        return self._move(self._done, self._undone, True)

    def redo(self):
        return self._move(self._undone, self._done, False)

    def _move(self, source, target, back):
        if self._group is not None:
            raise RuntimeError("not inside a group")
        if not source:
            return False
        step = source.pop()
        step.open = False
        if source is self._done and source:
            source[-1].open = False
        target.append(step)
        for at, old, new in reversed(step.changes) if back else step.changes:
            self._apply(at, *((new, old) if back else (old, new)))
        for mark, at in step.before if back else step.after:
            mark.at = at
        return True

    @contextmanager
    def group(self):
        outermost = self._group is None
        if outermost:
            self._group = Step(before=self._places())
        step = self._group
        text, count = self.text, len(step.changes)
        marks, places = dict(self._marks), self._places()
        try:
            yield
        except BaseException:
            self.text, self._marks = text, marks
            for mark, at in places:
                mark.at = at
            del step.changes[count:]
            raise
        else:
            if outermost and step.changes:
                self._add(step)
        finally:
            step.after = self._places()
            if outermost:
                self._group = None

    def mark(self, name, at, after=False):
        self._place(at)
        self._marks[name] = Mark(at, after)

    def where(self, name):
        return self._marks[name].at
