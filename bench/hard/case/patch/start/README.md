# Patch

`apply(text, patch)` changes a text by a patch in the unified form that `diff -u` and `git diff`
write, and returns the new text. `apply(text, patch, reverse=True)` takes the patch back.

## Lines

A line ends with `"\n"` and with nothing else: `"\r"` and every other sign belong to the line. The
last line of a text may have no line break. The line break is part of a line: `"a\n"` and a last
`"a"` without one are not the same line.

## The patch

- Lines before the first hunk are headings, and they do not matter.
- A hunk begins with `@@ -a,b +c,d @@`, perhaps with more after it. `a` is the first old line and
  `b` how many there are, `c` and `d` the same for the new ones. `,b` or `,d` left out means 1. If
  `b` is 0, `a` is the line after which the new lines go, and 0 is the front of the text.
- Then come its lines: a space and an unchanged line, `-` and an old one, or `+` and a new one. A
  line of the patch with nothing in it at all is an unchanged empty line.
- A line that starts with `\` says that the line right before it has no line break.
- A hunk ends as soon as it has its `b` old and `d` new lines, unchanged ones counted in both. After
  it, and the `\` that may still belong to it, comes the next hunk or the end of the patch.
- The last line of the patch itself may have no line break.

## Finding the place

- All places are counted in the text as it was given. A hunk is expected at its stated line, moved
  by as much as the hunk before it was found away from its own stated line.
- If its old lines (unchanged ones included) are not there, it goes to the nearest place where they
  are, and of two equally near ones to the earlier. It never goes to a place before the end of the
  hunk before it.

## Errors

`PatchError` has the number of the hunk in `hunk`, counted from 1, and nothing is changed.

- The hunk cannot be read: a wrong first line, a line with another sign, too few or too many lines. A
  line after a hunk that does not start with `@@` is one too many of that hunk.
- Its old lines are nowhere they may be.
- One of its new lines has no line break but would not be the last line of the new text.
- A patch without any hunk is a `PatchError` with `hunk` 0.
