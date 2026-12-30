// Only bundled texts are read. The OCR source and licence addresses are
// attribution, so viewing this page never sends a network request.
export function renderLicences(panel: HTMLElement, target: "native" | "browser"): void {
  const dialog = document.createElement("dialog");
  dialog.id = "licence-dialog";
  dialog.className = "confirm-dialog licence-dialog";
  dialog.setAttribute("aria-labelledby", "licence-title");
  const title = document.createElement("h2");
  title.id = "licence-title";
  const text = document.createElement("pre");
  text.tabIndex = 0;
  const close = document.createElement("button");
  close.type = "button";
  close.textContent = "Close";
  close.autofocus = true;
  close.onclick = () => dialog.close();
  dialog.append(title, text, close);
  dialog.addEventListener("keydown", event => {
    if (event.key === "Escape") event.stopPropagation();
  });
  panel.append(dialog);

  function entry(name: string, licence: string, file: string, note?: string): void {
    const row = document.createElement("button");
    row.type = "button";
    row.className = "item";
    row.textContent = name;
    const label = document.createElement("span");
    label.className = "meta";
    label.textContent = licence + " ›";
    row.append(label);
    row.onclick = async () => {
      title.textContent = licence;
      text.textContent = "Loading…";
      dialog.showModal();
      const request = new AbortController();
      dialog.addEventListener("close", () => request.abort(), { once: true });
      try {
        const response = await fetch(file, { signal: request.signal });
        if (!response.ok) throw new Error();
        const body = await response.text();
        if (!request.signal.aborted) text.textContent = (note ? note + "\n\n" : "") + body;
      } catch {
        if (!request.signal.aborted) text.textContent = "Couldn’t open this licence. Please try again.";
      }
    };
    panel.append(row);
  }

  entry(target === "native" ? "PR3 and tinyasr speech pack" : "PR3", "Apache License 2.0", "apache-2.0.txt");
  if (target === "native") {
    entry("LFM3-Omni call model", "LFM Open License v1.0", "lfm-open-license.txt",
      "Liquid AI restricts commercial use by companies with annual revenue of US$10 million or more, including affiliates.");
    entry("Silero VAD, in the speech pack", "MIT License", "silero-vad-license.txt");
  } else {
    entry("wllama", "MIT License", "inference/LICENCE");
  }
  function credit(name: string, ...lines: string[]): void {
    const credits = document.createElement("div");
    credits.className = "item";
    credits.textContent = name;
    for (const line of lines) {
      const detail = document.createElement("p");
      detail.className = "meta";
      detail.textContent = line;
      credits.append(detail);
    }
    panel.append(credits);
  }
  credit("Ocrs models by Robert Knight", "CC BY-SA 4.0 · Unmodified models", "https://huggingface.co/robertknight/ocrs", "https://creativecommons.org/licenses/by-sa/4.0/");
  if (target === "native") {
    credit("YODAS v3 by ESPnet, which tinyasr learned from", "CC BY 3.0", "https://huggingface.co/datasets/espnet/yodas3", "https://creativecommons.org/licenses/by/3.0/");
  }
}
