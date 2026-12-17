// Shared by Tauri and the static browser build. Nothing in this dialog enters
// chat, the model, the document index or sync. Only Export hands off a file.
export type PhotoCell = { text: string; x: number; y: number; width: number; height: number };
export type Grid = PhotoCell[][];
export type PhotoRow = { photo: number; cells: string[] };
type Pixels = { gray: Uint8Array; width: number; height: number };
type SheetRow = { photo: number; cells: PhotoCell[] };
type Adapter = {
  scan: (image: Pixels, signal: AbortSignal) => Promise<Grid>;
  save: (rows: PhotoRow[], numbers: boolean) => Promise<string | null>;
};
const empty = (): PhotoCell => ({ text: "", x: 0, y: 0, width: 0, height: 0 });
const letter = (i: number): string => (i < 26 ? "" : "A") + String.fromCharCode(65 + i % 26);

export function isPhoto(file: File): boolean {
  return /^image\/(png|jpeg|webp|hei[cf])$/i.test(file.type) || /\.(jpe?g|png|webp|hei[cf])$/i.test(file.name);
}

// Decode using the platform's EXIF-aware codecs. Keep only bounded, upright
// grayscale pixels for comparison with the table. Release full-size bitmaps.
async function pixels(file: File): Promise<Pixels> {
  if (!isPhoto(file) || file.size > 32 * 1024 * 1024) throw Error("Choose a photo up to 32 MiB.");
  const source = await createImageBitmap(file).catch(() => { throw Error("Cannot read this photo. Try JPEG or PNG."); });
  const canvas = document.createElement("canvas");
  try {
    if (source.width * source.height > 24_000_000) throw Error("Crop this photo to 24 megapixels or less.");
    const scale = Math.min(1, 1600 / Math.max(source.width, source.height),
      Math.sqrt(2_000_000 / (source.width * source.height)));
    const width = canvas.width = Math.floor(source.width * scale);
    const height = canvas.height = Math.floor(source.height * scale);
    if (width < 8 || height < 8) throw Error("Photo is too small. Choose a larger image.");
    const ctx = canvas.getContext("2d");
    if (!ctx) throw Error("Photo decoding is unavailable.");
    ctx.fillStyle = "#fff";
    ctx.fillRect(0, 0, width, height);
    ctx.drawImage(source, 0, 0, width, height);
    const rgba = ctx.getImageData(0, 0, width, height).data;
    const gray = new Uint8Array(width * height);
    for (let i = 0; i < gray.length; i++) {
      const p = 4 * i;
      gray[i] = (77 * rgba[p]! + 150 * rgba[p + 1]! + 29 * rgba[p + 2]!) >> 8;
    }
    return { gray, width, height };
  } finally {
    source.close();
    canvas.width = canvas.height = 0;
  }
}

function element<K extends keyof HTMLElementTagNameMap>(tag: K, text = "", cls = ""): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (text) node.textContent = text;
  if (cls) node.className = cls;
  return node;
}

function action(text: string, cls = "secondary small"): HTMLButtonElement {
  const button = element("button", text, cls);
  button.type = "button";
  return button;
}

// Match local actions before the web/chat routing decision. Without an
// attachment, require a photo-specific command so Excel questions stay in chat.
export function photoCommand(text: string, attached: boolean): boolean {
  const request = text.trim().toLowerCase();
  if (/^\/(?:excel|photos-to-excel)(?:\s|$)/.test(request)) return true;
  const workbook = /\b(?:excel|xlsx|spreadsheet|workbook)\b/;
  const photo = /\b(?:photos?|pictures?|images?|screenshots?|scans?)\b/;
  if (!workbook.test(request) || (!attached && !photo.test(request))) return false;
  const action = request.replace(/^(?:(?:can|could|would) you |i(?: want|'d like) to )?(?:please )?/, "");
  if (attached && /^(?:excel|\.?xlsx|spreadsheet|workbook)[.!]?$/.test(action)) return true;
  // "Convert an Excel workbook to pictures" describes the reverse operation.
  if (/^(?:photos?|pictures?|images?|screenshots?|scans?) (?:to|into) /.test(action)) return true;
  if (!/^(?:convert|turn|make|create|extract|export|save|put|read|scan|transfer|transform)\b/.test(action)) return false;
  const target = action.search(workbook);
  const source = action.search(photo);
  if (source >= 0 && target < source) {
    return /\b(?:from|using|of|with|for)\b/.test(action.slice(target, source));
  }
  if (action.startsWith("read ")) return /\b(?:into|to)\b/.test(action.slice(0, target));
  return /\b(?:to|into|as|in|for|using)\b/.test(action.slice(0, target))
    || /^(?:make|create|export)\b/.test(action);
}

// Keep the original Files in memory, separate from persisted document IDs.
// A typo with photos attached must never fall through to a chat or search turn.
export function photoQueue(open: (files: File[]) => void, changed: () => void) {
  const chips = element("div", "", "file-chips");
  chips.id = "photo-attachments";
  const hint = element("div", "", "meta");
  hint.id = "photo-hint";
  hint.setAttribute("role", "status");
  document.getElementById("composer")!.prepend(chips, hint);
  let files: File[] = [];
  function render(): void {
    chips.replaceChildren();
    files.forEach((file, i) => {
      const chip = action(file.name + " ×", "file-chip");
      chip.setAttribute("aria-label", "Remove photo " + file.name);
      chip.onclick = () => { files.splice(i, 1); render(); };
      chips.append(chip);
    });
    hint.textContent = "";
    changed();
  }
  function clear(): void {
    files = [];
    render();
  }
  return {
    get pending() { return files.length > 0; },
    clear,
    attach(selected: File[]): void {
      if (!selected.every(isPhoto) || files.length + selected.length > 12) {
        hint.textContent = "Choose up to 12 photos separately from other files.";
        return;
      }
      files.push(...selected);
      render();
    },
    consume(text: string) {
      if (photoCommand(text, files.length > 0)) {
        const selected = files;
        clear();
        open(selected);
        return "opened";
      }
      if (!files.length) return null;
      hint.textContent = "Nothing sent. Type /excel to review these photos or remove them to chat.";
      return "blocked";
    },
  };
}

function preview(canvas: HTMLCanvasElement, source: Pixels, cell?: PhotoCell): void {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const x = cell?.width ? Math.max(0, cell.x - 14) : 0;
  const y = cell?.height ? Math.max(0, cell.y - 10) : 0;
  const w = canvas.width = cell?.width ? Math.min(source.width - x, cell.width + 28) : source.width;
  const h = canvas.height = cell?.height ? Math.min(source.height - y, cell.height + 20) : source.height;
  const image = ctx.createImageData(w, h);
  for (let line = 0; line < h; line++) {
    for (let column = 0; column < w; column++) {
      const value = source.gray[(line + y) * source.width + x + column]!;
      const p = (w * line + column) * 4;
      image.data[p] = image.data[p + 1] = image.data[p + 2] = value;
      image.data[p + 3] = 255;
    }
  }
  ctx.putImageData(image, 0, 0);
}

export function photosToExcel(adapter: Adapter): (files?: File[]) => void {
  const dialog = element("dialog");
  dialog.id = "photos";
  dialog.setAttribute("aria-labelledby", "photo-title");
  const heading = element("div", "", "photo-heading");
  const title = element("h2", "Photos to Excel");
  title.id = "photo-title";
  const close = action("Close", "quiet");
  heading.append(title, close);
  const intro = element("div", "", "photo-intro");
  const choose = action("Choose photos", "small");
  const picker = element("input");
  picker.type = "file";
  picker.id = "photo-picker";
  picker.multiple = picker.hidden = true;
  picker.accept = "image/png,image/jpeg,image/webp,image/heic,image/heif";
  intro.append(element("strong", "Turn a table or a list of numbers into a workbook"),
    element("p", "Choose up to 12 clear, upright photos or screenshots. Processing stays on this device, outside chat and saved files.", "meta"),
    choose, picker);
  const credits = element("details", "", "photo-credits");
  credits.append(element("summary", "OCR credits"), element("p",
    "Original Ocrs models by Robert Knight · huggingface.co/robertknight/ocrs · CC BY-SA 4.0 · creativecommons.org/licenses/by-sa/4.0/"));
  intro.append(credits);
  const status = element("p", "", "photo-status meta");
  status.setAttribute("role", "status");
  const skipped = element("p", "", "photo-status meta");
  skipped.setAttribute("role", "alert");
  const review = element("div", "", "photo-review");
  const sourceBar = element("div", "", "photo-source");
  const sourceLabel = element("strong");
  const reset = action("Whole photo", "quiet");
  sourceBar.append(sourceLabel, reset);
  const canvas = element("canvas");
  canvas.setAttribute("aria-label", "Source image");
  const fullValue = element("div", "", "photo-value");
  const scroll = element("div", "", "photo-grid");
  const table = element("table");
  table.setAttribute("aria-label", "Review recognized values");
  scroll.append(table);
  const options = element("div", "", "photo-actions");
  const addColumn = action("+ Column");
  const addRow = action("+ Row");
  const counts = element("span", "", "meta");
  options.append(addRow, addColumn, counts);
  const numeric = element("input");
  numeric.type = "checkbox";
  const label = element("label");
  label.append(numeric, " Use numbers for plain decimals up to 15 digits");
  const exportButton = action("Export .xlsx", "small");
  exportButton.id = "export-photos";
  const footer = element("div", "", "photo-footer");
  footer.append(label, exportButton);
  review.append(sourceBar, canvas, fullValue, element("p", "Scroll across wide tables. Tap a cell to check every digit and decimal point against the photo.", "meta"),
    scroll, options, footer);
  dialog.append(heading, intro, skipped, status, review);
  document.body.append(dialog);

  let rows: SheetRow[] = [];
  const images = new Map<number, Pixels>();
  let current = 1;
  let session = new AbortController();
  let saving = false;
  const values = (): PhotoRow[] => rows.map(row => ({ photo: row.photo, cells: row.cells.map(c => c.text) }));
  const columns = (): number => Math.max(1, ...rows.map(row => row.cells.length));
  function show(photo: number, cell?: PhotoCell, address = ""): void {
    const image = images.get(photo);
    if (!image) return;
    current = photo;
    sourceLabel.textContent = "Photo " + photo + address;
    fullValue.textContent = cell?.text ?? "";
    preview(canvas, image, cell);
  }

  function check(): void {
    const data = values();
    const keys = data.map(row => JSON.stringify(row.cells));
    const seen = new Set<string>(), repeated = new Set<string>();
    for (const key of keys) {
      if (seen.has(key)) repeated.add(key);
      seen.add(key);
    }
    let duplicates = 0;
    const body = table.tBodies[0];
    if (!body) return;
    for (const [i, key] of keys.entries()) {
      const tr = body.rows[i];
      if (!tr) continue;
      const duplicate = repeated.has(key);
      if (duplicate) duplicates++;
      tr.classList.toggle("duplicate", duplicate);
      tr.title = duplicate ? "Duplicate row" : "";
    }
    const ambiguous = table.querySelectorAll(".uncertain").length;
    const oversized = table.querySelector<HTMLInputElement>("[aria-invalid=true]");
    const blank = data.some(row => row.cells.every(s => !s.trim()));
    counts.textContent = rows.length + " rows" + (duplicates ? " · " + duplicates + " duplicate rows" : "") +
      (ambiguous ? " · Check " + ambiguous + " highlighted" : "") +
      (blank ? " · Fill or remove empty rows" : "") +
      (oversized ? " · Shorten " + oversized.getAttribute("aria-label") + " to 1,024 UTF-8 bytes" : "");
    exportButton.disabled = saving || !rows.length || blank || !!oversized;
    addRow.disabled = saving || rows.length >= 2000 || (rows.length + 1) * columns() > 16000;
    addColumn.disabled = saving || columns() >= 32 || rows.length * (columns() + 1) > 16000;
  }

  function render(): void {
    show(current);
    table.replaceChildren();
    const cols = columns();
    table.classList.toggle("one-photo", images.size === 1);
    const lengths = Array.from({ length: cols }, (_, j) =>
      Math.min(20, Math.max(4, ...rows.map(row => row.cells[j]?.text.length ?? 0))));
    const header = table.createTHead().insertRow();
    for (const text of ["Source", ...Array.from({ length: cols }, (_, j) => letter(j)), "Edit"]) {
      header.append(element("th", text));
    }
    const body = table.createTBody();
    rows.forEach((row, i) => {
      const tr = body.insertRow();
      const photo = action("Photo " + row.photo, "quiet");
      photo.onclick = () => show(row.photo);
      tr.insertCell().append(photo);
      while (row.cells.length < cols) row.cells.push(empty());
      row.cells.forEach((cell, j) => {
        const input = element("input");
        const address = letter(j) + (i + 1);
        input.value = cell.text;
        input.type = "text";
        input.size = lengths[j] ?? 8;
        input.spellcheck = false;
        input.autocomplete = "off";
        input.setAttribute("autocorrect", "off");
        input.setAttribute("autocapitalize", "off");
        input.setAttribute("aria-label", "Cell " + address);
        input.onfocus = () => show(row.photo, cell, " · " + address);
        const flag = (): void => {
          const uncertain = /[?\uFFFD]|[0-9][OoIl]|[OoIl][0-9]/.test(input.value);
          // HTML maxlength silently truncates pasted identifiers and counts
          // UTF-16 code units. The Rust writer limits each value by UTF-8 bytes.
          const tooLong = input.value.length > 341 && new TextEncoder().encode(input.value).length > 1024;
          input.setAttribute("aria-invalid", String(tooLong));
          input.classList.toggle("uncertain", uncertain || tooLong);
          input.title = tooLong ? "Maximum cell size is 1,024 UTF-8 bytes." : uncertain ? "Check this value against the photo" : "";
        };
        input.oninput = () => {
          cell.text = input.value;
          fullValue.textContent = input.value;
          input.size = Math.min(20, Math.max(lengths[j] ?? 4, input.value.length));
          flag();
          check();
        };
        flag();
        tr.insertCell().append(input);
      });
      const remove = action("×", "quiet");
      remove.setAttribute("aria-label", "Remove row " + (i + 1));
      remove.onclick = () => { rows.splice(i, 1); render(); };
      tr.insertCell().append(remove);
    });
    check();
  }

  async function read(files: File[]): Promise<void> {
    if (!files.length) return;
    if (files.length > 12) { status.textContent = "Choose at most 12 photos."; return; }
    const { signal } = session;
    skipped.textContent = "";
    intro.hidden = true;
    const errors: string[] = [];
    for (const [i, file] of files.entries()) {
      if (signal.aborted) return;
      status.textContent = "Reading photo " + (i + 1) + " of " + files.length + " on this device…";
      try {
        const image = await pixels(file);
        if (signal.aborted) return;
        const grid = await adapter.scan(image, signal);
        if (signal.aborted) return;
        if ((rows.length + grid.length) * Math.max(columns(), ...grid.map(line => line.length)) > 16000 ||
            rows.length + grid.length > 2000) throw Error("Too large. Split the selection.");
        images.set(i + 1, image);
        for (const cells of grid) rows.push({ photo: i + 1, cells });
      } catch (error) {
        if (signal.aborted) return;
        errors.push("Photo " + (i + 1) + " skipped. " + String(error instanceof Error ? error.message : error));
      }
    }
    // A save result must not hide the fact that some photos were omitted.
    status.textContent = "";
    skipped.textContent = errors.join(" ");
    review.hidden = !rows.length;
    intro.hidden = Boolean(rows.length);
    if (rows[0]) { current = rows[0].photo; render(); }
  }

  choose.onclick = () => picker.click();
  picker.onchange = () => {
    const files = Array.from(picker.files ?? []);
    picker.value = "";
    void read(files);
  };
  reset.onclick = () => show(current);
  addRow.onclick = () => {
    rows.push({ photo: current, cells: Array.from({ length: columns() }, empty) });
    render();
    scroll.scrollTop = scroll.scrollHeight;
  };
  addColumn.onclick = () => { for (const row of rows) row.cells.push(empty()); render(); scroll.scrollLeft = scroll.scrollWidth; };
  exportButton.onclick = async () => {
    if (saving || exportButton.disabled) return;
    saving = true;
    close.disabled = true;
    review.inert = true;
    check();
    try {
      const result = await adapter.save(values(), numeric.checked);
      status.textContent = result ?? "";
    } catch (error) {
      status.textContent = String(error);
    } finally {
      review.inert = false;
      close.disabled = saving = false;
      check();
    }
  };
  function discard(): void {
    session.abort();
    rows = [];
    images.clear();
    canvas.width = canvas.height = 0;
    table.replaceChildren();
    status.textContent = skipped.textContent = "";
    fullValue.textContent = sourceLabel.textContent = counts.textContent = "";
    picker.value = "";
  }
  close.onclick = () => { discard(); dialog.close(); };
  dialog.oncancel = event => { if (saving) event.preventDefault(); else discard(); };
  dialog.onclose = () => { if (!dialog.open) discard(); };
  return (files: File[] = []) => {
    if (dialog.open) return;
    session = new AbortController();
    review.hidden = true;
    intro.hidden = false;
    numeric.checked = false;
    dialog.showModal();
    if (files.length) void read(files);
  };
}
