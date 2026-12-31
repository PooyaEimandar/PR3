// PR3's replies are Markdown as the model wrote it, and are kept that way; the
// conversation shows them as they read. Model output is untrusted, so this never parses
// HTML: it builds elements for a small subset - paragraphs, headings, lists, quotes,
// rules, code, bold, italic and strikethrough - and sets their text, so anything else,
// raw HTML included, stays text. A link shows its words and where it goes, as text, never
// as something to tap; an image is its words. Arabic text gets Arabic numerals, outside
// code, and every block the direction of its words.

import { directionOf, numeralsOf, withNumerals } from "./numerals.ts";

type List = { indent: number; ordered: boolean; list: HTMLOListElement | HTMLUListElement };

function node<K extends keyof HTMLElementTagNameMap>(tag: K, text?: string, className?: string): HTMLElementTagNameMap[K] {
  const made = document.createElement(tag);
  if (text !== undefined) made.textContent = text;
  if (className) made.className = className;
  return made;
}

/** `text` as elements to show. Half-written Markdown, as it streams, shows as text. */
export function markdown(text: string): DocumentFragment {
  const out = document.createDocumentFragment();
  // A line separator ends a line too, so no pattern below meets one within a line.
  const lines = text.replace(/\r\n?|[\u2028\u2029]/g, "\n").split("\n");
  // Lines of the paragraph or quote being read, and the lists open at each indent.
  let paragraph: string[] = [];
  let quote: string[] = [];
  let lists: List[] = [];
  const zero = numeralsOf(text);

  const withBreaks = (into: HTMLElement, from: string[]) => {
    into.dir = directionOf(from.join(" "), zero !== null);
    from.forEach((line, i) => {
      if (i) into.append(node("br"));
      inline(line, into, zero);
    });
  };
  const end = () => {
    if (paragraph.length) {
      const p = node("p");
      withBreaks(p, paragraph);
      out.append(p);
      paragraph = [];
    }
    if (quote.length) {
      const q = node("blockquote");
      withBreaks(q, quote);
      out.append(q);
      quote = [];
    }
  };
  const block = (made: Node) => {
    end();
    lists = [];
    out.append(made);
  };

  for (let i = 0; i < lines.length; i++) {
    const line = lines[i] ?? "";
    const fence = /^\s*(```|~~~)/.exec(line)?.[1];
    if (fence) {
      // Until the closing fence, or the end while it streams.
      const code: string[] = [];
      for (i++; i < lines.length && !(lines[i] ?? "").trimStart().startsWith(fence); i++) code.push(lines[i] ?? "");
      const pre = node("pre");
      pre.append(node("code", code.join("\n")));
      block(pre);
      continue;
    }
    if (!line.trim()) {
      // A blank line ends a paragraph; a list goes on if its next item follows.
      end();
      continue;
    }
    if (/^\s{0,3}([-*_])(\s*\1){2,}\s*$/.test(line)) {
      block(node("hr"));
      continue;
    }
    // A pipe table starts only once its complete header separator arrives.
    const separator = lines[i + 1]?.trim();
    if (line.trimStart().startsWith("|") && separator && /^\|(?:\s*:?-{3,}:?\s*\|)+$/.test(separator)) {
      const headings = tableCells(line);
      if (headings.length === tableCells(separator).length) {
        const table = node("table");
        const head = table.createTHead().insertRow();
        for (const value of headings) {
          const th = node("th");
          th.scope = "col";
          inline(value.trim(), th, zero);
          head.append(th);
        }
        const body = table.createTBody();
        i++;
        while (lines[i + 1]?.trimStart().startsWith("|")) {
          const values = tableCells(lines[i + 1]!);
          if (values.length !== headings.length) break;
          i++;
          const row = body.insertRow();
          for (const value of values) inline(value.trim(), row.insertCell(), zero);
        }
        const scroll = node("div", undefined, "answer-table");
        scroll.dir = zero === null ? "auto" : "rtl";
        scroll.append(table);
        block(scroll);
        continue;
      }
    }
    const heading = headingWords(line);
    if (heading !== null) {
      const h = node("p", undefined, "heading");
      h.dir = directionOf(heading, zero !== null);
      inline(heading, h, zero);
      block(h);
      continue;
    }
    const item = /^(\s*)([-*+]|(\d{1,9})[.)])\s+(.*)$/.exec(line);
    if (item) {
      end();
      const number = item[3];
      lists = addItem(out, lists, (item[1] ?? "").length, number === undefined ? null : Number(number), item[4] ?? "", zero);
      continue;
    }
    const quoted = /^\s{0,3}>\s?(.*)$/.exec(line);
    if (quoted) {
      if (paragraph.length) end();
      lists = [];
      quote.push(quoted[1] ?? "");
      continue;
    }
    // A line indented under a list item goes on with it.
    const last = lists[lists.length - 1]?.list.lastElementChild;
    if (last && /^\s/.test(line) && !paragraph.length) {
      last.append(node("br"));
      inline(line.trim(), last, zero);
      continue;
    }
    if (quote.length) end();
    lists = [];
    paragraph.push(line.trim());
  }
  end();
  return out;
}

function tableCells(line: string): string[] {
  const parts = line.trim().replace(/^\||\|$/g, "").split(/(\\\||\|)/);
  const cells = [""];
  for (const part of parts) {
    if (part === "|") cells.push("");
    else cells[cells.length - 1] += part === "\\|" ? "|" : part;
  }
  return cells;
}

/** A heading's words, without the spaces and #s that may close it, or null if `line` is
 * not a heading. As `/^\s{0,3}#{1,6}\s+(.*?)[\s#]*$/` reads it, but in linear time: that
 * pattern took seconds on one long line of spaces and #s. */
function headingWords(line: string): string | null {
  const open = /^\s{0,3}#{1,6}\s+/.exec(line)?.[0];
  if (open === undefined) return null;
  let end = line.length;
  while (end > open.length && /[\s#]/.test(line[end - 1] ?? "")) end--;
  return line.slice(open.length, end);
}

/** Adds a list item at `indent`, nesting it under the item before when it is indented
 * further; returns the lists still open. `start` is an ordered item's number. */
function addItem(out: DocumentFragment, open: List[], indent: number, start: number | null, text: string, zero: number | null): List[] {
  const lists = open.filter((l) => l.indent <= indent);
  const ordered = start !== null;
  let top = lists[lists.length - 1];
  if (top && top.indent === indent && top.ordered !== ordered) {
    lists.pop();
    top = lists[lists.length - 1];
  }
  if (!top || top.indent < indent) {
    const list = ordered ? node("ol") : node("ul");
    if (list instanceof HTMLOListElement && start !== null && start !== 1) list.start = start;
    // For the whole list, as its markers stand on one side.
    list.dir = zero === null ? "auto" : "rtl";
    if (ordered && zero !== null) list.style.listStyleType = zero === 0x0660 ? "arabic-indic" : "persian";
    (top?.list.lastElementChild ?? out).append(list);
    top = { indent, ordered, list };
    lists.push(top);
  }
  const li = node("li");
  inline(text, li, zero);
  top.list.append(li);
  return lists;
}

// Pairs of marks, longest first, and what they make.
const MARKS: [string, "strong" | "em" | "s"][] = [
  ["**", "strong"],
  ["__", "strong"],
  ["~~", "s"],
  ["*", "em"],
  ["_", "em"],
];

/** Spans this deep inside one another show as text. Each level reads its text again, so
 * marks nested without end, as in `__` thousands of times over, took quadratic time and
 * ran out of stack. */
const MAX_NESTING = 8;

/** Appends `text` to `into`, with code, emphasis and links; marks without a partner stay
 * text. */
function inline(text: string, into: Node, zero: number | null, depth = 0): void {
  if (depth >= MAX_NESTING) {
    into.appendChild(document.createTextNode(withNumerals(text, zero)));
    return;
  }
  const ends = new Ends(text);
  let from = 0;
  let i = 0;
  while (i < text.length) {
    const found = span(text, i, ends, zero, depth);
    if (!found) {
      i++;
      continue;
    }
    if (i > from) into.appendChild(document.createTextNode(withNumerals(text.slice(from, i), zero)));
    into.appendChild(found.made);
    i = from = found.end;
  }
  if (from < text.length) into.appendChild(document.createTextNode(withNumerals(text.slice(from), zero)));
}

/** For each position in `text`, the first at or after it where `at` holds, or -1. */
function nextWhere(text: string, at: (j: number) => boolean): Int32Array {
  const next = new Int32Array(text.length + 1).fill(-1);
  for (let j = text.length - 1; j >= 0; j--) next[j] = at(j) ? j : (next[j + 1] ?? -1);
  return next;
}

/** Where spans in one run of text can end, each table built once and only when needed.
 * Searching from every mark or bracket instead made model output with many of them and
 * no partners take quadratic time to show, on every streamed token. */
class Ends {
  private readonly text: string;
  private brackets: Int32Array | undefined;
  private targets: Int32Array | undefined;
  private readonly closers = new Map<string, Int32Array>();

  constructor(text: string) {
    this.text = text;
  }

  /** The first `]` at or after `j`. */
  bracket(j: number): number {
    this.brackets ??= nextWhere(this.text, (k) => this.text[k] === "]");
    return this.brackets[j] ?? -1;
  }

  /** The first `)` or space at or after `j`: where a link's target stops. */
  target(j: number): number {
    this.targets ??= nextWhere(this.text, (k) => this.text[k] === ")" || /\s/.test(this.text[k] ?? ""));
    return this.targets[j] ?? -1;
  }

  /** The first place at or after `j` where `mark` can close a span. */
  closer(mark: string, j: number): number {
    let next = this.closers.get(mark);
    if (!next) {
      const text = this.text;
      const one = mark.length === 1;
      const inWords = one || mark === "__";
      next = nextWhere(text, (k) => {
        if (!text.startsWith(mark, k)) return false;
        const before = text[k - 1] ?? "";
        const after = text[k + mark.length] ?? "";
        return !/\s/.test(before) && !(one && (before === mark || after === mark)) && !(inWords && /\w/.test(after));
      });
      this.closers.set(mark, next);
    }
    return next[j] ?? -1;
  }
}

/** The span that starts at `i`, if one does. */
function span(text: string, i: number, ends: Ends, zero: number | null, depth: number): { made: Node; end: number } | null {
  const c = text[i];
  if (c === "`") {
    const close = text.indexOf("`", i + 1);
    return close > i + 1 ? { made: node("code", text.slice(i + 1, close)), end: close + 1 } : null;
  }
  if (c === "[" || (c === "!" && text[i + 1] === "[")) {
    // [words](to): words up to the first "]", then a target with no ")" or space.
    const open = c === "!" ? i + 1 : i;
    const close = ends.bracket(open + 1);
    if (close <= open + 1 || text[close + 1] !== "(") return null;
    const stop = ends.target(close + 2);
    if (stop <= close + 2 || text[stop] !== ")") return null;
    const words = text.slice(open + 1, close);
    const to = text.slice(close + 2, stop);
    const shown = c === "!" || words === to ? words : `${words} (${to})`;
    return { made: document.createTextNode(withNumerals(shown, zero)), end: stop + 1 };
  }
  for (const [mark, tag] of MARKS) {
    if (!text.startsWith(mark, i)) continue;
    const start = i + mark.length;
    const one = mark.length === 1;
    // Opens before a word; inside one, as in "snake_case" or "2*3*4", only ** does.
    const inWords = one || mark === "__";
    if (start >= text.length || /\s/.test(text[start] ?? "")) continue;
    if (one && text[start] === mark) continue;
    if (inWords && /\w/.test(text[i - 1] ?? "")) continue;
    const close = ends.closer(mark, start);
    if (close === -1) continue;
    const made = node(tag);
    inline(text.slice(start, close), made, zero, depth + 1);
    return { made, end: close + mark.length };
  }
  return null;
}

/** `text` without the lines that read as PR3's own "Recorded result" line: a reply may
 * write one, and spoken after it the real one would not be told from it. */
export function withoutResultLines(text: string): string {
  return text
    .split("\n")
    .filter((line) => !/^[\s\p{P}\p{S}]*recorded\s+result\b/iu.test(line))
    .join("\n");
}

/** `text` without its Markdown, for speaking it. Every step is linear: the patterns
 * this replaced took quadratic time on long lines of brackets or marks and on runs of
 * blank lines. A fence or marker line's leading space no longer reaches back over the
 * blank lines before it, which only changed what a voice would not read anyway. */
export function plain(text: string): string {
  const unmarked = text
    .replace(/^[^\S\n\r\u2028\u2029]*(```|~~~).*$/gm, "")
    .replace(/^[^\S\n\r\u2028\u2029]*(#{1,6}|>|[-*+]|\d{1,9}[.)])\s+/gm, "");
  return unemphasized(unlinked(unmarked).replace(/\*\*|__|~~|`/g, ""));
}

/** `text` with each `[words](target)` as its words: what
 * `replace(/!?\[([^\]]+)\]\([^)\s]+\)/g, "$1")` makes, in linear time. */
function unlinked(text: string): string {
  const ends = new Ends(text);
  let out = "";
  let from = 0;
  for (let i = 0; i < text.length; i++) {
    if (text[i] !== "[") continue;
    const close = ends.bracket(i + 1);
    if (close <= i + 1 || text[close + 1] !== "(") continue;
    const stop = ends.target(close + 2);
    if (stop <= close + 2 || text[stop] !== ")") continue;
    const start = i > from && text[i - 1] === "!" ? i - 1 : i;
    out += text.slice(from, start) + text.slice(i + 1, close);
    from = stop + 1;
    i = stop;
  }
  return out + text.slice(from);
}

/** `text` with each `*word*` or `_word_` unmarked: what
 * `replace(/(^|[^\w*])[*_](?=\S)(.*?\S)[*_](?![\w*])/g, "$1$2")` makes, in linear time. */
function unemphasized(text: string): string {
  const mark = (c: string | undefined) => c === "*" || c === "_";
  const closers = nextWhere(text, (k) => mark(text[k]) && /\S/.test(text[k - 1] ?? "") && !/[\w*]/.test(text[k + 1] ?? ""));
  const breaks = nextWhere(text, (k) => /[\n\r\u2028\u2029]/.test(text[k] ?? ""));
  let out = "";
  let from = 0;
  for (let p = 0; p < text.length; p++) {
    if (!mark(text[p])) continue;
    // After the start, or after a character neither a word's nor a "*", not already used.
    if (p > 0 && (p - 1 < from || /[\w*]/.test(text[p - 1] ?? ""))) continue;
    if (!/\S/.test(text[p + 1] ?? "")) continue;
    const close = closers[p + 2] ?? -1;
    if (close === -1) continue;
    const stop = breaks[p + 1] ?? -1;
    if (stop !== -1 && stop < close) continue;
    out += text.slice(from, p) + text.slice(p + 1, close);
    from = close + 1;
    p = close;
  }
  return out + text.slice(from);
}
