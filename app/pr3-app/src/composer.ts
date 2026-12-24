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
