// What a deep work turn shows while it runs (docs RFC-004): the step it is on, what the
// model does in it, how far it is and for how long the turn has run.

/** One of the host's `step` events. */
export interface DeepStep {
  step: number;
  phase: "reading" | "thinking" | "writing";
  tokens: number;
  /** The most it can be, where that is known. */
  of?: number;
}

const doing = { reading: "Reading", thinking: "Thinking", writing: "Writing" } as const;

/** 75_000 → "1:15", 3_723_000 → "1:02:03". */
export function clock(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  const two = (n: number) => String(n).padStart(2, "0");
  const minutes = Math.floor(s / 60);
  return minutes < 60
    ? `${minutes}:${two(s % 60)}`
    : `${Math.floor(minutes / 60)}:${two(minutes % 60)}:${two(s % 60)}`;
}

/** The line under the dots: "Step 3 · Thinking · 1,240 tokens · 1:12". */
export function deepLine(at: DeepStep | null, elapsedMs: number): string {
  if (!at) return `Deep work · ${clock(elapsedMs)}`;
  const n = (tokens: number) => tokens.toLocaleString("en-US");
  // Thinking may end long before its allowance, so only reading shows how much is left.
  const tokens = at.phase === "reading" && at.of !== undefined
    ? `${n(at.tokens)} of ${n(at.of)} tokens`
    : `${n(at.tokens)} tokens`;
  return `Step ${at.step} · ${doing[at.phase]} · ${tokens} · ${clock(elapsedMs)}`;
}

/** What a screen reader hears: each new step once, not every count. */
export function stepAnnouncer(say: (text: string) => void): (at: DeepStep) => void {
  let last = 0;
  return (at) => {
    if (at.step === last) return;
    last = at.step;
    say(`Deep work, step ${at.step}`);
  };
}
