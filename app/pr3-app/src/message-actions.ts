// Shared by the native webview and the browser.
export function modelsShortcut(open: (shortcut: HTMLButtonElement) => void): HTMLButtonElement {
  const button = document.createElement("button");
  button.type = "button";
  button.className = "small models-shortcut";
  button.textContent = "Open Models";
  button.setAttribute("aria-controls", "models");
  button.addEventListener("click", () => open(button));
  return button;
}

type Read = (text: string, signal: AbortSignal) => Promise<void>;

const copyIcon = "M9 9h12v12H9z M15 6V3H3v12h3";
const speakerIcon = "M3 9h4l5-4v14l-5-4H3z M16 8a6 6 0 0 1 0 8 M19 5a10 10 0 0 1 0 14";

function icon(button: HTMLButtonElement, label: string, path: string): void {
  button.title = label;
  button.setAttribute("aria-label", label);
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const shape = document.createElementNS(svg.namespaceURI, "path");
  shape.setAttribute("d", path);
  svg.append(shape);
  button.replaceChildren(svg);
}

export async function copyText(text: string): Promise<void> {
  if (navigator.clipboard?.writeText) {
    try { await navigator.clipboard.writeText(text); return; }
    catch { /* Some embedded webviews only support a user-initiated selection copy. */ }
  }
  const field = document.createElement("textarea");
  const focus = document.activeElement;
  field.readOnly = true;
  field.value = text;
  field.className = "copy-buffer";
  document.body.append(field);
  try {
    field.select();
    if (!document.execCommand("copy")) throw Error("Couldn’t copy the message.");
  } finally {
    field.remove();
    if (focus instanceof HTMLElement) focus.focus({ preventScroll: true });
  }
}

// Never include the timestamp, action labels, expandable sources or tool controls.
function messageText(message: HTMLElement): string {
  return Array.from(message.childNodes, node => {
    if (node instanceof Text) return node.data;
    if (!(node instanceof HTMLElement) || node.matches(".message-meta, details, [hidden], .cut-note, .research-kept, .workbook-draft")) return "";
    if (node.matches(".workbook-view")) {
      return Array.from(node.children, part => part instanceof HTMLElement && !part.matches("details, button")
        ? part.innerText : "").filter(Boolean).join("\n");
    }
    return node.innerText;
  }).filter(Boolean).join("\n").trim();
}

export function messageActions(read: Read) {
  let current: { button: HTMLButtonElement | undefined; controller: AbortController } | undefined;
  function clear(cancel: boolean) {
    if (!current) return;
    const { button, controller } = current;
    current = undefined;
    if (cancel) controller.abort();
    if (!button) return;
    icon(button, "Read aloud", speakerIcon);
    button.classList.remove("reading");
  }
  const stop = () => clear(true);
  const stopAutomatic = () => { if (!current?.button) stop(); };
  window.addEventListener("pagehide", stop);

  // A tap always wins, even if a new reply arrives while reading an older one.
  async function playText(text: string, button?: HTMLButtonElement) {
    if (!button && current?.button) return;
    const toggleOff = button && current?.button === button;
    stop();
    if (toggleOff || !text.trim()) return;
    const controller = new AbortController();
    current = { button, controller };
    if (button) {
      button.classList.add("reading");
      icon(button, "Stop reading", "M6 6h12v12H6z");
    }
    try {
      await read(text, controller.signal);
    } catch (error) {
      if (!controller.signal.aborted) throw error;
    } finally {
      if (current?.controller === controller) clear(false);
    }
  }
  function add(message: HTMLElement, footer: HTMLElement, spoken?: string) {
    const actions = document.createElement("span");
    actions.className = "message-actions";
    const copy = document.createElement("button");
    const play = document.createElement("button");
    copy.type = play.type = "button";
    icon(copy, "Copy message", copyIcon);
    icon(play, "Read aloud", speakerIcon);
    const feedback = document.createElement("span");
    feedback.setAttribute("role", "status");
    let timer: number | undefined;
    function notify(text: string) {
      window.clearTimeout(timer);
      feedback.textContent = text;
      timer = window.setTimeout(() => { feedback.textContent = ""; icon(copy, "Copy message", copyIcon); }, 2500);
    }
    copy.onclick = async () => {
      try {
        await copyText(messageText(message));
        icon(copy, "Copied", "M4 12l5 5L20 6");
        notify("Copied");
      } catch { notify("Couldn’t copy"); }
    };
    play.onclick = async () => {
      try {
        await playText(spoken ?? messageText(message), play);
      } catch (error) {
        notify(error instanceof Error ? error.message : String(error));
      }
    };
    actions.append(copy, play, feedback);
    footer.prepend(actions);
  }
  return { add, stop, stopAutomatic, automatic: (text: string) => playText(text) };
}

// Web clients don't have the native call model. Never pass a message to a remote voice.
export async function localSpeech(text: string, signal: AbortSignal): Promise<void> {
  const synth = window.speechSynthesis;
  const voices = synth?.getVoices().filter(voice => voice.localService) ?? [];
  const language = navigator.language.split("-")[0];
  const voice = voices.find(v => v.default) ?? voices.find(v => v.lang.split("-")[0] === language) ?? voices[0];
  if (!voice) throw Error("No offline voice available.");
  const line = new SpeechSynthesisUtterance(text);
  line.voice = voice;
  line.lang = voice.lang;
  await new Promise<void>((resolve, reject) => {
    line.onend = () => resolve();
    line.onerror = () => reject(Error("Couldn’t play this message."));
    signal.addEventListener("abort", () => { synth.cancel(); resolve(); }, { once: true });
    synth.speak(line);
  });
}
