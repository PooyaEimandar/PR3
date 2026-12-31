// The user's languages (Settings, Language & Voice): which there are, which one is the default,
// and which voice says each sentence of a reply. Kept apart from the page so it is
// tested on its own (test/language.test.ts).

/** What this device does in a language. */
export interface Support {
  hears: boolean;
  speaks: boolean;
}

/** The languages the user keeps, as BCP 47 tags, from what was saved; anything malformed
 * is dropped, and so is one turned off, as PR3 once allowed. */
export function parseLanguages(saved: string | null): string[] {
  try {
    const list: unknown = JSON.parse(saved ?? "[]");
    if (!Array.isArray(list)) return [];
    const seen = new Set<string>();
    return list.flatMap((item: unknown) => {
      if (typeof item !== "object" || item === null) return [];
      const { tag, on } = item as { tag?: unknown; on?: unknown };
      if (typeof tag !== "string" || !/^[A-Za-z0-9-]{1,35}$/.test(tag) || on === false || seen.has(tag)) return [];
      seen.add(tag);
      return [tag];
    });
  } catch {
    return [];
  }
}

/** `en-US` → `en`. */
export function base(tag: string): string {
  return tag.split(/[-_]/)[0]!.toLowerCase();
}

/** The name of the language `tag`: `known`'s, as the page's Intl gives it, unless that
 * only repeats the code; then `device`'s. Android's web view knows the common ones alone. */
export function nameOf(tag: string, known: (tag: string) => string | undefined, device: Readonly<Record<string, string>>): string {
  const name = known(base(tag));
  return (name && name !== base(tag) ? known(tag) : device[tag]) || tag;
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

/** The script a language is written in, such as `Arab` for `fa-IR`. Some systems give
 * Urdu `Aran`, the Arabic script in another style, with the same letters. */
export function scriptOfLanguage(tag: string): string | null {
  try {
    const script = new Intl.Locale(tag).maximize().script ?? null;
    return script === "Aran" ? "Arab" : script;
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

/** The language of a call for `tag`, of those calls speak (`tags`, voice.rs's
 * LANGUAGES): the same one, in another region too, though British English stays
 * British. Null when calls do not speak it. */
export function callLanguage(tags: readonly string[], tag: string): string | null {
  const exact = tags.find((t) => t.toLowerCase() === tag.replace("_", "-").toLowerCase());
  return exact ?? (tags.includes(base(tag)) ? base(tag) : null);
}

/** The language a call starts in: the first of `wanted` that calls speak, English
 * otherwise. */
export function callLanguageFor(tags: readonly string[], wanted: readonly (string | null | undefined)[]): string {
  for (const tag of wanted) {
    const spoken = tag && callLanguage(tags, tag);
    if (spoken) return spoken;
  }
  return "en";
}

/** What the language button of a call in `current` offers, in the user's order: of their
 * languages (`mine`) those that are `ready`, all that Settings downloads for them being
 * here. `spoken` are those calls speak (`tags`), as calls name them, and always `current`;
 * `unspoken` the others. */
export function callLanguageChoices(
  tags: readonly string[], mine: readonly string[], ready: (tag: string) => boolean, current: string,
): { spoken: string[]; unspoken: string[] } {
  const inCalls = (tag: string) => callLanguage(tags, tag);
  const offered = mine.filter((tag) => ready(tag) || inCalls(tag) === current);
  const spoken = new Set(offered.flatMap((tag) => inCalls(tag) ?? []));
  return {
    spoken: spoken.has(current) ? [...spoken] : [current, ...spoken],
    unspoken: offered.filter((tag) => inCalls(tag) === null),
  };
}
