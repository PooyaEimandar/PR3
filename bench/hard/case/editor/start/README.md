# Editor

The text of an editor with undo, redo and marks. No screen, no keys.

```python
editor = Editor("hello", limit=100)
editor.insert(5, "!")
editor.delete(0, 1)
editor.text          # "ello!"
editor.undo()        # True
editor.text          # "hello!"
```

## Changes

- Places are counted from 0 to the length of the text. `insert(at, text)` puts text in at a
  place, `delete(start, end)` removes from `start` up to but not including `end`.
- A place outside the text, or a `start` after `end`, is a `ValueError`, and nothing changes.
- Inserting an empty text or deleting nothing makes no step.

## Undo

- Each insert or delete is one step, but typing joins: an insert of one character joins the step
  before if that step has only inserts of one character, this one goes in directly behind the
  last of them, and the last one was not a line break (`"\n"`). In the same way a delete of one
  character joins the step before if that step has only deletes of one character, and this
  character stood directly in front of the last one deleted.
- Nothing joins a step across an `undo` or `redo` that did something. Setting or reading marks
  does not get in the way.
- `undo()` takes back the last step and `redo()` does it again. Both return whether there was one.
  A new step drops everything that could be redone.
- Only the last `limit` steps can be undone.

## Groups

- Everything changed inside `with editor.group():` is one step. Groups may be inside each other,
  and only the outermost one makes a step. A group without changes makes none. Nothing joins the
  step of a group, and a group joins no step.
- If an exception leaves a group, the group is taken back: the text and all marks are as they were
  when that group began, also if it is inside another one. The exception goes on. If it was the
  outermost group there is no new step, and what could be redone before still can.
- `undo` and `redo` inside a group are a `RuntimeError`.

## Marks

- `mark(name, at)` sets a mark, or moves the one with this name. `where(name)` gives its place, and
  a `KeyError` if there is none. A place outside the text is a `ValueError`.
- A mark moves with its text. Text put in in front of it moves it on, and text put in exactly at
  it does not, unless the mark was set with `mark(name, at, after=True)`. If the text around a mark
  is deleted, the mark ends up where the text was.
- `undo` puts every mark back to where it was right before the step, and `redo` to where it was
  right after it. A mark set since then, also one set again by the same name, has no such place: it
  moves as it would for any insert or delete.
