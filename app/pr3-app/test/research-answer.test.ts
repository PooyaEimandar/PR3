import assert from "node:assert/strict";
import { test } from "node:test";
import { documentQuotes, researchAnswer, researchReplyText, showRecordedResult } from "../src/research-answer.ts";

const question = "Who is Mira Vale?";
const header = "Research findings";
const role = "Mira Vale is an illustrator of historical maps.";
const id = "document:1:1:" + "a".repeat(32);
const other = "document:2:1:" + "b".repeat(32);
const quote = (text: string, source = id) => `> ${text}\n\nSource: Archive · lines 1–2 [${source}]`;

test("document replies and saved versions present text without reading source labels", () => {
  const body = quote("Check the valve\n> before use.");
  const expected = [{ text: "Check the valve before use.", location: "Archive · lines 1–2", source: id }];
  assert.deepEqual(documentQuotes(body), expected);
  assert.deepEqual(documentQuotes("From your documents:\n\n" + body), expected);
  assert.equal(documentQuotes("> unsupported quotation"), null);
  assert.equal(documentQuotes(body + "\n\nExtra prose"), null);
});
const coverage = "Coverage: 1 cited source passages. Web off; using local documents and saved sources.";
const report = (...parts: string[]) => [header, ...parts, coverage].join("\n\n");

test("old and new reports display the same answer and preserve quoted source text", () => {
  const notice = "The analysis below is model-generated. The attached quotations are checked against saved sources.";
  const current = report("1.", quote(role), "2.", quote(notice));
  const legacy = current.replace(header, header + "\n\n" + notice);
  assert.equal(researchReplyText(legacy), current);
  assert.equal(researchReplyText(current), current);
  assert.equal(researchReplyText(notice), notice);
  assert.deepEqual(researchAnswer(question, researchReplyText(legacy))?.paragraphs, [{text: role, sources: [id]}]);
});

test("a direct lookup foregrounds an identifying fact and keeps its exact citation", () => {
  const raw = report("1.", quote("Mira Vale collects compasses."), "2.", quote(role));
  assert.deepEqual(researchAnswer(question, raw), { paragraphs: [{text: role, sources: [id]}], caveats: [] });
  assert.equal(researchAnswer("Who is Mira Vale? Include her projects and hobbies.", raw), null);
});

test("independent accounts, identity uncertainty and retrieval failures stay visible", () => {
  const caveat = "The sources do not establish that these are the same person.";
  const second = "Mira Vale is a physician.";
  const raw = report("1.", quote(role), "2.", quote(second, other), "Unresolved questions: " + caveat)
    .replace(coverage, "Coverage: 2 cited source passages. Web search incomplete: provider offline");
  assert.deepEqual(researchAnswer(question, raw), {
    paragraphs: [{text: role, sources: [id]}, {text: second, sources: [other]}],
    caveats: [caveat, "Web search incomplete: provider offline"],
  });
});

test("missing evidence stays explicit and special notices preserve the full report", () => {
  const missing = "The saved sources do not identify Mira Vale.";
  assert.deepEqual(researchAnswer(question, report("No supported finding was established from the sources checked.", "Unresolved questions: " + missing)),
    {paragraphs: [], caveats: [missing]});
  for (const part of [quote("Mira Valentine wrote the atlas."), quote("She wrote the atlas."), "> Unattributed statement.", "Conclusion: Ambiguous names.", "Choose the intended website."]) {
    assert.equal(researchAnswer(question, report("1.", part)), null);
  }
});

test("a Persian lookup and its web follow-up lead with the sourced synthesis", () => {
  const answer = "مینا پارسا نقشه‌های تاریخی را تصویرسازی می‌کند.";
  const gap = "زمان انتشار نقشه روشن نیست.";
  const raw = report("Answer: " + answer, "1.", quote("I illustrate maps.", id),
    "2.", quote("My work covers historical maps.", other), "Unresolved questions: " + gap);
  for (const prompt of ["مینا پارسا کی هست؟", "اینترنت را جستجو کن"]) {
    assert.deepEqual(researchAnswer(prompt, raw), {
      paragraphs: [{text: answer, sources: [id, other]}], caveats: [gap],
    });
    assert.equal(researchAnswer(prompt, report("Answer: " + answer)), null);
  }
  const legacyQuote = "مینا پارسا تصویرگر نقشه‌ها است.";
  assert.deepEqual(researchAnswer("مینا پارسا کیست؟", report("1.", quote(legacyQuote))), {
    paragraphs: [{text: legacyQuote, sources: [id]}], caveats: [],
  });
});

test("a lookup omits the routine memory receipt, while meaningful outcomes stay visible", () => {
  assert.equal(showRecordedResult(question, ""), false);
  assert.equal(showRecordedResult(question, "No new memory saved"), false);
  assert.equal(showRecordedResult(question, "No new memory saved · Action outcome unknown"), true);
  assert.equal(showRecordedResult("Remember my preferred name", "No new memory saved"), true);
  assert.equal(showRecordedResult("Show the second document", "No new memory saved"), false);
  assert.equal(showRecordedResult("Show the second document", "Action outcome unknown"), true);
});

test("research prose, evidence gaps and exact-quote requests work for ordinary questions", () => {
  const question = "How does cloud gaming work?";
  const summary = "A server renders the game and streams its video back to the player.";
  const finding = quote("Frames are encoded on the server.");
  const second = quote("The player receives a video stream.", other);
  const gap = "The sources do not specify latency.";
  const parts = ["1.", finding, second];
  for (const raw of [
    report("Answer: " + summary, ...parts, "Unresolved questions: " + gap),
    report(...parts, "Conclusion: " + summary, "Unresolved questions: " + gap),
  ]) {
    assert.deepEqual(researchAnswer(question, raw), {
      paragraphs: [{ text: summary, sources: [id, other] }], caveats: [gap],
    });
  }
  assert.deepEqual(researchAnswer(question, report("No supported finding was established from the sources checked.", "Unresolved questions: " + gap)),
    { paragraphs: [], caveats: [gap] });
  assert.equal(researchAnswer("Quote only the description.", report(...parts)), null);
});

test("a quotation reused from earlier research shows the date its page was saved", () => {
  const web = "research:2:" + "c".repeat(32) + ":1:" + "d".repeat(32);
  const reused = `> ${role}\n\nSource: Maps · https://vale.example/about · part 1 of 1 · earlier research, page saved 2026-12-03 [${web}]`;
  const raw = [header, "1.", reused, "Coverage: 1 cited source passages, 1 from earlier research. Web off; using local documents and saved sources."].join("\n\n");
  assert.deepEqual(researchAnswer(question, raw), {
    paragraphs: [{text: role, sources: [web]}],
    caveats: ["From earlier research: page saved 2026-12-03."],
  });
});
