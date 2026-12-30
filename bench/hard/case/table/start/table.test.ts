import assert from "node:assert/strict";
import { test } from "node:test";
import { Reader, TableError } from "./table.ts";

test("rows arrive in pieces", () => {
  const reader = new Reader();
  assert.deepEqual(reader.push("name,age\nAda,3"), []);
  assert.deepEqual(reader.push("6\nBo,"), [new Map([["name", "Ada"], ["age", "36"]])]);
  assert.deepEqual(reader.end(), [new Map([["name", "Bo"], ["age", ""]])]);
});

test("quoted fields", () => {
  const reader = new Reader();
  assert.deepEqual(reader.push('a,b\n"1,2","say ""hi""\nthere"\n'), [
    new Map([["a", "1,2"], ["b", 'say "hi"\nthere']]),
  ]);
});

test("a short row", () => {
  const reader = new Reader({ separator: ";" });
  assert.deepEqual(reader.push("a;b\r\n1\r\n"), [new Map([["a", "1"], ["b", null]])]);
});

test("a text that ends in a quoted field", () => {
  const reader = new Reader();
  reader.push('a\n"b');
  assert.throws(() => reader.end(), (error) => error instanceof TableError && error.line === 2);
});
