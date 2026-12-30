# Table

Reads a table from CSV text that arrives in pieces, for example from a slow download.

```ts
const reader = new Reader();
reader.push("name,age\nAda,3"); // []
reader.push("6\n");             // [Map { "name" => "Ada", "age" => "36" }]
reader.end();                   // []
```

`new Reader({ separator: ";" })` takes another separator, which is one character. `push` returns
the rows that this piece has completed, and `end` the row that may be left. Where the text is cut
into pieces never changes the rows or the errors.

## Text

- A row ends with `\n` or `\r\n`. The last one may end with the text. A `\r` without a `\n` right
  after it is an ordinary character.
- A row is complete once its `\n` has arrived.
- Fields are separated by the separator and keep their spaces.
- A field whose first character is `"` is quoted. It ends at the next single `"`, and `""` inside it
  stands for one `"`. Separators and line breaks inside it are part of the field, as they are.
- After the closing `"` comes a separator, the end of the row or the end of the text.
- A `"` that is not the first character of a field is an ordinary character.
- A row with no characters at all is skipped. A row that is only `""` is not: it has one empty field.
- A `\uFEFF` at the very start of the text is dropped.

## Rows

- The first row that is not skipped holds the names of the columns. Every later one becomes a `Map`
  from name to field, with all names in the order of the columns.
- If a row has fewer fields than there are columns, the ones that are missing are `null`.

## Errors

A `TableError` has the `line` it was found on, counted from 1. Every `\n` starts a new line, quoted or
not. Its `rows` are the rows this call had already completed.

- A row with more fields than there are columns. The line is the one on which the row begins.
- Two columns with the same name. The line is the one on which that row begins.
- Something else after a closing `"`. The line is the one it stands on.
- The text ends inside a quoted field. The line is the one on which the field begins.

After an error, every further call throws the same error again, with no rows. After `end`, `push`
and `end` throw an `Error` that is no `TableError`.

A field of 5 million characters that arrives in pieces of 10 takes less than two seconds.
