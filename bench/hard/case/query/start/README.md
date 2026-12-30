# Query

Asks questions about a list of dicts in a small language.

```python
query("SELECT name, age WHERE age >= 18 ORDER BY age DESC, name LIMIT 2", people)
```

The result is a list of dicts whose keys are in the order they were asked for. The rows given in
are never changed.

## Language

    SELECT items [WHERE condition] [GROUP BY columns] [ORDER BY keys] [LIMIT number]

- Words of the language are read in any case, `select` as well as `SELECT`. Column names are
  letters, digits and `_`, do not start with a digit, and keep their case. A word of the language
  is never a column name.
- `items` is `*` or a list separated by commas. An item is a column or `COUNT(*)`,
  `COUNT(column)`, `SUM(column)`, `MIN(column)`, `MAX(column)` or `AVG(column)`, and may be
  followed by `AS name`. Without a name a total is called what it is, in capitals and without
  spaces: `COUNT(*)`, `SUM(age)`. Two items with the same name are an error.
- `*` gives every row a copy of itself as it is.
- Values are whole numbers and decimals with an optional `-` in front, texts in `'...'` with
  `''` for a quote inside, `TRUE`, `FALSE` and `NULL`.
- Everything else, also anything left over at the end, is a `QueryError`.

## Conditions

- `=`, `!=`, `<`, `<=`, `>` and `>=` between two sides, each a column or a value; `IS NULL`,
  `IS NOT NULL`, `IN (value, ...)` and `NOT IN (value, ...)` after a side; `NOT`, `AND`, `OR` and
  parentheses. `NOT` binds strongest, then `AND`, then `OR`.
- A column that a row does not have is NULL there. None in a row is NULL too.
- A comparison with NULL is unknown, neither true nor false. `NOT` unknown is unknown. `AND` is
  false if one side is false, and otherwise unknown if one side is unknown. `OR` is true if one
  side is true, and otherwise unknown if one side is unknown.
- `x IN (a, b)` means `x = a OR x = b`, and `NOT IN` is its opposite, both also for unknown.
- `WHERE` keeps only the rows for which the condition is true.
- Numbers, texts and truth values are three kinds, and TRUE is not 1. Values of two kinds are
  not equal, and `<`, `<=`, `>` and `>=` between them are a `QueryError`.

## Groups

- With `GROUP BY`, or with a total among the items, every group of rows gives one row. Groups come
  in the order of their first rows. NULLs form one group, and values of two kinds are never in one.
- Without `GROUP BY` all rows together are one group, also when there are none.
- A plain column among the items must then be one of the `GROUP BY` columns, and `*` is not
  allowed. Both are a `QueryError`, also when there are no rows.
- `COUNT(*)` counts rows. All other totals leave NULLs out. `COUNT` of nothing is 0, the others of
  nothing are NULL.
- `SUM` and `AVG` of anything but numbers, and `MIN` and `MAX` of values of two kinds, are a
  `QueryError`. `AVG` is always a float.

## Order

- `ORDER BY` lists names of the result, each optionally with `ASC` or `DESC`. For `SELECT *` it
  lists columns. Any other name is a `QueryError`.
- Rows that are equal in all keys stay in their order, also with `DESC`.
- NULL comes before everything else, with `DESC` after it. Values of two kinds in one key are a
  `QueryError`.
- `LIMIT` takes a whole number from 0 up and keeps that many rows from the front.
