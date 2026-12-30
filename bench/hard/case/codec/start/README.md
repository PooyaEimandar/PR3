# Codec

Writes a value as bytes and reads it back. The bytes may come from anywhere, so `decode` must
survive all of them: it never panics, never uses much more memory than the bytes themselves,
and never overflows the stack.

```rust
let bytes = encode(&Value::Int(-3));
assert_eq!(decode(&bytes), Ok(Value::Int(-3)));
```

## Format

1. The four bytes `P`, `R`, `3`, `V` and one byte for the version, which is 2.
2. One value.
3. The checksum of all bytes before it, as four bytes with the lowest first. It starts at 1, and
   for each byte it is multiplied by 31 and the byte is added, all in 32 bits with wrap-around.

A value is one byte for its kind and then its content:

| Kind | Value | Content |
|---:|---|---|
| 0 | `Null` | nothing |
| 1 | `Bool(false)` | nothing |
| 2 | `Bool(true)` | nothing |
| 3 | `Int` | the number as a count: 0, -1, 1, -2, 2 … become 0, 1, 2, 3, 4 … |
| 4 | `Text` | the number of its bytes as a count, then the bytes in UTF-8 |
| 5 | `List` | how many values as a count, then the values |
| 6 | `Map` | how many entries as a count, then for each one its key and its value. A key is written like the content of a `Text`, without a kind |

A **count** is a number from 0 to 2^64 - 1 in groups of 7 bits, the lowest group first, one group
per byte. The highest bit of a byte says that another one follows. Only the shortest form is
right: a count of more than one byte does not end in a 0 byte.

The keys of a map are written in the order of their bytes, each once. If a `Map` in memory has a
key more than once, the last entry with it is written. `decode` accepts no other order.

## Errors

`decode` reports the first problem it meets, reading from the front:

- `NotOurs`: the first four bytes are not right, or there are fewer than four.
- `Version(n)`: the version is `n` and not 2.
- `Short`: the bytes end too early, anywhere after the first four. A length or a number of
  entries that is higher than the number of all bytes after it is `Short` at once.
- `Broken`: an unknown kind, a count that is too long or too high, text that is not UTF-8, a key
  out of order or twice.
- `Deep`: a list or map inside 64 others, whatever is in it. 64 inside each other are allowed.
- `Checksum`: the checksum is wrong.
- `Extra`: there are bytes after the checksum.
