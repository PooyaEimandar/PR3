# Ignore

Decides which files of a folder are left alone, by rules like those of a `.gitignore` file.

```rust
let rules = Rules::parse("*.log\n!keep.log\n");
rules.ignores("a/b.log", false)
```

A path is relative, with `/` between its parts and none at its ends. The second argument says
whether the path is a folder.

## Rules

- Each line is one rule. Blank lines and lines that start with `#` are none. Spaces at the end
  of a line are dropped.
- The last rule that fits a path decides. A rule ignores the path, or brings it back if the
  line starts with `!`.
- What is inside an ignored folder is ignored, and no rule brings it back.
- A `/` at the end of a rule makes it fit folders only. It does not count for the next point.
- A rule with a `/` at its start or in its middle is compared with the whole path. Any other
  rule is compared with the last part of the path, so it fits in every folder. A `/` at the
  start is not itself compared.

## Patterns

- `*` stands for any number of characters, also none, and `?` for one character. Neither
  stands for a `/`.
- `[abc]` stands for one of these characters, `[a-z]` for one in this span and `[!a-z]` for
  one that is not. Both may be mixed: `[a-cx]`. A `]` that comes first, also right after the
  `!`, is one of the characters, and so is a `-` that comes first or last. No `[...]` stands for a `/`. In a rule
  whose `[` is never closed, the rule fits nothing.
- `\` makes the next character an ordinary one, also inside `[...]`, and at the start of a
  line: `\#` and `\!`.
- `**` as a whole part of a rule stands for folders: `**/a` fits `a`, `x/a` and `x/y/a`, and
  `a/**/b` fits `a/b` and `a/x/y/b`. At the end, `a/**` fits everything inside `a`, at every
  depth, but not `a` itself. Any other `**` is the same as `*`.

## Speed

No rule makes a comparison slow: a path of 2,000 characters against a rule with 20 stars takes
well under a second.
