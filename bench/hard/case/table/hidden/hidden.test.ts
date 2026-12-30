import assert from "node:assert/strict";
import { test } from "node:test";
import { Reader, TableError } from "./table.ts";

type Outcome = { rows: (string | null)[][]; names: string[][]; line?: number };

/** Reads `text` cut at `cuts`, and gives all rows and the line of the error. */
function read(text: string, cuts: number[], separator?: string): Outcome {
  const reader = separator ? new Reader({ separator }) : new Reader();
  const got: Outcome = { rows: [], names: [] };
  const add = (rows: Map<string, string | null>[]): void => {
    for (const row of rows) {
      got.rows.push([...row.values()]);
      got.names.push([...row.keys()]);
    }
  };
  try {
    let from = 0;
    for (const to of [...cuts, text.length]) {
      add(reader.push(text.slice(from, to)));
      from = to;
    }
    add(reader.end());
  } catch (error) {
    assert.ok(error instanceof TableError, String(error));
    add(error.rows);
    got.line = error.line;
  }
  return got;
}

/** The same rows and error, however the text is cut. */
function check(text: string, rows: (string | null)[][], line?: number, separator?: string): void {
  const every = Array.from({ length: Math.max(0, text.length - 1) }, (_, at) => at + 1);
  for (const cuts of [[], every, ...every.map((at) => [at])]) {
    const got = read(text, cuts, separator);
    assert.deepEqual(got.rows, rows, `${JSON.stringify(text)} cut at ${cuts}`);
    assert.equal(got.line, line, `the line of ${JSON.stringify(text)} cut at ${cuts}`);
  }
}

test("line breaks", () => {
  check("", []);
  check("a", []);
  check("a\n1\r\n2", [["1"], ["2"]]);
  check("a\n1\r", [["1\r"]]);
  check("a\n1\r2\n", [["1\r2"]]);
  check("a\n1\r\r\n", [["1\r"]]);
  check("\n\r\n\na\n\n1\n\r\n\n2\n\n", [["1"], ["2"]]);
  check("a,b\n\r,\r\n", [["\r", ""]]);
});

test("fields", () => {
  check("a,b\n 1 , 2\n", [[" 1 ", " 2"]]);
  check("a,b,c\n,,\n,\n", [["", "", ""], ["", "", null]]);
  check("a;b\n1,2;3\n", [["1,2", "3"]], undefined, ";");
  check("a\tb\n1\t\n", [["1", ""]], undefined, "\t");
  check("a|b\n1|2\n", [["1", "2"]], undefined, "|");
  check("a.b\n1.2\n", [["1", "2"]], undefined, ".");
});

test("quotes", () => {
  check('a,b\n"",""\n', [["", ""]]);
  check('a,b\n""\n', [["", null]]);
  check('a\n""""\n""""""\n', [['"'], ['""']]);
  check('a,b\n"1\r\n2","3,4"\n', [["1\r\n2", "3,4"]]);
  check('a,b\n1"2,3""\n', [['1"2', '3""']]);
  check('a,b\n "1", "2"\n', [[' "1"', ' "2"']]);
  check('"a ""x""","b\n"\r\n1,"2"', [["1", "2"]]);
  check('a\n"1"\r\n"2"', [["1"], ["2"]]);
});

test("a mark at the start", () => {
  check("\uFEFFa\n\uFEFF1\n", [["\uFEFF1"]]);
  check('\uFEFF"a"\n1\n', [["1"]]);
  assert.deepEqual(read("\uFEFFa\n1", []).names, [["a"]]);
  check("\uFEFF", []);
  check("\uFEFF\na\n1", [["1"]]);
});

test("names", () => {
  assert.deepEqual(read('b,"a,\n",__proto__, a\n1\n', []).names, [["b", "a,\n", "__proto__", " a"]]);
  check("a,b\n__proto__,constructor", [["__proto__", "constructor"]]);
  assert.deepEqual(read(",a\n1,2\n", []).names, [["", "a"]]);
});

test("errors", () => {
  check("a,b\n1,2\n3,4,5\n6,7", [["1", "2"]], 3);
  check('a,b\n\n"1\n\n2",3,4', [], 3);
  check("a,b\n1,2,", [], 2);
  check("a,b,a\n1\n", [], 1);
  check('\n\n"x\n",y,"x\n"\n', [], 3);
  check('a\n1\n"2"3\n', [["1"]], 3);
  check('a\n1\n"2\n\n"3\n', [["1"]], 5);
  check('a\n"1" \n', [], 2);
  check('a\n"1"\r2\n', [], 2);
  check('a\n"1"\r', [], 2);
  check('a\n1\n\n"2\n3', [["1"]], 4);
  check('a,b\n1,"2\n3""', [], 2);
  check('a,b\n"1\n",\n2,"', [["1\n", ""]], 4);
  check('"', [], 1);
});

test("after an error", () => {
  const reader = new Reader();
  let first: unknown;
  try {
    reader.push('a\n1\n"2"x\n3\n');
  } catch (error) {
    first = error;
  }
  assert.ok(first instanceof TableError && first instanceof Error);
  assert.deepEqual(first.rows, [new Map([["a", "1"]])]);
  for (const again of [() => reader.push("4\n"), () => reader.end(), () => reader.push("")]) {
    assert.throws(again, (error) => {
      return error instanceof TableError && error.line === 3 && error.rows.length === 0;
    });
  }
});

test("rows of an error are those of this call", () => {
  const reader = new Reader();
  assert.equal(reader.push("a\n1\n2\n").length, 2);
  assert.throws(() => reader.push("3\n4,5\n6\n"), (error) => {
    return error instanceof TableError && error.line === 5 && error.rows.length === 1;
  });
});

test("after the end", () => {
  const reader = new Reader();
  reader.push("a\n1");
  assert.equal(reader.end().length, 1);
  for (const again of [() => reader.push("2\n"), () => reader.end()]) {
    assert.throws(again, (error) => error instanceof Error && !(error instanceof TableError));
  }
});

test("a row is complete once its line break is there", () => {
  const reader = new Reader();
  assert.equal(reader.push("a\n1\r").length, 0);
  assert.equal(reader.push("\n").length, 1);
  assert.equal(reader.push('"2"').length, 0);
  assert.equal(reader.push("\n\n").length, 1);
  assert.equal(reader.end().length, 0);
});

test("a long field in small pieces", () => {
  const started = performance.now();
  for (const quote of ['"', ""]) {
    const reader = new Reader();
    reader.push(`a\n${quote}`);
    for (let n = 0; n < 500_000; n += 1) {
      reader.push("0123456789");
      if (n % 1_000 === 0) assert.ok(performance.now() - started < 8_000, `slow after ${n} pieces`);
    }
    reader.push(`${quote}\n`);
    assert.equal(reader.end().length, 0);
  }
  assert.ok(performance.now() - started < 8_000);
});
