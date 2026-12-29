// The call model streams mono float samples. Use media playback so reading a
// message never opens a microphone or changes the phone's communication route.
export async function readAloud(text: string, choice: { language: string; voice: string }, signal: AbortSignal) {
  const { invoke, Channel } = window.__TAURI__.core;
  if (signal.aborted) return;
  const context = new AudioContext();
  let next = 0;
  let received = 0;
  let expected: number | undefined;
  let playing = 0;
  try {
    // A mobile webview can defer resume until a user gesture. Stop must still work.
    await Promise.race([
      context.resume(),
      new Promise<void>(resolve => signal.addEventListener("abort", () => resolve(), { once: true })),
    ]);
    if (signal.aborted) return;
    const audio = new Channel<ArrayBuffer>();
    await new Promise<void>((resolve, reject) => {
      // Tauri can resolve the command before the last channel packet arrives.
      const check = () => {
        if (received === expected && playing === 0) resolve();
      };
      signal.addEventListener("abort", () => {
        void invoke("stop_reading", { id: audio.id }).catch(() => {});
        resolve();
      }, { once: true });
      audio.onmessage = data => {
        if (signal.aborted) return;
        try {
          const samples = new Float32Array(data);
          const buffer = context.createBuffer(1, samples.length, 24000);
          buffer.copyToChannel(samples, 0);
          const source = context.createBufferSource();
          source.buffer = buffer;
          source.connect(context.destination);
          source.onended = () => { playing--; check(); };
          next = Math.max(next, context.currentTime);
          source.start(next);
          next += buffer.duration;
          received++;
          playing++;
        } catch (error) {
          void invoke("stop_reading", { id: audio.id }).catch(() => {});
          reject(error);
        }
      };
      void invoke<number>("read_message", { text, ...choice, onAudio: audio }).then(count => {
        if (!count) reject(Error("No speech to play."));
        expected = count;
        check();
      }, reject);
    });
  } finally {
    await context.close();
  }
}
