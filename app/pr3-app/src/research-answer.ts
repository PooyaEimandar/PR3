// Present the answer produced by answer_research. Keep the original
// report intact for source inspection, task history and export.
const header = "Research findings\n\n";
const legacyHeader = header + "The analysis below is model-generated. The attached quotations are checked against saved sources.\n\n";
const citation = /^Source: [^\n]* \[((?:document:[1-9]\d*:[1-9]\d*|research:[1-9]\d*:[0-9a-f]{32}:[1-9]\d*):[0-9a-f]{32})\]$/u;

/** Current and saved document replies retain their source IDs. Display the
 * quotation as text, so a PDF's punctuation never turns into chat markup. */
export function documentQuotes(raw: string) {
  const text = raw.replace(/^From your documents:\n\n/u, "");
  if (!text.startsWith("> ")) return null;
  const blocks = text.split("\n\n");
  const quotes: { text: string; location: string; source: string }[] = [];
  for (let i = 0; i < blocks.length; i += 2) {
    const lines = blocks[i]!.split("\n");
    const label = blocks[i + 1] ?? "";
    const source = citation.exec(label)?.[1];
    if (!source?.startsWith("document:") || !lines.every(line => line.startsWith("> "))) return null;
    quotes.push({
      text: lines.map(line => line.slice(2)).join(" "),
      location: label.slice("Source: ".length, -(source.length + 3)),
      source,
    });
  }
  return quotes;
}

export interface ResearchAnswer {
  paragraphs: { text: string; sources: string[] }[];
  caveats: string[];
}

export function researchReplyText(report: string): string {
  return report.startsWith(legacyHeader) ? header + report.slice(legacyHeader.length) : report;
}

function identityName(question: string): string | undefined {
  const topic = question.trim().replace(/^research(?: online| locally)?:\s*/iu, "");
  const persian = /^([\p{Script=Arabic}\u200c]+(?:\s+[\p{Script=Arabic}\u200c]+){1,3})\s+(?:کی هست|کیه|کیست|چه کسی است)\s*[؟?.]?$/u.exec(topic);
  if (persian) return persian[1]!.replace(/\s+/gu, " ");
  const match = /^who is\s+([\p{L}][\p{L}\p{M}'’-]*(?:\s+[\p{L}][\p{L}\p{M}'’-]*){1,4})\s*[?.!]?$/iu.exec(topic);
  const name = match?.[1]?.toLowerCase().replace(/\s+/gu, " ");
  if (name && !/\b(?:my|our|your|the|and|with|from|in|of|please|tell|give|explain)\b/u.test(name)) return name;
  return undefined;
}

export function showRecordedResult(question: string, status: string): boolean {
  if (!status.trim()) return false;
  return status !== "No new memory saved" || /\b(?:remember|memorize|save|store|forget|memory)\b/iu.test(question);
}

export function researchAnswer(question: string, report: string): ResearchAnswer | null {
  if (!report.startsWith(header)) return null;
  const chunks = report.slice(header.length).split("\n\n");
  let summary = "";
  const noFindings = chunks[0] === "No supported finding was established from the sources checked.";
  const byPage = new Map<string, {text: string; source: string}[]>();
  const citations = new Set<string>();
  const caveats: string[] = [];
  let coverage = false;
  // A quotation reused from earlier research shows the date its page was saved.
  const earlier = new Set<string>();
  for (let i = 0; i < chunks.length; i++) {
    const chunk = chunks[i]!;
    if (chunk.startsWith("Answer: ") && i === 0) {
      summary = chunk.slice("Answer: ".length).trim();
      continue;
    }
    // Older reports put the model's conclusion after the verified quotations.
    if (chunk.startsWith("Conclusion: ") && !summary && citations.size > 0) {
      summary = chunk.slice("Conclusion: ".length).trim();
      continue;
    }
    if (/^[1-4]\.$/u.test(chunk) || (noFindings && i === 0)) continue;
    if (chunk.startsWith("> ")) {
      const line = chunks[++i] ?? "";
      const source = citation.exec(line)?.[1];
      if (!source || !chunk.split("\n").every(line => line.startsWith("> "))) return null;
      const saved = / · earlier research, page saved (\d{4}-\d{2}-\d{2}) \[/u.exec(line)?.[1];
      if (saved) earlier.add(saved);
      citations.add(source);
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
  if (earlier.size) caveats.push(`From earlier research: ${earlier.size === 1 ? "page" : "pages"} saved ${[...earlier].sort().join(", ")}.`);
  if (summary) return citations.size ? { paragraphs: [{text: summary, sources: [...citations]}], caveats } : null;
  if (noFindings && !citations.size && caveats.length) return { paragraphs: [], caveats };
  // Extractive biographies from older versions still have a concise presentation.
  const name = identityName(question);
  if (!name) return null;
  const paragraphs: ResearchAnswer["paragraphs"] = [];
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
      if (!paragraphs.some(existing => existing.text === fact.text)) paragraphs.push({text: fact.text, sources: [fact.source]});
    }
  }
  return paragraphs.length || caveats.length ? {paragraphs, caveats} : null;
}
