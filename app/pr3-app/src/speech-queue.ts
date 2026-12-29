// What PR3 says, in the order it was asked to say it. The app runs each `speak`
// command on a thread of its own, so two sent together could reach the voice in either
// order: a reply's second language before its first, which then interrupted it, or a
// call's sentences reversed. Each command here waits until the one before it has been
// handed to the voice.

export interface SpeechQueue {
  /** Sends `run` once everything asked before it has been sent; `failed` gets its error. */
  say(run: () => Promise<unknown>, failed: (err: unknown) => void): void;
  /** Resolves when all pending commands have been handed to the voice. */
  sent(): Promise<unknown>;
  /** Stops the voice now, drops what still waits, and stops it again once anything
   *  already on its way has arrived, so nothing asked before Stop is said after it. */
  stop(): void;
}

export function speechQueue(stopVoice: () => Promise<unknown>): SpeechQueue {
  let last: Promise<unknown> = Promise.resolve();
  // Bumped by Stop: a command asked before it is not sent.
  let epoch = 0;
  const silence = () => stopVoice().catch(() => {});
  return {
    say(run, failed) {
      const asked = epoch;
      last = last.then(() => (asked === epoch ? run() : undefined)).catch(failed);
    },
    sent: () => last,
    stop() {
      epoch += 1;
      // Neither stop may arrive after the next message starts.
      last = Promise.all([silence(), last.then(silence)]);
    },
  };
}
