import assert from "node:assert/strict";
import { test } from "node:test";
import { identityAnswer, researchReplyText, showRecordedResult } from "../src/identity-answer.ts";

const question = "Who is Mira Vale?";
const header = "Research findings";
const role = "Mira Vale is an illustrator of historical maps.";
const id = "document:1:1:" + "a".repeat(32);
const other = "document:2:1:" + "b".repeat(32);
const quote = (text: string, source = id) => `> ${text}\n\nSource: Archive · lines 1–2 [${source}]`;
const coverage = "Coverage: 1 cited source passages. Web off; using local documents and saved sources.";
const report = (...parts: string[]) => [header, ...parts, coverage].join("\n\n");

test("old and new reports display the same answer and preserve quoted source text", () => {
  const notice = "The analysis below is model-generated. The attached quotations are checked against saved sources.";
  const current = report("1.", quote(role), "2.", quote(notice));
  const legacy = current.replace(header, header + "\n\n" + notice);
  assert.equal(researchReplyText(legacy), current);
  assert.equal(researchReplyText(current), current);
  assert.equal(researchReplyText(notice), notice);
  assert.deepEqual(identityAnswer(question, researchReplyText(legacy))?.facts, [{text: role, source: id}]);
});

test("a direct lookup foregrounds an identifying fact and keeps its exact citation", () => {
  const raw = report("1.", quote("Mira Vale collects compasses."), "2.", quote(role));
  assert.deepEqual(identityAnswer(question, raw), { facts: [{text: role, source: id}], caveats: [] });
  assert.equal(identityAnswer("Who is Mira Vale? Include her projects and hobbies.", raw), null);
});

test("independent accounts, identity uncertainty and retrieval failures stay visible", () => {
  const caveat = "The sources do not establish that these are the same person.";
  const second = "Mira Vale is a physician.";
  const raw = report("1.", quote(role), "2.", quote(second, other), "Unresolved questions: " + caveat)
    .replace(coverage, "Coverage: 2 cited source passages. Web search incomplete: provider offline");
  assert.deepEqual(identityAnswer(question, raw), {
    facts: [{text: role, source: id}, {text: second, source: other}],
    caveats: [caveat, "Web search incomplete: provider offline"],
  });
});

test("missing evidence stays explicit and special notices preserve the full report", () => {
  const missing = "The saved sources do not identify Mira Vale.";
  assert.deepEqual(identityAnswer(question, report("No supported finding was established from the sources checked.", "Unresolved questions: " + missing)),
    {facts: [], caveats: [missing]});
  for (const part of [quote("Mira Valentine wrote the atlas."), quote("She wrote the atlas."), "> Unattributed statement.", "Conclusion: Ambiguous names.", "Choose the intended website."]) {
    assert.equal(identityAnswer(question, report("1.", part)), null);
  }
});

test("a lookup omits the routine memory receipt, while meaningful outcomes stay visible", () => {
  assert.equal(showRecordedResult(question, "No new memory saved"), false);
  assert.equal(showRecordedResult(question, "No new memory saved · Action outcome unknown"), true);
  assert.equal(showRecordedResult("Remember my preferred name", "No new memory saved"), true);
  assert.equal(showRecordedResult("Show the second document", "No new memory saved"), false);
  assert.equal(showRecordedResult("Show the second document", "Action outcome unknown"), true);
});
