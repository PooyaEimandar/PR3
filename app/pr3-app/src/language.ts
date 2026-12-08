// The user's voice languages (Settings, Voice): which are on, which one PR3 listens in,
// and which voice says each sentence of a reply. Kept apart from the page so it is
// tested on its own (test/language.test.ts).

/** One of the user's languages: a BCP 47 tag, and whether it is on. */
export interface VoiceLanguage {
  tag: string;
  on: boolean;
}

/** What this device does in a language. */
export interface Support {
  hears: boolean;
  speaks: boolean;
}

/** The languages the user keeps, from what was saved; anything malformed is dropped. */
export function parseLanguages(saved: string | null): VoiceLanguage[] {
  try {
    const list: unknown = JSON.parse(saved ?? "[]");
    if (!Array.isArray(list)) return [];
    const seen = new Set<string>();
    return list.flatMap((item: unknown) => {
      if (typeof item !== "object" || item === null) return [];
      const { tag, on } = item as { tag?: unknown; on?: unknown };
      if (typeof tag !== "string" || !/^[A-Za-z0-9-]{1,35}$/.test(tag) || seen.has(tag)) return [];
      seen.add(tag);
      return [{ tag, on: on !== false }];
    });
  } catch {
    return [];
  }
}

/** `en-US` → `en`. */
export function base(tag: string): string {
  return tag.split(/[-_]/)[0]!.toLowerCase();
}

/** Whether `tag` is in `device`, a device's list: the same tag, or the same language
 * in another region, which the engines fall back to. */
export function hasLanguage(device: readonly string[], tag: string): boolean {
  return device.some((other) => other === tag || base(other) === base(tag));
}

/** The language after `current` among `on`, round and round; the first when `current`
 * is not among them. */
export function nextLanguage(on: readonly string[], current: string | null): string | null {
  if (on.length === 0) return null;
  const at = current === null ? -1 : on.indexOf(current);
  return on[(at + 1) % on.length]!;
}

// Scripts by the codes CLDR gives languages (Intl.Locale's maximize()).
const SCRIPTS: [string, RegExp][] = [
  ["Arab", /\p{Script=Arabic}/gu],
  ["Hebr", /\p{Script=Hebrew}/gu],
  ["Cyrl", /\p{Script=Cyrillic}/gu],
  ["Grek", /\p{Script=Greek}/gu],
  ["Deva", /\p{Script=Devanagari}/gu],
  ["Thai", /\p{Script=Thai}/gu],
  ["Kana", /[\p{Script=Hiragana}\p{Script=Katakana}]/gu],
  ["Hang", /\p{Script=Hangul}/gu],
  ["Hani", /\p{Script=Han}/gu],
  ["Latn", /\p{Script=Latin}/gu],
];

/** The script most of `text`'s letters are in, or null if it has none. Japanese mixes
 * kana with Han and Korean may, so any kana or Hangul decides. */
export function scriptOf(text: string): string | null {
  let best: string | null = null;
  let most = 0;
  for (const [script, letters] of SCRIPTS) {
    const count = text.match(letters)?.length ?? 0;
    if (count === 0) continue;
    if (script === "Kana") return "Jpan";
    if (script === "Hang") return "Kore";
    if (count > most) {
      best = script;
      most = count;
    }
  }
  return best;
}

/** The script a language is written in, such as `Arab` for `fa-IR`. */
export function scriptOfLanguage(tag: string): string | null {
  try {
    return new Intl.Locale(tag).maximize().script ?? null;
  } catch {
    return null;
  }
}

function fits(script: string, tag: string): boolean {
  const written = scriptOfLanguage(tag);
  if (written === script) return true;
  // Han alone may be Chinese or Japanese.
  return script === "Hani" && (written === "Hans" || written === "Hant" || written === "Jpan");
}

/** Persian or Arabic, by the letters each writes and the other does not: Persian's
 * پ چ ژ گ and its own ک and ی; Arabic's ة, ى and its own ك and ي. */
function persianOrArabic(text: string): "fa" | "ar" | null {
  const persian = text.match(/[پچژگکی]/gu)?.length ?? 0;
  const arabic = text.match(/[ةىكي]/gu)?.length ?? 0;
  if (persian > arabic) return "fa";
  if (arabic > persian) return "ar";
  return null;
}

/** Which of `speaking` (the languages on that have a voice here) says `text`: the one
 * its letters are written in, `current` first when it fits; null to say it with the
 * voice of `current`, PR3's listening language, as when none fits. */
export function languageOf(text: string, speaking: readonly string[], current: string | null): string | null {
  const script = scriptOf(text);
  if (script === null) return null;
  const fitting = speaking.filter((tag) => fits(script, tag));
  if (script === "Arab") {
    const cue = persianOrArabic(text);
    const cued = fitting.find((tag) => base(tag) === cue);
    if (cued) return cued === current ? null : cued;
  }
  if (current !== null && fits(script, current)) return null;
  return fitting[0] ?? null;
}

/** `sentences` in runs that one voice says: each run's language as `languageOf` picks
 * it, a sentence without letters going with the one before. */
export function byLanguage(
  sentences: readonly string[],
  speaking: readonly string[],
  current: string | null,
): { text: string; language: string | null }[] {
  const runs: { text: string; language: string | null }[] = [];
  for (const sentence of sentences) {
    const last = runs[runs.length - 1];
    const language = last && scriptOf(sentence) === null ? last.language : languageOf(sentence, speaking, current);
    if (last && last.language === language) last.text += `\n${sentence}`;
    else runs.push({ text: sentence, language });
  }
  return runs;
}

/** The language a call speaks unless the user picks one: the first of `wanted` that
 * calls speak (`tags`, voice.rs's LANGUAGES), in another region too, though British
 * English stays British; English otherwise. */
export function callLanguageFor(tags: readonly string[], wanted: readonly (string | null | undefined)[]): string {
  for (const tag of wanted) {
    if (!tag) continue;
    const exact = tags.find((t) => t.toLowerCase() === tag.replace("_", "-").toLowerCase());
    if (exact) return exact;
    if (tags.includes(base(tag))) return base(tag);
  }
  return "en";
}
