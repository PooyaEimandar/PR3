# Sheet

A small spreadsheet. `sheet.set("B2", "=A1+1")` fills a cell, `sheet.get("B2")` gives its
value.

## Cells

- A cell name is one or two letters, in either case, and a row from 1 to 9999 without leading
  zeros. `a1` and `A1` are the same cell. `set` with any other name returns `false` and
  changes nothing, and `get` gives `Empty` for it.
- Text that starts with `=` is a formula.
- Other text that is a number once the spaces around it are gone is a `Number`: an optional
  `-`, digits, and optionally a point with more digits after it. Nothing else is a number.
- Blank text empties the cell. Everything else is a `Text`, kept as it was written.

## Formulas

- A formula has numbers (written as in a cell, without the `-`), cell names, `+ - * / ^`, a
  minus in front of a value, parentheses and functions. Spaces may stand between these parts.
- `^` binds strongest and groups from the right: `2^3^2` is 512. A minus in front of a value
  comes next: `-2^2` is -4, and `2^-1` and `2*-3` are allowed. Then come `*` and `/`, then `+`
  and `-`, both grouped from the left.
- An empty cell counts as 0.
- The functions are `SUM`, `MIN`, `MAX` and `COUNT`, in either case, with one or more
  arguments separated by commas. An argument is a range such as `A1:B3` or a formula of its
  own. The corners of a range may come in any order. An argument that is nothing but a cell
  name is a range of that one cell.
- A function skips the empty cells and the texts in its ranges. `COUNT` gives how many numbers
  there are. `MIN` and `MAX` of no numbers are 0.

## Errors

- `Syntax`: the formula cannot be read. A wrong cell name, an unknown function and a range
  outside a function are such errors too.
- `Cycle`: the cell needs its own value, directly, through other cells or through a range.
  Every cell on such a circle gives `Cycle`, whatever else is wrong with it. A formula with a
  `Syntax` error needs no cells.
- `Type`: a calculation with a text, or a result that is not a finite number.
- `DivideByZero`: a division by zero.
- An error in a cell is also the error of every formula that uses the cell, functions
  included. When there are several, the one furthest to the left in the formula wins, and in a
  range the first one row by row from the top left. The error of the calculation itself comes
  after those of its two sides.

## Speed

A column of 9,999 formulas that each use the cell above them twice is read within two seconds,
also in a debug build, starting from the last one.
