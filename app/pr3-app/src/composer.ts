/** Shared by the browser and native chat. Keep programmatic drafts (dictation,
 * editing and cancellation) on the same sizing path as typed and pasted input. */
export function composerDraft(field: HTMLTextAreaElement): (value: string) => void {
  const form = field.form!;
  const nativeSizing = CSS.supports("field-sizing", "content");
  function fit(): void {
    if (nativeSizing || !field.clientWidth) return;
    // Older WebViews: measure at one row so deleting text also shrinks the field.
    const scroll = field.scrollTop;
    const end = field.selectionEnd === field.value.length;
    field.style.height = "auto";
    if (field.value) field.style.height = field.scrollHeight + "px";
    field.scrollTop = end ? field.scrollHeight : scroll;
  }
  if (!nativeSizing) {
    let width = 0;
    new ResizeObserver(([entry]) => {
      if (entry && entry.contentRect.width !== width) {
        width = entry.contentRect.width;
        fit();
      }
    }).observe(field);
    field.addEventListener("input", fit);
  }
  field.addEventListener("keydown", event => {
    if (event.key !== "Enter" || event.isComposing || event.keyCode === 229 ||
        event.shiftKey || event.altKey || field.readOnly) return;
    // Keep Return available for line breaks on a phone's soft keyboard.
    const phone = document.body.matches(".android, .ios") || matchMedia("(pointer: coarse)").matches;
    if (phone && !event.metaKey && !event.ctrlKey) return;
    event.preventDefault();
    if (!event.repeat) form.requestSubmit();
  });
  fit();
  return value => {
    field.value = value;
    fit();
  };
}

/** The label stays still while the reader works through a document. */
export function preparingData(status: HTMLElement): (page: number, total: number) => void {
  const bar = document.createElement("progress");
  bar.className = "file-progress";
  bar.setAttribute("aria-label", "Preparing data");
  status.replaceChildren("Preparing data", bar);
  return (page, total) => {
    bar.max = total;
    if (page > 1) bar.value = page - 1;
  };
}

export interface FileDrop {
  label: string;
  add: (files: File[]) => void;
  error: (message: string) => void;
}

/** Use the WebView's File objects, just like the picker. Never accept paths or
 * URLs as grants to read a file. The active destination can change mid-drag. */
export function fileDrops(destination: () => FileDrop | undefined): void {
  const hint = document.createElement("div");
  hint.className = "file-drop";
  hint.hidden = true;
  const label = document.createElement("span");
  hint.append(label);
  document.body.append(hint);
  const clear = () => { hint.hidden = true; };
  const target = () => document.querySelector("dialog[open]") ? undefined : destination();
  const hover = (event: DragEvent) => {
    const data = event.dataTransfer;
    if (!data?.types.includes("Files")) return;
    event.preventDefault();
    const active = target();
    data.dropEffect = active ? "copy" : "none";
    if (!active) return clear();
    if (label.textContent !== active.label) label.textContent = active.label;
    hint.hidden = false;
  };
  window.addEventListener("dragenter", hover);
  window.addEventListener("dragover", hover);
  window.addEventListener("dragleave", event => {
    if (!event.relatedTarget) clear();
  });
  window.addEventListener("dragend", clear);
  window.addEventListener("blur", clear);
  window.addEventListener("drop", event => {
    clear();
    const data = event.dataTransfer;
    if (!data || (!data.types.includes("Files") && !data.files.length)) return;
    event.preventDefault();
    const active = target();
    if (!active) return;
    if (Array.from(data.items).some(item => item.webkitGetAsEntry?.()?.isDirectory)) {
      active.error("Drop individual files instead of folders.");
      return;
    }
    const files = Array.from(data.files);
    if (files.length) active.add(files);
    else active.error("Couldn’t read the dropped file. Try the file picker.");
  });
}
