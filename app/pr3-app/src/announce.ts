// What a screen reader hears through a live region: the region is emptied, then filled
// in the next frame, so the same words said twice are still heard twice. Lines said in
// one frame are heard together: a reply and the offer that follows it in the same frame
// would otherwise leave only the offer.
export function announcer(region: { textContent: string | null }, nextFrame: (run: () => void) => unknown) {
  let waiting: string[] = [];
  return (text: string): void => {
    if (!text) return;
    if (waiting.push(text) > 1) return;
    region.textContent = "";
    nextFrame(() => {
      region.textContent = waiting.join("\n");
      waiting = [];
    });
  };
}
