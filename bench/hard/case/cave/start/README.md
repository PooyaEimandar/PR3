# Cave

The rules of a small digging game, without its pictures. The player collects every gem and
then leaves through the exit, while rocks and gems fall.

```rust
let mut cave = Cave::parse(map)?;
cave.step(Move::Left);       // the state after the step
cave.gems_left();            // gems still in the cave
cave.to_string();            // the map as it is now
```

## The map

| Sign | Cell |
|---|---|
| `#` | wall |
| `:` | earth |
| space | empty |
| `o` | rock |
| `*` | gem |
| `@` | player |
| `E` | exit |

- Rows are separated by line breaks, and a line break at the end adds no row. Short rows are
  filled up with walls. Everything outside the map is wall.
- `parse` fails if there is an unknown sign, or not exactly one player and one exit.
- `to_string` gives the rows with line breaks between them and none at the end. A player who
  has left stands on the exit and is still `@`. A player who was hit is `X`.

## A step

Rocks and gems are both called stones here. No stone is falling at the start.

1. **The player moves** `Up`, `Down`, `Left` or `Right`, or does `Wait`.
   - Into an empty cell or earth: the player moves there, and earth is gone for good.
   - Into a gem, falling or not: the player moves there and has collected it.
   - Into a rock: only to the left or right, only if the rock is not falling, and only if the
     cell behind it is empty. The rock moves there, still not falling, and the player follows.
   - Into the exit: only if no gems are left. The state is then `Won`, and the step ends at
     once: nothing falls any more.
   - Otherwise the player stays.
2. **Every stone has one turn**: row by row from the bottom row to the top one, and from left to
   right in a row. Each turn sees the map as the turns before it left it.
   - If the cell below is empty, the stone moves there and is now falling.
   - If the player is below and the stone is falling, the player is hit. The state is then
     `Lost`, the stone stays where it is, and the step ends at once.
   - If there is a stone below, the stone slides: if the cell to its left and the cell below
     that one are both empty, it moves to the lower one and is now falling. Otherwise the same
     to the right.
   - A stone that did none of these is not falling any more.

After `Won` or `Lost`, a step changes nothing and gives the same state again.

## Replay

`replay(map, "LLUW")` plays the moves `U`, `D`, `L`, `R` and `W` (wait) from the start, and
gives the state at the end and how many steps were played until it was won or lost, that last
one included. It fails if the map or any of the letters is wrong, also a letter after the end.
