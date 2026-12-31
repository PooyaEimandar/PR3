// How the chat shows Arabic text: with Arabic numerals, "٧ إمارات", not "7 إمارات", and
// from right to left. Only what the chat shows changes. The saved words, the calculator
// and the voice keep the digits they have.

const ARABIC = /[\u0620-\u064A\u066E-\u06D3\u06FA-\u06FF\u0750-\u077F]/g;
// Letters that Persian and Urdu have and Arabic does not; their digits look different.
const PERSIAN = /[\u067E\u0686\u0698\u06A9\u06AF\u06CC\u06BE\u06C1\u06D2]/;

/** The first digit, zero, of the numerals that `text` is written with, or null when it is
 * not mostly in the Arabic script. */
export function numeralsOf(text: string): number | null {
  const arabic = text.match(ARABIC)?.length ?? 0;
  const latin = text.match(/[A-Za-z]/g)?.length ?? 0;
  if (arabic === 0 || arabic < latin) return null;
  return PERSIAN.test(text) ? 0x06F0 : 0x0660;
}

/** `text` with its numbers in the numerals that start at `zero`. A name keeps its own:
 * "PR3", "Galaxy S25", "Windows 11", a web address. So does the number of a source, "[1]". */
export function withNumerals(text: string, zero: number | null): string {
  if (zero === null || !/[0-9]/.test(text)) return text;
  let named = false;
  return text.split(/(\s+)/).map((word) => {
    if (!word.trim()) return word;
    const after = named;
    named = /[A-Za-z]/.test(word) && !/[.,:;!?،؛؟)\]»"]$/.test(word);
    if (/[A-Za-z@\\]/.test(word) || (after && /^\d[\d.]*[,:;!?،؛؟)\]»"]?$/.test(word))) return word;
    return word
      // One point is a decimal point. More make a version or an address, and stay points.
      .replace(/\d[\d.]*\d/g, (number) => (number.split(".").length === 2 ? number.replace(".", "٫") : number))
      .replace(/(\d)%/g, "$1٪")
      .replace(/(\d),(?=\d{3}(?!\d))/g, "$1٬")
      .replace(/\[\d+\]|\d/g, (part) => (part.length > 1 ? part : String.fromCharCode(zero + Number(part))));
  }).join("");
}

/** `text` as the chat shows it. */
export const shownNumerals = (text: string): string => withNumerals(text, numeralsOf(text));

/** The direction for `block`, a part of a message that is `arabic` or not as a whole. By
 * its first letter alone, as "auto" goes, an Arabic sentence that begins with a name such
 * as PR3 would run from left to right, with its full stop at the wrong end. */
export const directionOf = (block: string, arabic: boolean): "rtl" | "auto" =>
  arabic && block.search(ARABIC) !== -1 ? "rtl" : "auto";

/** Shows `text`, a message without Markdown, in `node`. */
export function showWords(node: HTMLElement, text: string): void {
  node.dir = directionOf(text, numeralsOf(text) !== null);
  node.textContent = shownNumerals(text);
}
