// Shared by native and browser hosts. Spreadsheet text is untrusted data.
// Render directly in the log. Never send workbook turns to chat, search or sync.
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
type Edit = { sheet: string; cell: string; before: string; value: string; formula?: boolean };
type Exchange = { question: string; answer: string };
type Question = { question: string; sheet: string | null; metric: string | null; history: Exchange[] };
type Adapter = {
  message: (kind: "user" | "assistant", text: string) => HTMLElement;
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

// A standalone save command approves the visible draft. A combined fix and
// export can only use formulas already shown in this file's review.
const saveCommand = /^(?:(?:please|can you|could you)\s+)*(?:export|save|download|share)(?:\s+(?:it|this|that|a|the|my|as|an|new|revised|fixed|updated|corrected|excel|workbook|file|copy|xlsx|changes|version|please))*[.!?]*$/i;
const fixAndSave = /^(?:(?:please|can you|could you)\s+)*(?:fix|repair|correct|apply)(?:\s+(?:it|them|these|those|the|all|issues|errors|problems|formulas|missing|fixes|changes))*[ ,]+(?:and |then |and then )?(.+)$/i;

function workbookSession(file: File, adapter: Adapter, chips: HTMLElement, remove: HTMLButtonElement, changed: () => void) {
  const session = new AbortController();
  const sheets = el("select");
  sheets.setAttribute("aria-label", "Worksheet");
  sheets.hidden = true;
  chips.append(sheets);
  const draft = el("section", "", "workbook-draft");
  const edits = new Map<string, Edit>();
  const declined = new Set<string>();
  const exchanges: Exchange[] = [];
  let reviewed: string[][] = [];
  // A visible formula draft has already been reviewed. Preserve removals
  // when the user subsequently asks to save that draft.
  let proposed = false;
  let busy = false;
  let saving = false;
  let metric: string | null = null;
  let status = el("div");
  const save = el("button", "Export report", "secondary small");
  save.type = "button";

  function controls(): void {
    sheets.disabled = busy;
    save.disabled = busy;
    remove.disabled = saving;
    for (const button of draft.querySelectorAll("button")) button.disabled = busy;
    changed();
  }

  async function exportFile(rows?: string[][]): Promise<void> {
    if (saving || session.signal.aborted || (!rows && !edits.size)) return;
    saving = busy = true;
    controls();
    status.textContent = rows ? "Preparing the report…" : "Preparing the revised workbook…";
    try {
      const result = rows ? await adapter.save(rows) : await adapter.revise(file, Array.from(edits.values()));
      status.textContent = result ?? "";
    } catch (error) {
      status.textContent = String(error);
    } finally {
      saving = busy = false;
      if (!session.signal.aborted) {
        controls();
        status.scrollIntoView({ block: "nearest" });
      }
    }
  }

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
      remove.onclick = () => {
        if (change.formula) declined.add(key);
        edits.delete(key);
        showDraft();
      };
      row.insertCell().append(remove);
    }
    list.append(table);
    const apply = el("button", "Save revised copy", "small");
    apply.type = "button";
    apply.onclick = () => { if (!busy) void exportFile(); };
    const guidance = Array.from(edits.values()).some(edit => !edit.formula && edit.value.startsWith("="))
      ? " Your typed formulas will be stored as text." : "";
    draft.append(el("h3", "Pending changes"), list,
      el("p", "Questions use the original. Open the copy in Excel to recalculate formulas." + guidance, "meta"), apply);
  }

  async function submit(text: string): Promise<void> {
    if (!text || busy || session.signal.aborted) return;
    busy = true;
    save.remove();
    draft.remove();
    controls();
    adapter.message("user", text).classList.add("workbook-question");
    const bubble = adapter.message("assistant", "");
    bubble.classList.add("workbook-turn");
    const report = el("article", "", "workbook-view");
    status = el("div", "Reading workbook…", "workbook-status meta");
    status.setAttribute("role", "status");
    bubble.prepend(report, draft, status);
    const sheet = sheets.value || null;
    const label = el("div", file.name, "meta");
    report.append(label);
    bubble.scrollIntoView({ block: "nearest" });
    try {
      const combined = saveCommand.test(fixAndSave.exec(text)?.[1] ?? "");
      const saveOnly = saveCommand.test(text);
      if (saveOnly || (combined && proposed)) {
        if (edits.size) await exportFile();
        else status.textContent = "There are no pending changes. Ask me to fix the issues or specify a cell to change.";
        return;
      }
      const answer = await adapter.analyze(file, { question: text, sheet, metric, history: exchanges }, session.signal);
      if (session.signal.aborted) return;
      if (answer.sheet !== sheet) { exchanges.length = 0; reviewed = []; proposed = false; }
      if (answer.sheet !== sheet || answer.title === "Worksheet summary") metric = null;
      metric = answer.metric ?? metric;
      sheets.replaceChildren(...answer.sheets.map(s => new Option(s, s)));
      sheets.value = answer.sheet;
      sheets.hidden = answer.sheets.length < 2;
      label.textContent = file.name + " · " + answer.sheet;
      const previewed = !!answer.edits?.length && answer.edits.every(edit => edit.formula &&
        reviewed.some(row => row[0] === edit.cell && row[2] === edit.value));
      if (answer.headers[0] === "Location" && !answer.edits?.length) {
        reviewed = answer.rows;
        proposed = false;
      }
      let merged = false;
      const prose = answer.reply?.trim();
      const generic = answer.title === "Workbook question" || answer.title === "Check the question";
      const title = prose && generic ? "Workbook answer" : answer.title;
      report.append(el("h3", title));
      if (prose) report.append(el("p", prose, "workbook-reply"));
      if (!prose || !generic) report.append(el("p", answer.summary, answer.summary.length > 70 ? "workbook-description" : "workbook-result"));
      if (answer.edits?.length || answer.unchanged?.length) {
        if (!/\.xlsx$/i.test(file.name)) {
          answer.notes.push("Save a macro-free .xlsx copy before revising this file.");
        } else {
          const next = new Map(edits);
          const accepted: string[] = [];
          for (const cell of answer.unchanged ?? []) next.delete(answer.sheet + "!" + cell);
          for (const edit of answer.edits ?? []) {
            const key = edit.sheet + "!" + edit.cell;
            // Don't silently reapply a declined formula or overwrite a
            // specific value on export. A fresh preview can offer it again.
            if (edit.formula && (next.has(key) || (combined && declined.has(key)))) continue;
            next.set(key, edit);
            accepted.push(key);
          }
          if (next.size > 32) answer.notes.push("Remove a pending change first. The maximum is 32.");
          else {
            edits.clear();
            for (const key of accepted) declined.delete(key);
            for (const [key, edit] of next) edits.set(key, edit);
            merged = true;
            if (answer.edits?.some(edit => edit.formula)) proposed = true;
            showDraft();
          }
        }
      }
      if (answer.rows.length && (!answer.edits?.length || !merged)) report.append(tableFor(answer));
      const context = [answer.sheet, prose, !prose || !generic ? answer.summary : "", ...answer.rows.slice(0, 4).map(row => row.join(" "))].filter(Boolean).join("\n");
      exchanges.push({ question: text, answer: Array.from(context).slice(0, 1000).join("") });
      if (exchanges.length > 5) exchanges.shift();
      const fields = el("details", "", "workbook-fields");
      fields.append(el("summary", `Columns (${answer.columns.length})`), el("p", answer.columns.join(" · ")));
      for (const note of answer.notes) {
        if (answer.edits?.length && edits.size && !note.startsWith("Remove a pending") && !note.startsWith("Save a macro-free")) continue;
        // Group header detection with the columns. Keep formula, skipped-cell
        // and other calculation warnings visible, including unfamiliar notes.
        const header = /^(?:Headings from row \d+\.|Treated row \d+ as a title\.|Using column letters\. The first row is included in calculations\.)$/.test(note);
        (header ? fields : report).append(el("p", note, "meta"));
      }
      if (!answer.edits?.length || !edits.size) report.append(fields);
      const output = [[title, answer.sheet], ["Question", text]];
      if (prose) output.push(["Local model", prose]);
      if (!prose || !generic) output.push(["Result", answer.summary]);
      output.push(answer.headers, ...answer.rows, ...answer.notes.map(note => [note]));
      status.textContent = "";
      if (combined && previewed && merged && edits.size) {
        await exportFile();
      } else if (!edits.size && !answer.edits?.length && !answer.unchanged?.length && !generic &&
                 !combined && answer.title !== "Review before revising") {
        save.onclick = () => { if (!busy) void exportFile(output); };
        report.append(save);
      }
    } catch (error) {
      if (!session.signal.aborted) status.textContent = String(error);
    } finally {
      busy = false;
      if (!session.signal.aborted) {
        controls();
        if (!status.textContent || !edits.size) bubble.scrollIntoView({ block: "start" });
      }
    }
  }

  sheets.onchange = () => { exchanges.length = 0; reviewed = []; proposed = false; metric = null; void submit("Summary"); };
  return {
    get busy() { return busy; },
    submit,
    close() {
      session.abort();
      if (busy) status.textContent = "Workbook closed.";
      save.remove();
      draft.remove();
    },
  };
}

// Keep the original File only for this thread, until explicitly detached.
// A workbook question must never fall through to regular chat or web search.
export function workbookQueue(adapter: Adapter, changed: () => void) {
  const chips = el("div", "", "file-chips");
  chips.id = "workbook-attachment";
  const error = el("div", "", "meta");
  error.setAttribute("role", "status");
  document.getElementById("composer")!.prepend(chips);
  let active: ReturnType<typeof workbookSession> | undefined;
  function clear(): void {
    // Don't carry an unsent private question into a web-enabled turn.
    if (active || error.textContent) {
      const input = document.querySelector<HTMLInputElement | HTMLTextAreaElement>("#composer #text");
      if (input?.value) {
        input.value = "";
        input.dispatchEvent(new Event("input"));
      }
    }
    active?.close();
    active = undefined;
    chips.replaceChildren();
    error.textContent = "";
    changed();
  }
  function reject(reason: string): void {
    error.textContent = reason;
    const dismiss = el("button", "Dismiss", "quiet");
    dismiss.type = "button";
    dismiss.onclick = () => {
      if (!active) {
        clear();
        return;
      }
      error.remove();
      error.textContent = "";
      changed();
    };
    error.append(" ", dismiss);
    chips.append(error);
    changed();
  }
  return {
    get pending() { return Boolean(active || error.textContent); },
    get busy() { return !!active?.busy; },
    clear,
    attach(files: File[], otherFiles: boolean): void {
      if (otherFiles || active || files.length !== 1 || !files[0] || !isWorkbook(files[0])) {
        reject("Choose one workbook separately from other files.");
        return;
      }
      const next = files[0];
      if (!/\.(xlsx|xlsm)$/i.test(next.name) || next.size > 16 * 1024 * 1024 || !next.size) {
        reject("Choose a nonempty .xlsx or .xlsm file up to 16 MiB. Save older Excel formats as .xlsx first.");
        return;
      }
      error.textContent = "";
      const remove = el("button", next.name + " ×", "file-chip");
      remove.type = "button";
      remove.setAttribute("aria-label", "Remove workbook " + next.name);
      remove.onclick = clear;
      chips.replaceChildren(remove);
      active = workbookSession(next, adapter, chips, remove, changed);
      changed();
    },
    consume(text: string): "blocked" | "opened" | null {
      if (error.textContent) return "blocked";
      if (!active) return null;
      if (active.busy) return "blocked";
      void active.submit(text);
      return "opened";
    },
  };
}
