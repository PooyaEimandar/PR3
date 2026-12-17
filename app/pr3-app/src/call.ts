// A call: PR3 listens, answers out loud while it writes the answer, and listens again,
// and the user can talk over it. What is said and when is decided here, apart from the
// page and the speech engines, so it is tested on its own (test/call.test.ts).

// A sentence ends at . ! ? … or the Arabic-script ؟ and ۔, with any closing quote or
// bracket, once a space follows; or at a line break. While the answer streams, "3." at
// its end may yet become "3.5", so a mark at the very end waits for what comes next.
const END = /[.!?…؟۔]+["'”’»)\]]*(?=\s)|\n+/g;

/** The whole sentences of `text` from `from` on, and where the next one starts. */
export function sentencesFrom(text: string, from: number): { sentences: string[]; next: number } {
  const sentences: string[] = [];
  let next = from;
  END.lastIndex = from;
  for (let found = END.exec(text); found; found = END.exec(text)) {
    const end = found.index + found[0].length;
    const sentence = text.slice(next, end).trim();
    if (sentence) sentences.push(sentence);
    next = end;
  }
  return { sentences, next };
}

/** Every sentence of a finished text, its last one too. */
export function sentencesOf(text: string): string[] {
  return sentencesFrom(`${text}\n`, 0).sentences;
}

/** Where `reply` goes on past `said`, ignoring spacing; null if it says something else.
 * Characters are compared whole: an emoji is two UTF-16 units, so matching unit by unit
 * found every reply with one to say something else, and it was said again. */
export function goesOnFrom(reply: string, said: string): number | null {
  let r = 0;
  for (const c of said) {
    if (/\s/.test(c)) continue;
    while (r < reply.length && /\s/.test(reply[r]!)) r++;
    if (!reply.startsWith(c, r)) return null;
    r += c.length;
  }
  return r;
}

/** What a call says during one answer: its sentences as they are written, then what the
 * final reply adds to them. */
export class SpokenReply {
  private streamed = "";
  private next = 0;
  private progressSaid = false;
  /** Set when the user talks over the answer: nothing more of it is said. */
  muted = false;

  /** `text` is everything streamed since the last tool ran; the sentences to say now. */
  stream(text: string): string[] {
    if (this.muted) return [];
    // A tool ran and the answer started again: its earlier sentences were said.
    if (!text.startsWith(this.streamed)) this.next = 0;
    this.streamed = text;
    const { sentences, next } = sentencesFrom(text, this.next);
    this.next = next;
    if (sentences.length) this.progressSaid = true;
    return sentences;
  }

  /** A line saying what PR3 is doing, said once, while nothing else has been. */
  progress(line: string): string | null {
    if (this.muted || this.progressSaid) return null;
    this.progressSaid = true;
    return line;
  }

  /** The final reply, which is what counts: the sentences of it left to say. When it
   * goes on from what was said, the rest; when it says something else, all of it. A
   * reply held back until it was checked comes whole here, and is said a sentence at a
   * time all the same, so the first starts sooner and cutting in stops between them. */
  finish(reply: string): string[] {
    if (this.muted) return [];
    const said = this.streamed.slice(0, this.next);
    const at = said.trim() ? goesOnFrom(reply, said) : 0;
    this.muted = true;
    return sentencesOf(at === null ? reply : reply.slice(at));
  }
}

/** Words as they are compared: lower case, without punctuation or Arabic-script vowel
 * marks and tatweel, with Arabic ي and ك taken as Persian ی and ک. */
export function words(text: string): string[] {
  return text
    .toLowerCase()
    .normalize("NFKC")
    .replace(/[ً-ٰٟـ]/g, "")
    .replace(/ي/g, "ی")
    .replace(/ك/g, "ک")
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
}

/** Whether `heard` has two words PR3 did not just say in `spoken`: the user talking, not
 * PR3's own voice coming back through the microphone. One is not enough: echo
 * cancellation leaves some of PR3's voice on a laptop's speakers, and one word misheard
 * in it, or a noise heard as a word before PR3 had said anything, cut answers short. */
export function talkedOver(heard: string, spoken: string): boolean {
  const said = new Set(words(spoken));
  return words(heard).filter((word) => !said.has(word)).length >= 2;
}

/** `heard` from the first word PR3 did not just say in `spoken`: what the user said
 * when a listening session also caught PR3's voice before they spoke. */
export function withoutEcho(heard: string, spoken: string): string {
  const said = new Set(words(spoken));
  const parts = heard.trim().split(/\s+/);
  const first = parts.findIndex((part) => words(part).some((word) => !said.has(word)));
  return first < 0 ? "" : parts.slice(first).join(" ");
}
