// The two audio controls share no recording state.
export type CallOutput = "phone" | "speaker" | "mute";

/** Route before resuming sound so a failed switch cannot play private audio aloud.
 * Desktops have one output and only need the playback mute command. */
export async function changeCallOutput(from: CallOutput, to: CallOutput, audio: {
  route: ((speaker: boolean) => Promise<boolean>) | null;
  mute: (muted: boolean) => Promise<void>;
}): Promise<void> {
  if (from === to) return;
  if (to === "mute") return audio.mute(true);
  if (audio.route && !await audio.route(to === "speaker")) {
    throw new Error("Could not switch call audio.");
  }
  if (from === "mute") await audio.mute(false);
}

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

/** One hold owns exactly one native recording. Keep a release ordered after
 * start, including when the first press prompts for microphone permission.
 * A cancelled or failed recording must never send a partial transcript. */
export function voiceNote(mic: {
  start: () => Promise<void>;
  stop: () => Promise<string>;
  cancel: () => Promise<void>;
}) {
  let closed = false;
  let discarded = false;
  const ready = mic.start();
  return {
    ready,
    discard() { discarded = true; },
    async end(send: boolean): Promise<string> {
      if (closed) return "";
      closed = true;
      await ready;
      if (!send || discarded) {
        await mic.cancel();
        return "";
      }
      try {
        const text = await mic.stop();
        return discarded ? "" : text.trim();
      } catch (err) {
        await mic.cancel().catch(() => {});
        throw err;
      }
    },
  };
}
