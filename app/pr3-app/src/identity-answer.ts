// Present the extractive report produced by answer_research. Keep the original
// report intact for source inspection, task history and export.
const header = "Research findings\n\n";
const legacyHeader = header + "The analysis below is model-generated. The attached quotations are checked against saved sources.\n\n";
const citation = /^Source: [^\n]* \[((?:document:[1-9]\d*:[1-9]\d*|research:[1-9]\d*:[0-9a-f]{32}:[1-9]\d*):[0-9a-f]{32})\]$/u;

export interface IdentityAnswer {
  facts: { text: string; source: string }[];
  caveats: string[];
}

export function researchReplyText(report: string): string {
  return report.startsWith(legacyHeader) ? header + report.slice(legacyHeader.length) : report;
}

function identityName(question: string): string | undefined {
  const match = /^(?:research(?: online| locally)?:\s*)?who is\s+([\p{L}][\p{L}\p{M}'’-]*(?:\s+[\p{L}][\p{L}\p{M}'’-]*){1,4})\s*[?.!]?$/iu.exec(question.trim());
  const name = match?.[1]?.toLowerCase().replace(/\s+/gu, " ");
  if (name && !/\b(?:my|our|your|the|and|with|from|in|of|please|tell|give|explain)\b/u.test(name)) return name;
  return undefined;
}

export function showRecordedResult(question: string, status: string): boolean {
  return status !== "No new memory saved" || /\b(?:remember|memorize|save|store|forget|memory)\b/iu.test(question);
}

export function identityAnswer(question: string, report: string): IdentityAnswer | null {
  const name = identityName(question);
  if (!name || !report.startsWith(header)) return null;
  const chunks = report.slice(header.length).split("\n\n");
  const byPage = new Map<string, {text: string; source: string}[]>();
  const caveats: string[] = [];
  let coverage = false;
  for (let i = 0; i < chunks.length; i++) {
    const chunk = chunks[i]!;
    if (/^[1-4]\.$/u.test(chunk) || chunk === "No supported finding was established from the sources checked.") continue;
    if (chunk.startsWith("> ")) {
      const source = citation.exec(chunks[++i] ?? "")?.[1];
      if (!source || !chunk.split("\n").every(line => line.startsWith("> "))) return null;
      const text = chunk.split("\n").map(line => line.slice(2)).join("\n");
      const page = source.split(":").slice(0, source.startsWith("research:") ? 3 : 2).join(":");
      const choices = byPage.get(page) ?? [];
      choices.push({text, source});
      byPage.set(page, choices);
    } else if (chunk.startsWith("Unresolved questions: ")) {
      caveats.push(chunk.slice("Unresolved questions: ".length));
    } else if (chunk.startsWith("Coverage: ") && i === chunks.length - 1) {
      coverage = true;
      const warning = chunk.indexOf("Web search incomplete:");
      if (warning !== -1) caveats.push(chunk.slice(warning));
    } else if (!chunk.startsWith("Website scope: ")) {
      // Inference, scope errors and special validity/authority notices need their full context.
      return null;
    }
  }
  if (!coverage) return null;
  const facts: IdentityAnswer["facts"] = [];
  // The name grammar above excludes regular-expression metacharacters.
  const names = new RegExp(`(?:^|[^\\p{L}\\p{M}'’-])${name}(?![\\p{L}\\p{M}'’-])`, "iu");
  for (const choices of byPage.values()) {
    // Pick a self-contained checked quote. Preserve separate source accounts and any
    // missing-evidence statement. Never rewrite a quote or attribute an orphan pronoun.
    const named = choices.filter(q => names.test(q.text));
    const identifying = named.filter(q => q.text.toLowerCase().startsWith(name + " ")
      && /^ (?:is|was|works|founded|leads|serves)\b/u.test(q.text.toLowerCase().slice(name.length)));
    // Two identifications on the same page could also be namesakes. Keep both.
    const selected = identifying.length ? identifying : named.slice(0, 1);
    if (!selected.length) return null;
    for (const fact of selected) {
      if (!facts.some(existing => existing.text === fact.text)) facts.push(fact);
    }
  }
  return facts.length || caveats.length ? {facts, caveats} : null;
}
