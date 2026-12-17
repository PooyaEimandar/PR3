// Shared by native and browser hosts. Spreadsheet text is untrusted data.
// Render it literally, outside the chat log, generation, search and sync.
export interface WorkbookAnswer {
  sheet: string;
  sheets: string[];
  row_count: number;
  columns: string[];
  title: string;
  summary: string;
  headers: string[];
  rows: string[][];
  notes: string[];
  metric: string | null;
  chart: number | null;
  reply?: string;
  edits?: Edit[];
  unchanged?: string[];
}
type Edit = { sheet: string; cell: string; before: string; value: string };
type Exchange = { question: string; answer: string };
type Question = { question: string; sheet: string | null; metric: string | null; history: Exchange[] };
type Adapter = {
  analyze: (file: File, query: Question, signal: AbortSignal) => Promise<WorkbookAnswer>;
  save: (rows: string[][]) => Promise<string | null>;
  revise: (file: File, edits: Edit[]) => Promise<string | null>;
};

export function isWorkbook(file: File): boolean {
  return /\.(xlsx|xlsm|xlsb|xls)$/i.test(file.name) ||
    /^application\/(vnd\.ms-excel(?:\.sheet\.macroenabled\.12)?|vnd\.openxmlformats-officedocument\.spreadsheetml\.sheet)$/i.test(file.type) && !/\.csv$/i.test(file.name);
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, text = "", cls = ""): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  node.textContent = text;
  return node;
}

function tableFor(answer: WorkbookAnswer): HTMLElement {
  const wrap = el("div", "", "workbook-table");
  wrap.tabIndex = 0;
  const table = el("table");
  table.setAttribute("aria-label", answer.title);
  const review = answer.headers[0] === "Location" && answer.headers[1] === "Finding";
  table.classList.toggle("workbook-findings", review);
  const head = table.createTHead().insertRow();
  for (const h of answer.headers) {
    const th = el("th", h);
    th.scope = "col";
    head.append(th);
  }
  const body = table.createTBody();
  const chart = answer.chart;
  // The numbers shown are the original Rust decimals. Only the width of a
  // bar is approximate. Negative amounts are marked with their original sign.
  const max = chart === null ? 0 : Math.max(0, ...answer.rows.map(r => Math.abs(Number(r[chart]))));
  for (const row of answer.rows) {
    const tr = body.insertRow();
    row.forEach((value, index) => {
      const td = tr.insertCell();
      td.textContent = review && index === 1 ? value.replace(" blank in mostly numeric column", " blank") : value;
      if ((answer.headers[index] === "Average" || row[0] === "Average") && /\.[0-9]{13,}$/.test(value)) {
        const short = Number(value).toPrecision(12).replace(/(\.\d*?)0+$/, "$1").replace(/\.$/, "");
        td.textContent = "≈ " + short;
        td.title = value;
      }
      if (chart === index && max > 0) {
        const bar = el("progress");
        bar.setAttribute("aria-hidden", "true");
        bar.max = max;
        bar.value = Math.abs(Number(value));
        bar.classList.toggle("negative", Number(value) < 0);
        td.append(bar);
      }
    });
  }
  wrap.append(table);
  return wrap;
}

function openWorkbook(file: File, first: string, adapter: Adapter): void {
  const dialog = el("dialog");
  dialog.id = "workbook";
  dialog.setAttribute("aria-label", "Workbook analysis");
  const session = new AbortController();
  const close = el("button", "Close", "quiet");
  const heading = el("div", "", "workbook-heading");
  heading.append(el("h2", file.name), close);
  const scope = el("div", "", "workbook-scope");
  const sheets = el("select");
  sheets.setAttribute("aria-label", "Worksheet");
  const size = el("span", "", "meta");
  scope.hidden = true;
  scope.append(sheets, size);
  const view = el("div", "", "workbook-view");
  const history = el("div");
  const report = el("article");
  const status = el("div", "", "workbook-status meta");
  status.setAttribute("role", "status");
  const draft = el("section", "", "workbook-draft");
  const edits = new Map<string, Edit>();
  const exchanges: Exchange[] = [];
  view.append(history, report, draft, status);
  const form = el("form", "", "composer-line");
  const question = el("input");
  question.type = "text";
  question.setAttribute("aria-label", "Workbook question");
  question.placeholder = "Ask about this workbook…";
  question.autocomplete = "off";
  question.spellcheck = false;
  const ask = el("button", "Ask", "small");
  ask.type = "submit";
  const save = el("button", "Export .xlsx", "secondary small");
  save.type = "button";
  form.append(question, ask);
  dialog.append(heading, scope, view, form);
  document.body.append(dialog);
  let busy = false;
  let saving = false;
  let metric: string | null = null;
  let output: string[][] = [];

  function controls(): void {
    sheets.disabled = busy;
    ask.disabled = busy || !question.value.trim();
    save.disabled = busy;
    close.disabled = saving;
    for (const button of draft.querySelectorAll("button")) button.disabled = busy;
  }
  function discard(): void {
    if (saving) return;
    session.abort();
    dialog.close();
    dialog.remove();
  }
  close.onclick = discard;
  dialog.oncancel = event => { event.preventDefault(); discard(); };
  save.onclick = async () => {
    if (busy || !output.length) return;
    saving = busy = true;
    controls();
    try {
      status.textContent = (await adapter.save(output)) ?? "";
    } catch (error) { status.textContent = String(error); }
    finally { saving = busy = false; controls(); }
  };

  function showDraft(): void {
    draft.replaceChildren();
    if (!edits.size) return;
    const list = el("div", "", "workbook-table");
    const table = el("table");
    table.setAttribute("aria-label", "Pending changes");
    const header = table.createTHead().insertRow();
    for (const name of ["Cell", "Current", "New value", ""]) header.append(el("th", name));
    const body = table.createTBody();
    for (const [key, change] of edits) {
      const row = body.insertRow();
      row.insertCell().textContent = change.sheet + "!" + change.cell;
      row.insertCell().textContent = change.before || "(blank)";
      row.insertCell().textContent = change.value || "(blank)";
      const remove = el("button", "×", "quiet");
      remove.setAttribute("aria-label", "Remove");
      remove.title = "Remove " + key;
      remove.type = "button";
      remove.onclick = () => { edits.delete(key); showDraft(); };
      row.insertCell().append(remove);
    }
    list.append(table);
    const apply = el("button", "Save revised copy", "small");
    apply.type = "button";
    apply.onclick = async () => {
      if (busy || !edits.size) return;
      saving = busy = true;
      controls();
      status.textContent = "Preparing a copy…";
      try {
        status.textContent = (await adapter.revise(file, Array.from(edits.values()))) ?? "";
      } catch (error) { status.textContent = String(error); }
      finally { saving = busy = false; controls(); view.scrollTop = view.scrollHeight; }
    };
    draft.append(el("h3", "Pending changes"), list,
      el("p", "Questions still use the original. New formulas are saved as text. Open the copy in Excel to recalculate existing formulas.", "meta"), apply);
  }

  async function submit(text: string): Promise<void> {
    if (!text || busy) return;
    busy = true;
    controls();
    question.value = "";
    status.textContent = "Reading workbook…";
    const sheet = sheets.value || null;
    try {
      const answer = await adapter.analyze(file, { question: text, sheet, metric, history: exchanges }, session.signal);
      if (session.signal.aborted) return;
      if (answer.sheet !== sheet) exchanges.length = 0;
      if (answer.sheet !== sheet || answer.title === "Worksheet summary") metric = null;
      metric = answer.metric ?? metric;
      sheets.replaceChildren(...answer.sheets.map(s => new Option(s, s)));
      sheets.value = answer.sheet;
      scope.hidden = false;
      const count = (n: number, noun: string) => n + " " + noun + (n === 1 ? "" : "s");
      size.textContent = count(answer.row_count, "row") + " · " + count(answer.columns.length, "column");
      save.remove();
      if (report.firstChild) {
        const item = el("details");
        item.append(el("summary", report.querySelector(".workbook-question")?.textContent ?? ""));
        item.append(...Array.from(report.childNodes).slice(1));
        history.append(item);
        if (history.childElementCount > 5) history.firstElementChild?.remove();
      }
      const prose = answer.reply?.trim();
      const generic = answer.title === "Workbook question" || answer.title === "Check the question";
      const title = prose && generic ? "Workbook answer" : answer.title;
      report.replaceChildren(el("p", text, "workbook-question"), el("h3", title));
      if (prose) report.append(el("p", prose, "workbook-reply"));
      if (!prose || !generic) report.append(el("p", answer.summary, answer.summary.length > 70 ? "workbook-description" : "workbook-result"));
      if (answer.edits?.length || answer.unchanged?.length) {
        if (!/\.xlsx$/i.test(file.name)) {
          answer.notes.push("Save a macro-free .xlsx copy before revising this file.");
        } else {
          const next = new Map(edits);
          for (const cell of answer.unchanged ?? []) next.delete(answer.sheet + "!" + cell);
          for (const edit of answer.edits ?? []) next.set(edit.sheet + "!" + edit.cell, edit);
          if (next.size > 32) answer.notes.push("Remove a pending change first. The maximum is 32.");
          else {
            edits.clear();
            for (const [key, edit] of next) edits.set(key, edit);
            showDraft();
          }
        }
      } else if (answer.rows.length) report.append(tableFor(answer));
      const context = [answer.sheet, prose, !prose || !generic ? answer.summary : "", ...answer.rows.slice(0, 4).map(row => row.join(" "))].filter(Boolean).join("\n");
      exchanges.push({ question: text, answer: Array.from(context).slice(0, 1000).join("") });
      if (exchanges.length > 5) exchanges.shift();
      if (!answer.edits?.length || !edits.size) {
        const fields = el("details", "", "workbook-fields");
        fields.append(el("summary", "Columns in " + answer.sheet), el("p", answer.columns.join(" · ")));
        report.append(fields);
      }
      for (const note of answer.notes) {
        if (answer.edits?.length && edits.size && !note.startsWith("Remove a pending") && !note.startsWith("Save a macro-free")) continue;
        report.append(el("p", note, "meta"));
      }
      output = [[title, answer.sheet], ["Question", text]];
      if (prose) output.push(["Local model", prose]);
      if (!prose || !generic) output.push(["Result", answer.summary]);
      output.push(answer.headers, ...answer.rows, ...answer.notes.map(note => [note]));
      if (!answer.edits?.length && !answer.unchanged?.length && (prose || !generic)) report.append(save);
      status.textContent = "";
      const offset = report.getBoundingClientRect().top - view.getBoundingClientRect().top;
      view.scrollTop += offset;
    } catch (error) {
      if (session.signal.aborted) return;
      status.textContent = String(error);
      if (!question.value) question.value = text;
      view.scrollTop = view.scrollHeight;
    } finally {
      busy = false;
      controls();
    }
  }

  question.oninput = controls;
  form.onsubmit = e => { e.preventDefault(); void submit(question.value.trim()); };
  sheets.onchange = () => { exchanges.length = 0; metric = null; void submit("Summary"); };
  dialog.showModal();
  void submit(first);
}

// The composer keeps a File reference until submission. A workbook question
// can never fall through to another attachment, chat, or web search.
export function workbookQueue(adapter: Adapter, changed: () => void) {
  const chips = el("div", "", "file-chips");
  chips.id = "workbook-attachment";
  const error = el("div", "", "meta");
  error.setAttribute("role", "status");
  document.getElementById("composer")!.prepend(chips);
  let file: File | undefined;
  function clear(): void {
    file = undefined;
    chips.replaceChildren();
    error.textContent = "";
    changed();
  }
  function reject(reason: string): void {
    error.textContent = reason;
    const dismiss = el("button", "Dismiss", "quiet");
    dismiss.type = "button";
    dismiss.onclick = () => {
      error.remove();
      error.textContent = "";
      changed();
    };
    error.append(" ", dismiss);
    chips.append(error);
    changed();
  }
  return {
    get pending() { return Boolean(file || error.textContent); },
    clear,
    attach(files: File[], otherFiles: boolean): void {
      if (otherFiles || file || files.length !== 1 || !files[0] || !isWorkbook(files[0])) {
        reject("Choose one workbook separately from other files.");
        return;
      }
      const next = files[0];
      if (!/\.(xlsx|xlsm)$/i.test(next.name) || next.size > 16 * 1024 * 1024 || !next.size) {
        reject("Choose a nonempty .xlsx or .xlsm file up to 16 MiB. Save older Excel formats as .xlsx first.");
        return;
      }
      error.textContent = "";
      file = next;
      const remove = el("button", file.name + " ×", "file-chip");
      remove.type = "button";
      remove.setAttribute("aria-label", "Remove workbook " + file.name);
      remove.onclick = clear;
      chips.replaceChildren(remove);
      changed();
    },
    consume(text: string): "blocked" | "opened" | null {
      if (error.textContent) return "blocked";
      if (!file) return null;
      const selected = file;
      clear();
      openWorkbook(selected, text, adapter);
      return "opened";
    },
  };
}
