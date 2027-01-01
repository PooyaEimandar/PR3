// The webview only renders. All decisions live in the Rust runtime, and the types below
// mirror what its commands send (src-tauri/src).
import { isWorkbook, workbookQueue, type WorkbookAnswer } from "./workbook.ts";
import { composerDraft, fileDrops, preparingData, type FileDrop } from "./composer.ts";
import { renderLicences } from "./licences.ts";
import { photosToExcel, photoQueue, photoCommand, isPhoto, type Grid } from "./photos.ts";
import { announcer } from "./announce.ts";
import { documentQuotes, researchAnswer, researchReplyText, showRecordedResult } from "./research-answer.ts";
import { markdown, plain, withoutResultLines } from "./markdown.ts";
import { shownNumerals, showWords } from "./numerals.ts";
import { parseCanvasApp } from "./canvas-app.ts";
import { renderToolVisual } from "./tool-visual.ts";
import { turnStop } from "./turn-stop.ts";
import { type DeepStep, deepLine, stepAnnouncer } from "./deep-work.ts";
import { type AbilityView, abilityChoices, abilityOptions, abilityProgress, abilityState, abilityUse, permissionText, recordWords, unchecked, usesFolder } from "./ability.ts";
import { type Change, changeKind, changeSize, diffRows, type ProjectView, projectState, projectStep, testWarning, visible } from "./project.ts";
import { speechQueue } from "./speech-queue.ts";
import { localSpeech, messageActions, modelsShortcut } from "./message-actions.ts";
import { readAloud } from "./read-aloud.ts";
import { type CallOutput, changeCallOutput, sentencesOf, voiceNote } from "./call.ts";
import { base, byLanguage, callLanguage, callLanguageChoices, callLanguageFor, hasLanguage, nameOf, nextLanguage, parseLanguages } from "./language.ts";

const { invoke, Channel } = window.__TAURI__.core;

// An element of index.html, of the kind the script expects.
function find<T extends Element>(selector: string, type: { new (): T; prototype: T }, root: ParentNode = document): T {
  const found = root.querySelector(selector);
  if (!(found instanceof type)) throw new Error(`index.html has no ${selector} of the expected kind`);
  return found;
}

const log = find("#log", HTMLElement);
// What a screen reader hears of the conversation: each finished line once, not the log
// itself, which streaming and day lines change all the time.
const announce = announcer(find("#announcer", HTMLElement), (run) => {
  // A hidden WebView suspends animation frames. Flush the live region so
  // old messages do not pile up and play together when the window returns.
  if (document.hidden) queueMicrotask(run);
  else requestAnimationFrame(run);
});
const form = find("#composer", HTMLFormElement);
const input = find("#text", HTMLTextAreaElement);
const setDraft = composerDraft(input);
const button = find("button[type=submit]", HTMLButtonElement, form);
const stopButton = find("#stop-task", HTMLButtonElement, form);
const deepWork = find("#deep-work", HTMLButtonElement, form);
const abilityPicker = find("#ability-picker", HTMLLabelElement, form);
const abilitySelect = find("#ability", HTMLSelectElement, form);
const folderButton = find("#project-folder", HTMLButtonElement, form);

// A consequential action waiting for the user, built by the trusted side from the
// validated intent (pr3-core's ApprovalRequest).
interface ApprovalRequest {
  request: string;
  operation: string;
  provider: string;
  risk: "low" | "high";
  /** Milliseconds since the epoch. */
  expires_at: number;
}

// What streams in while a turn runs (the host's TurnEvent).
type TurnEvent =
  | { type: "started"; task: number }
  // `cut`: the reply stops at the model's length limit.
  | { type: "result"; text: string; response_ms?: number; cut?: boolean }
  | { type: "token"; text: string }
  | { type: "progress"; text: string }
  // How far a deep work turn is, a few times a second.
  | ({ type: "step" } & DeepStep)
  // A program the turn wrote, to try before it keeps it; answered with program_checked.
  | { type: "program"; check: number; title: string; code: string }
  | { type: "tool"; name: string; arguments: string; success: boolean; output: string; sources?: string[] }
  // `sources`: source labels retained with this task and tasks it explicitly follows, if any.
  | { type: "approval"; request: ApprovalRequest; sources?: string[] }
  // The message opened a new task; the one the conversation was on is set aside.
  | ({ type: "task_opened" } & Opened)
  // The message seemed to start something new; comes once the turn has ended.
  | { type: "new_task" }
  // Before the answer, PR3 summed up a task's earlier exchanges; the dots stay meanwhile.
  | { type: "summary"; task: number; prompt_tokens: number; completion_tokens: number; ms: number };

// Tasks (task.rs): the page a task shows on, and the task as the list shows it.
type PageName = "todo" | "doing" | "done";

interface TaskCard {
  id: number;
  title: string;
  page: PageName;
  /** What it waits on, or how it ended. */
  line: string;
  /** Milliseconds since the epoch. */
  updated_at: number;
}

// One step of a task's chat, as the conversation showed it, and when, in milliseconds
// since the epoch (task.rs's Step).
type Entry = (
  | { type: "user"; text: string }
  | { type: "reply"; text: string; response_ms?: number }
  | { type: "tool"; name: string; arguments: string; success: boolean; output: string; sources?: string[] }
  | { type: "failed"; reason: string; model_required?: boolean }
) & { at: number; result?: string };

// A task opened from the list (task.rs's TaskView).
interface TaskView extends TaskCard {
  owned: boolean;
  parent: { id: number; title: string } | null;
  running: boolean;
  /** Its confirmation card waits for the user; after a restart, ask again. */
  waiting: boolean;
  finished: boolean;
  retryable: boolean;
  interrupted: boolean;
  save_error: string | null;
  chat: Entry[];
}

// The conversation goes back to a task (task.rs's Continued), or the next message
// follows up a finished one (FollowingUp); `previous` is the task set aside.
// A task the conversation goes on in, and the one it set aside (task.rs's Opened).
interface Opened {
  id: number;
  previous: TaskCard | null;
}

interface Continued {
  task: TaskView;
  previous: TaskCard | null;
}

interface FollowingUp {
  parent: TaskCard;
  previous: TaskCard | null;
}

// Words about the task list, answered from it instead of by the model (task.rs's Answer).
type Answer =
  | { type: "open"; cards: TaskCard[] }
  | ({ type: "continued" } & Continued)
  | ({ type: "following_up" } & FollowingUp)
  | { type: "choose"; cards: TaskCard[] }
  | { type: "status"; card: TaskCard }
  | { type: "export"; card: TaskCard }
  | { type: "finished"; card: TaskCard }
  | { type: "choose_finish"; cards: TaskCard[] };

// What a finished turn asks of the host (pr3-core's Action); the UI shows the reply or
// the failure, and the host has handled the rest.
type Action =
  | { type: "reply"; content: string }
  | { type: "failed"; reason: string; model_required?: boolean }
  | { type: "infer" | "call_tool" | "propose" | "trace" };

function openModels(): void {
  showSettings(true);
  openTab("models");
  focusSettings(settingsBack);
}

function failureMessage(failure: { reason: string; model_required?: boolean }, at = Date.now()): HTMLElement {
  const row = el("div", failure.reason, failure.model_required ? "msg model-required" : "msg error");
  if (failure.model_required) row.append(modelsShortcut(openModels));
  return timed(row, at);
}

// Model output is untrusted: always textContent, or markdown(), never innerHTML. A reply
// still coming gets its time once it is in.
function show(kind: string, text: string): HTMLDivElement {
  const el = document.createElement("div");
  el.className = `msg ${kind}`;
  showWords(el, text);
  if (!kind.includes("pending")) timed(el);
  addToLog(el);
  if (kind === "error") announce(text);
  return el;
}

/** What the user said, as a bubble. */
function userWords(text: string): HTMLDivElement {
  const bubble = el("div", undefined, "msg user");
  showWords(bubble, text);
  return bubble;
}

function showWorking(bubble: HTMLElement, text = "Working…"): void {
  const label = bubble.querySelector(".working-label");
  if (label) { label.textContent = text; return; }
  const rain = el("span", undefined, "matrix-rain");
  rain.setAttribute("aria-hidden", "true");
  for (const bits of ["0\n1\n1\n0", "1\n0\n0\n1", "0\n1\n0\n1"]) {
    const column = el("i");
    column.dataset.bits = bits;
    rain.append(column);
  }
  const row = el("span", undefined, "working");
  row.append(rain, el("span", text, "working-label"));
  bubble.replaceChildren(row);
}

function addToLog(node: Node): void {
  log.append(node);
  markDays(log);
  follow();
}

// A message's time, at its bottom right: "1:57 PM", as the device writes times.
function timed<T extends HTMLElement>(node: T, at = Date.now(), responseMs?: number, spoken?: string): T {
  node.dataset.at = String(at);
  const time = el("time", new Date(at).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }), "at");
  time.dateTime = new Date(at).toISOString();
  const footer = el("div", undefined, "message-meta");
  // English, also under Arabic words.
  footer.dir = "ltr";
  if (node.classList.contains("assistant")) replies.add(node, footer, spoken);
  if (responseMs !== undefined) footer.append(responseTime(responseMs));
  footer.append(time);
  node.append(footer);
  return node;
}

function responseTime(ms: number): HTMLElement {
  const duration = ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`;
  return el("span", `Answered in ${duration}`, "response-time");
}

const sameDay = (a: number, b: number) => new Date(a).toDateString() === new Date(b).toDateString();

// "Today", "24 October", or "15 November 2024" in another year.
function dayName(at: number): string {
  const day = new Date(at);
  const now = new Date();
  if (sameDay(at, now.getTime())) return "Today";
  const month = day.toLocaleDateString(undefined, { month: "long" });
  const year = day.getFullYear() === now.getFullYear() ? "" : ` ${day.getFullYear()}`;
  return `${day.getDate()} ${month}${year}`;
}

// Above the first message of `chat`, and above each of another day than the one before
// it, a line with its day.
function markDays(chat: HTMLElement): void {
  // Only the day lines that change are touched: a message added today adds none.
  for (const line of chat.querySelectorAll<HTMLElement>(":scope > .day")) {
    if (!(line.nextElementSibling instanceof HTMLElement) || line.nextElementSibling.dataset.at === undefined) line.remove();
  }
  let last: number | null = null;
  for (const node of chat.querySelectorAll<HTMLElement>(":scope > [data-at]")) {
    const at = Number(node.dataset.at);
    const day = last === null || !sameDay(last, at) ? dayName(at) : null;
    const line = node.previousElementSibling?.classList.contains("day") ? node.previousElementSibling : null;
    if (line && line.textContent !== day) line.remove();
    if (day !== null && line?.textContent !== day) node.before(el("div", day, "day"));
    last = at;
  }
}

// The log keeps its latest messages in sight - as a reply streams in, or when it gets
// shorter as the keyboard opens - while the user has left it at its end, so they can
// scroll back up while PR3 answers; sending a message goes back to the end. Where they
// left it is where their last scroll ended, not where it is once more has come in.
let atEnd = true;
let held = false;
log.addEventListener("scroll", () => {
  atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 8;
  markEnd();
});
// A wheel turned up leaves the end before the log has moved.
log.addEventListener(
  "wheel",
  (event) => {
    if (event.deltaY < 0) atEnd = false;
  },
  { passive: true },
);
// A finger on the log holds it still; let go at the end, it catches up. The touch ends on
// the element it began on, even when a streaming reply has since replaced it and the end
// no longer reaches the log.
log.addEventListener(
  "touchstart",
  ({ target }) => {
    held = true;
    const release = () => {
      held = false;
      follow();
    };
    target?.addEventListener("touchend", release, { once: true });
    target?.addEventListener("touchcancel", release, { once: true });
  },
  { passive: true },
);
new ResizeObserver(follow).observe(log);

function follow(): void {
  if (atEnd && !held) log.scrollTop = log.scrollHeight;
  markEnd();
}

function toEnd(): void {
  atEnd = true;
  log.scrollTop = log.scrollHeight;
  markEnd();
}

// Go to the end, above Send: shown while the chat on screen - the conversation, or a task
// opened in Tasks - is not at its end, and a tap jumps there at once.
const toEndButton = find("#to-end", HTMLButtonElement);
new ResizeObserver(() => {
  toEndButton.style.setProperty("--composer-height", form.offsetHeight + "px");
  markEnd();
}).observe(form);

function chatOnScreen(): HTMLElement | null {
  if (!log.hidden) return log;
  return document.querySelector<HTMLElement>("#tasks:not([hidden]) #task-detail:not([hidden]) .body");
}

function markEnd(): void {
  const chat = chatOnScreen();
  toEndButton.hidden = !chat || chat.scrollHeight - chat.scrollTop - chat.clientHeight < 8;
}

toEndButton.addEventListener("click", () => {
  const chat = chatOnScreen();
  if (chat === log) toEnd();
  else if (chat) chat.scrollTop = chat.scrollHeight;
  markEnd();
});

const toolText = (t: { name: string; arguments: string; output: string }) => `⚙ ${t.name} ${t.arguments} → ${t.output}`;

// A tool line shows its first three lines, fading out if there is more; tapping it shows
// the rest, and tapping it again folds it back.
const toolLines = new ResizeObserver((lines) => {
  for (const { target } of lines) {
    const line = target as HTMLElement;
    if (!line.classList.contains("folded")) continue;
    const long = line.scrollHeight > line.clientHeight + 1;
    line.classList.toggle("long", long);
    // Only a line with more to show is something to tap.
    if (long) {
      line.tabIndex = 0;
      line.setAttribute("role", "button");
      line.setAttribute("aria-expanded", "false");
    } else {
      line.removeAttribute("tabindex");
      line.removeAttribute("role");
      line.removeAttribute("aria-expanded");
    }
  }
});

// A canvas program's Fix button drafts the request; the user decides whether to send it.
document.addEventListener("pr3-canvas-fix", event => {
  const { title, error } = (event as CustomEvent<{ title: string; error: string }>).detail;
  setDraft(`Fix ${title}. It fails with: ${error}`);
  input.focus();
});

// A program a turn writes runs here first, and its card tells the host how it started:
// one that fails before it gets going is written again once (canvas_chat.rs). The card
// stays if the turn keeps that program, and gives way to the one written to fix it. A
// turn that failed, as when stopped, kept none, and takes its card away; after one that
// did not, the event with the program it kept may still be on its way.
function programTrials(place: (card: HTMLElement) => void) {
  let trying: { code: string; card: HTMLElement } | undefined;
  return {
    show(event: Extract<TurnEvent, { type: "program" }>): void {
      const answer = (error: string | null) => { invoke("program_checked", { check: event.check, error }).catch(() => {}); };
      const output = JSON.stringify({ version: 1, title: event.title, code: event.code });
      const card = renderToolVisual({ name: "create_canvas_app", output, success: true }, true, answer);
      if (!card) { answer(null); return; }
      trying?.card.remove();
      trying = { code: event.code, card };
      place(card);
    },
    /** For the program the turn keeps: `kept` if the card that tried it shows it
     * already; otherwise that card gives way to `row()`, returned as `placed`. */
    settle(event: Extract<TurnEvent, { type: "tool" }>, row: () => HTMLElement): { kept: boolean; placed?: HTMLElement } {
      const tried = event.name === "create_canvas_app" ? trying : undefined;
      if (!tried) return { kept: false };
      trying = undefined;
      if (event.success && parseCanvasApp(event.output)?.code === tried.code) return { kept: true };
      const placed = row();
      tried.card.replaceWith(placed);
      return { kept: false, placed };
    },
    end(failed: boolean): void {
      if (!failed) return;
      trying?.card.remove(); trying = undefined;
    },
  };
}

function turnTools(place: (card: HTMLElement) => void) {
  const trials = programTrials(place);
  const steps: HTMLElement[] = [];
  return {
    ...trials, steps,
    record(event: Extract<TurnEvent, { type: "tool" }>) {
      const settled = trials.settle(event, () => toolNode(event, currentTask, true));
      if (settled.kept || settled.placed) return;
      const row = toolNode(event, currentTask, true);
      if (row.dataset.researchStep) steps.push(row);
      place(row);
    },
  };
}

const memoryChoices = new Set<HTMLButtonElement>();
/** A fact the user told PR3, as the turn kept it (host `memory::Kept`). */
interface KeptMemory { id: number; text: string; pending?: boolean; replaced: { id: number; text: string } | null; overlaps: { id: number; text: string }[] }

/** A fact PR3 did not keep on its own, as it names something the user never said. */
function pendingMemoryNode(kept: KeptMemory): HTMLElement {
  const row = el("div", undefined, "msg tool memory-saved");
  row.dir = "auto";
  row.append(el("p", `Not saved yet: ${kept.text}`), el("p", "It mentions something you didn't say, so PR3 asks first.", "meta"));
  const settle = (done: string) => { row.replaceChildren(el("p", done, "meta")); announce(done); };
  const keep = makeButton("Keep", async () => {
    keep.disabled = dismiss.disabled = true;
    try {
      const review = await invoke<MemoryConfirmation>("confirm_memory", { id: kept.id });
      settle(review.confirmed ? `Saved to memory: ${kept.text}` : "It may update an older memory; choose in Settings → Memory.");
    } catch (err) {
      keep.disabled = dismiss.disabled = false;
      row.append(el("p", String(err), "error-text"));
    }
  }, "secondary small");
  const dismiss = makeButton("Dismiss", async () => {
    keep.disabled = dismiss.disabled = true;
    try {
      // Only while it waits: a row reopened from history may name a fact since kept.
      await invoke("forget_memory", { id: kept.id, proposedOnly: true });
      settle("Not saved.");
    } catch (err) {
      keep.disabled = dismiss.disabled = false;
      row.append(el("p", String(err), "error-text"));
    }
  }, "secondary small");
  row.append(keep, dismiss);
  return row;
}

/** What PR3 saved from the user's words, with Undo and a way to edit it in Settings. */
function keptMemoryNode(kept: KeptMemory): HTMLElement {
  if (kept.pending === true) return pendingMemoryNode(kept);
  const row = el("div", undefined, "msg tool memory-saved");
  row.dir = "auto";
  const replaced = kept.replaced && Number.isSafeInteger(kept.replaced.id) && typeof kept.replaced.text === "string" ? kept.replaced : null;
  const overlaps = Array.isArray(kept.overlaps) ? kept.overlaps.length : 0;
  row.append(el("p", `Saved to memory: ${kept.text}`));
  if (replaced) row.append(el("p", `It replaces: ${replaced.text}`, "meta"));
  if (overlaps) row.append(el("p", `It may overlap ${overlaps === 1 ? "an older memory" : `${overlaps} older memories`}; Settings → Memory shows which.`, "meta"));
  const undo = makeButton("Undo", async () => {
    undo.disabled = true;
    try {
      // Replacing kept the old wording as an earlier version; Undo restores it as a
      // correction. Forgetting it would erase that earlier version too.
      if (replaced) await invoke<number>("correct_memory", { id: kept.id, text: replaced.text });
      else await invoke("forget_memory", { id: kept.id });
      const done = replaced ? `Memory restored: ${replaced.text}` : "Removed from memory.";
      row.replaceChildren(el("p", done, "meta"));
      announce(done);
    } catch (err) {
      undo.disabled = false;
      row.append(el("p", String(err), "error-text"));
    }
  }, "secondary small");
  const edit = makeButton("Edit", () => { showSettings(true); openTab("memory"); }, "secondary small");
  row.append(undo, edit);
  return row;
}

function toolNode(t: { name: string; arguments: string; output: string; success: boolean }, taskId: number | null = currentTask, live = false): HTMLElement {
  let play = false;
  if (live && t.success && t.name === "simulate_particles") {
    try { play = JSON.parse(t.arguments)?.play === true; } catch { /* Invalid arguments leave playback manual. */ }
  }
  // A program runs when the turn that asked for it shows it, not when history does.
  if (live && t.success && t.name === "create_canvas_app") play = true;
  const visual = renderToolVisual(t, play);
  if (visual) return visual;
  // What came of its check stands under the answer, as PR3's own record.
  if (t.name === "ability") return el("div", abilityUse(t.arguments), "msg tool");
  const step = projectStep(t);
  if (step) {
    const details = el("details", undefined, `msg tool${t.success ? "" : " failed"}`);
    details.append(el("summary", step), el("pre", t.output));
    return details;
  }
  if (t.name === "search_documents" || t.name === "answer_documents") {
    // Citation retries belong to the model. The final answer already shows
    // the verified source, or says when no evidence could be found.
    const row = el("div", "", "msg tool");
    row.hidden = t.success || t.name === "answer_documents";
    if (!row.hidden) row.textContent = "Couldn’t search the selected files.";
    return row;
  }
  if (t.name === "recall" && t.success) {
    const details = el("details", undefined, "msg tool");
    details.append(el("summary", "Checked conversation and memory"), el("pre", t.output));
    return details;
  }
  const researchSteps: Record<string, string> = {
    research_sources: "Checked available research sources.",
    read_research_source: "Read a source.",
    answer_research: "Validated source quotations.",
  };
  const researchStep = researchSteps[t.name];
  if (researchStep) {
    // The checker's message is for the model, which repairs its step; traces keep it.
    const failed = {
      research_sources: "Couldn't complete the source search.",
      read_research_source: "Couldn't read this source.",
      answer_research: "Couldn't verify the answer against the sources.",
    };
    let text = t.success ? researchStep : failed[t.name as keyof typeof failed];
    if (t.name === "research_sources" && t.success) {
      try {
        const result = JSON.parse(t.output);
        if (result.scope?.search_state === "failed") text += " Web search is incomplete.";
      } catch { /* The validated final report shows coverage separately. */ }
    }
    const row = el("div", text, `msg tool${t.success ? "" : " failed"}`);
    if (t.success && text === researchStep) row.dataset.researchStep = "complete";
    return row;
  }
  if (t.name === "remember" && t.success) {
    try {
      const kept = (JSON.parse(t.arguments) as { kept?: KeptMemory }).kept;
      if (kept && Number.isSafeInteger(kept.id) && kept.id > 0 && typeof kept.text === "string") return keptMemoryNode(kept);
    } catch { /* A proposal or an older record stays readable as plain tool text. */ }
  }
  if (t.name === "review_memory" && t.success) {
    try {
      const review: { fact: string; candidates: { id: number; text: string }[]; notice?: string } = JSON.parse(t.arguments);
      if (typeof review.fact !== "string" || !Array.isArray(review.candidates)) throw new Error("Invalid review");
      const card = el("div", undefined, "msg memory-review");
      card.dir = "auto";
      card.append(el("h3", "Update an existing memory?"), el("p", `New fact: ${review.fact}`));
      if (typeof review.notice === "string") card.append(el("p", review.notice, "meta"));
      const choice = (label: string, command: string) => {
        const b = makeButton(label, async () => {
          if (answering) return;
          try {
            if (taskId !== null) {
              const task = await invoke<TaskView>("open_task", { id: taskId });
              if (answering) return;
              if (task.finished || task.page === "done") {
                const next = await invoke<FollowingUp>("follow_up_task", { id: taskId });
                followingUp(taskId, next);
              } else {
                const next = await invoke<Continued>("continue_task", { id: taskId });
                backTo(taskId, next);
              }
            }
            await send(command);
          } catch (err) { card.append(el("p", String(err), "error-text")); }
        }, "secondary small");
        b.disabled = answering;
        memoryChoices.add(b);
        return b;
      };
      for (const old of review.candidates) {
        if (!Number.isSafeInteger(old.id) || old.id <= 0 || typeof old.text !== "string") continue;
        const row = el("div", undefined, "memory-candidate");
        row.append(el("p", `#${old.id}: ${old.text}`), choice(`Replace #${old.id}`, `Correct memory #${old.id}: ${review.fact}`));
        card.append(row);
      }
      card.append(choice("Save separately", `Save separate memory: ${review.fact}`));
      return card;
    } catch { /* Older/malformed records stay readable as plain tool text. */ }
  }
  const line = el("div", toolText(t), `msg tool folded${t.success ? "" : " failed"}`);
  const toggle = () => {
    if (!line.classList.contains("long")) return;
    const folded = line.classList.toggle("folded");
    line.setAttribute("aria-expanded", String(!folded));
  };
  line.addEventListener("click", toggle);
  line.addEventListener("keydown", (event) => {
    if (event.key !== "Enter" && event.key !== " ") return;
    event.preventDefault();
    toggle();
  });
  toolLines.observe(line);
  return line;
}

// No consequential connector is installed. Old cards cannot grant new authority.
function showApproval(_request: ApprovalRequest, before: Node, _sources: string[] = []): void {
  const notice = "This action connector has been removed. Nothing was executed.";
  log.insertBefore(el("div", notice, "msg error"), before);
  announce(notice);
}

let answering = false;
let storageLocked = true;

function setBusy(busy: boolean): void {
  answering = busy;
  for (const b of memoryChoices) {
    if (!b.isConnected) memoryChoices.delete(b);
    else b.disabled = busy;
  }
  button.disabled = busy || workbooks.busy || storageLocked || searchFolder?.preparing === true || attaching || voiceCall !== null || endingVoiceCall || note !== null;
  attachButton.disabled = button.disabled || !!searchFolder || abilitySelect.value !== "";
  button.hidden = busy || attaching;
  stopButton.hidden = !busy && !attaching;
  stopButton.disabled = (busy && activeStop?.requested === true) || importController?.signal.aborted === true;
  stopButton.textContent = stopButton.disabled ? "Stopping…" : "Stop";
  talk.disabled = busy || searchFolder?.preparing === true || workbooks.busy || storageLocked || attaching || voiceCall !== null || endingVoiceCall;
  input.disabled = storageLocked;
  input.readOnly = note !== null;
  languageSelect.disabled = busy || note !== null;
  renderLanguageSwitch();
  newThread.disabled = busy || storageLocked || attaching || voiceCall !== null || endingVoiceCall || note !== null;
  input.placeholder = storageLocked ? "Unlock storage in Settings" : voiceCall ? "In a call with PR3…" : busy || workbooks.busy ? "PR3 is answering…" : workbooks.pending ? "Ask about this workbook…" : searchFolder ? "Ask about this folder…" : "Ask PR3…";
  // A hands-free session keeps its initial sources until hang-up.
  for (const chip of document.querySelectorAll<HTMLButtonElement>("#attachments .file-chip")) {
    chip.disabled = voiceCall !== null || endingVoiceCall;
  }
  const sourcesLocked = busy || storageLocked || note !== null || voiceCall !== null || endingVoiceCall;
  const filesPending = !!searchFolder || attaching || attachments.size > 0 || photoFiles.pending || workbooks.pending;
  // An ability brings its own tools and limits, so it goes with none of the others.
  const withAbility = abilitySelect.value !== "";
  find("#research-online", HTMLInputElement).disabled = sourcesLocked || filesPending || withAbility;
  find("#research-websites", HTMLInputElement).disabled = sourcesLocked;
  deepWork.disabled = sourcesLocked || !!searchFolder || withAbility;
  abilitySelect.disabled = sourcesLocked || filesPending;
  folderButton.disabled = sourcesLocked || choosingFolder;
  if (note) input.placeholder = note.releasing ? "Transcribing…" : "Listening… Release to send";
  renderCallButton();
}

async function stopTask(id: number, status: HTMLElement = show("assistant", "Requesting stop…"), active = () => true, retry = () => {}): Promise<void> {
  stopButton.disabled = true;
  stopButton.textContent = "Stopping…";
  const tell = (text: string) => { say(status, text); announce(text); };
  try {
    await invoke("stop_task", { id });
    tell(answering
      ? "Stop requested. Waiting for any in-flight operation to report its result."
      : "Stop request processed. Review the recorded result.");
  } catch (err) {
    if (active()) {
      retry();
      stopButton.disabled = false;
      stopButton.textContent = "Stop";
    }
    tell(String(err));
  }
}
let activeStop: ReturnType<typeof turnStop> | null = null;
function beginStop(): ReturnType<typeof turnStop> {
  let status: HTMLElement;
  const control = turnStop(() => {
    stopButton.disabled = true;
    stopButton.textContent = "Stopping…";
    status = show("assistant", "Stop requested. Waiting for the task to start.");
    announce(status.textContent ?? "");
  }, id => { void stopTask(id, status, () => control.active && activeStop === control, () => control.failed()); });
  activeStop = control;
  return control;
}
stopButton.addEventListener("click", () => {
  if (!importController) return activeStop?.request();
  importController.abort();
  setBusy(answering);
});

async function retryTask(id: number, status: HTMLElement): Promise<void> {
  if (answering) return;
  try {
    const task = await invoke<TaskView>("open_task", { id });
    if (answering) return;
    if (!task.retryable) throw new Error("Review the recorded results and continue with a new message.");
    if (searchFolder && id !== currentTask) throw new Error("Remove the folder before retrying another thread.");
    const last = [...task.chat].reverse().find((entry) => entry.type === "user");
    if (last?.type === "user") await send(last.text, id);
  } catch (err) { say(status, String(err)); }
}

async function send(text: string, retryId?: number, documentIds?: number[], accepted?: () => void, spoken = false): Promise<void> {
  // In a call, PR3 answers out loud; typing waits until it ends.
  if (answering || storageLocked || attaching || searchFolder?.preparing || voiceCall || endingVoiceCall || note) return;
  // An offer to start a new task is for the message before this one.
  for (const offer of log.querySelectorAll(".msg.offer")) offer.remove();
  // What the turn changes is shown anew after it.
  dropChanges();
  // "New topic", "new task" or "new job", typed or said, sets the conversation's task
  // aside instead.
  if (!documentIds?.length && /^\s*new (thread|topic|task|job)[\s.!]*$/i.test(text)) {
    startNewTopic();
    return;
  }
  // Own the turn and snapshot the source permissions before the first IPC.
  // Otherwise a second Send can clear the next draft or toggle web access
  // while the host is deciding whether this is a local task command.
  const localControls = chatControls(spoken, documentIds);
  const cancellation = beginStop();
  setBusy(true);
  if (!searchFolder && retryId === undefined && !documentIds?.length) {
    let handled = true;
    try {
      handled = await answerTaskWords(text);
      if (handled) return;
    } finally {
      if (handled) {
        cancellation.finish();
        // Continuing a task can hand control to askAgain and its own Stop.
        if (activeStop === cancellation) setBusy(false);
      }
    }
  }
  // The answer shows in the conversation, so a message sent from Tasks goes back to it.
  if (!tasksSection.hidden) showTasks(false);
  toEnd();
  const said = show("user", text);
  const bubble = show("assistant pending", "");
  // Deep work counts its steps and its time while nothing of the answer shows.
  const began = performance.now();
  const stepHeard = stepAnnouncer(announce);
  let deepAt: DeepStep | null = null;
  const showDeep = () => { if (!answered && !streamed) showWorking(bubble, deepLine(deepAt, performance.now() - began)); };
  let ticking: number | undefined;
  showWorking(bubble);
  let streamed = "";
  // Tokens can come faster than frames: the streamed text is drawn at most once a frame,
  // and anything else put in the bubble cancels a drawing still to come.
  let frame = 0;
  const drawStreamed = () => {
    frame = 0;
    bubble.replaceChildren(markdown(streamed));
    follow();
  };
  const cancelDraw = () => {
    if (frame) cancelAnimationFrame(frame);
    frame = 0;
  };
  // Whether to offer a new task, and whether the answer is in to put the offer under.
  let offer = false;
  let answered = false;
  let result: Extract<TurnEvent, { type: "result" }> | undefined;
  let resultShown = false;
  let replyToSpeak: string | undefined;
  let failed = false;
  const showResult = () => {
    // IPC events may arrive after the command's promise resolves.
    if (!answered || !result || resultShown) return;
    resultShown = true;
    if (bubble.isConnected) addReplyResult(bubble, result, text);
    else if (failed && showRecordedResult(text, result.text)) addToLog(resultNode(result.text));
    if (replyToSpeak) {
      const line = showRecordedResult(text, result.text) ? `${replyToSpeak}\nRecorded result: ${result.text}.` : replyToSpeak;
      speak(line);
    }
    follow();
  };

  const trials = turnTools(card => { if (bubble.isConnected) log.insertBefore(card, bubble); else addToLog(card); });
  const onEvent = new Channel<TurnEvent>();
  onEvent.onmessage = (event) => {
    if (event.type === "started") {
      cancellation.started(event.task);
      accepted?.();
    } else if (event.type === "result") {
      result = event;
      showResult();
    } else if (event.type === "task_opened") {
      currentTask = event.id;
      clearConversation(said);
      // A "Following up" line stays above the follow-up, as the way back to its parent.
      log.querySelector("button.fold.following")?.classList.remove("following");
    } else if (event.type === "progress" && !answered) {
      cancelDraw();
      showWorking(bubble, event.text);
    } else if (event.type === "step") {
      if (answered) return;
      deepAt = event;
      ticking ??= window.setInterval(showDeep, 1000);
      stepHeard(event);
      showDeep();
    } else if (event.type === "token" && !answered) {
      streamed += event.text;
      frame ||= requestAnimationFrame(drawStreamed);
    } else if (event.type === "program") {
      trials.show(event);
    } else if (event.type === "tool") {
      trials.record(event);
      if (!answered) {
        cancelDraw();
        streamed = "";
        showWorking(bubble);
      }
    } else if (event.type === "approval" && !answered) {
      cancelDraw();
      showApproval(event.request, bubble, event.sources);
    } else if (event.type === "new_task") {
      if (answered) offerNewTask(said);
      else offer = true;
    }
    follow();
  };

  try {
    const utcOffsetMinutes = -new Date().getTimezoneOffset();
    const actions = retryId === undefined
      ? await invoke<Action[]>("send_message", { text, utcOffsetMinutes, onEvent, researchControls: localControls, speechLanguage: spoken ? base(listeningLanguage() ?? navigator.language) : null })
      : await invoke<Action[]>("retry_task", { id: retryId, utcOffsetMinutes, onEvent, researchControls: localControls });
    bubble.classList.remove("pending");
    cancelDraw();
    // What the user told PR3 may have withdrawn this task's findings.
    refreshKeptFindings();
    for (const action of actions) {
      // The final reply is canonical; it replaces whatever was streamed.
      if (action.type === "reply") {
        // Only PR3's own result line is read out as one, after the reply.
        replyToSpeak = withoutResultLines(presentReply(bubble, text, action.content, trials.steps));
        keptFindings(bubble, action.content, currentTask);
        timed(bubble, Date.now(), undefined, replyToSpeak);
        follow();
      } else if (action.type === "failed") {
        failed = true;
        bubble.remove();
        addToLog(failureMessage(action));
        announce(action.reason);
      }
    }
  } catch (err) {
    failed = true;
    bubble.remove();
    show("error", String(err));
  } finally {
    cancelDraw();
    window.clearInterval(ticking);
    trials.end(failed);
    if (bubble.querySelector(".working")) bubble.remove();
    cancellation.finish();
    setBusy(false);
    answered = true;
    showResult();
    if (offer) offerNewTask(said);
    // The turn may have proposed a memory.
    if (showing("memory")) renderMemory();
    refreshTaskAfterTurn();
  }
}

// The message `said` seemed to start something new (docs Sec. 4.8). It was answered in
// the conversation's task; Start new task moves it and its answer into a task of their
// own, so that task keeps only its own words, and the conversation goes on in the new one.
function offerNewTask(said: Element): void {
  const card = el("div", undefined, "msg assistant offer");
  const choices = el("div", undefined, "choices");
  const start = makeButton(
    "Start new thread",
    async () => {
      start.disabled = keep.disabled = true;
      try {
        const opened = await invoke<Opened>("start_new_task");
        currentTask = opened.id;
        card.remove();
        removeSearchFolder();
        clearConversation(said);
      } catch (err) {
        card.replaceChildren(el("span", String(err)));
      }
    },
    "small",
  );
  const keep = makeButton("Keep here", () => card.remove(), "secondary small");
  choices.append(start, keep);
  const offer = "Start a separate thread for this question?";
  card.append(el("span", offer), choices);
  addToLog(card);
  announce(offer);
}

// "What is still open?", "carry on with the email to Alex": words about the task list
// are answered from it. Whether they are is the host's call; when they name no task
// they go to the model like any other message.
async function answerTaskWords(text: string): Promise<boolean> {
  const start = performance.now();
  let answer: Answer | null;
  try {
    const context = !tasksSection.hidden && !taskDetail.hidden ? Number(taskDetail.dataset.task) : null;
    answer = await invoke<Answer | null>("task_words", { text, context });
  } catch (err) {
    show("user", text);
    show("error", String(err));
    return true;
  }
  if (!answer) return false;
  const responseMs = performance.now() - start;
  if (!tasksSection.hidden) showTasks(false);
  const said = timed(userWords(text));
  const titles = (cards: TaskCard[]) => cards.map((c) => c.title).join("; ");
  switch (answer.type) {
    case "finished": {
      finishedTask(answer.card);
      const line = `Finished “${answer.card.title}”. Closing the task did not send anything.`;
      addToLog(said);
      addToLog(taskAnswer(line, [answer.card], openTasks, responseMs));
      speak(line);
      break;
    }
    case "choose_finish": {
      addToLog(said);
      const reply = taskAnswer("Which task should be finished?", answer.cards, (id) => finishTask(id, reply), responseMs);
      addToLog(reply);
      speak(`Which task should be finished: ${titles(answer.cards)}?`);
      break;
    }
    case "open": {
      const n = answer.cards.length;
      const line = n ? `${n === 1 ? "One task is" : `${n} tasks are`} still open:` : "Nothing is still open.";
      addToLog(said);
      addToLog(taskAnswer(line, answer.cards, openTasks, responseMs));
      speak(n ? `${line} ${titles(answer.cards)}.` : line);
      break;
    }
    case "status": {
      const card = answer.card;
      addToLog(said);
      addToLog(taskAnswer(card.line, [card], openTasks, responseMs));
      speak(`${card.title}: ${card.line}.`);
      break;
    }
    case "choose": {
      addToLog(said);
      const reply = taskAnswer("Which one?", answer.cards, (id) => continueTask(id, reply), responseMs);
      addToLog(reply);
      speak(`Which one: ${titles(answer.cards)}?`);
      break;
    }
    case "export": {
      const line = `Exporting “${answer.card.title}”.`;
      const reply = timed(el("div", line, "msg assistant"), Date.now(), responseMs);
      addToLog(said);
      addToLog(reply);
      speak(line);
      exportTask(answer.card.id, reply);
      break;
    }
    case "continued": {
      const line = `Back to “${answer.task.title}”.`;
      backTo(answer.task.id, answer, [said, timed(el("div", line, "msg assistant"), Date.now(), responseMs)]);
      speak(line);
      break;
    }
    case "following_up": {
      const line = `Your next message follows up “${answer.parent.title}”.`;
      followingUp(answer.parent.id, answer, [said, timed(el("div", line, "msg assistant"), Date.now(), responseMs)]);
      speak(line);
      break;
    }
  }
  return true;
}

// A reply listing tasks: each card is a button that `pick`s it.
function taskAnswer(line: string, cards: TaskCard[], pick: (id: number) => void, responseMs?: number): HTMLDivElement {
  const reply = el("div", undefined, "msg assistant task-answer");
  reply.append(el("span", line));
  for (const card of cards) {
    const b = makeButton("", () => pick(card.id), "task-card");
    b.append(el("span", card.title, "title"), el("span", `${card.line} · ${ago(card.updated_at)}`, "line"));
    reply.append(b);
  }
  return timed(reply, Date.now(), responseMs);
}

// Automatic replies and speaker taps share the call's voice and language.
// Without the call model, keep the device's multilingual speech support.
const voiceOut = speechQueue(() => invoke("stop_speaking"));
const hasCallVoice = () => !!(callStatus?.available && callStatus.installed);
const replies = messageActions(async (text, signal) => {
  if (voiceCall || endingVoiceCall || note) throw Error("Finish speaking first.");
  if (hasCallVoice()) return readAloud(text, callChoice(), signal);
  if (!speech.speak) {
    if (callStatus?.available) return openCallSettings();
    return localSpeech(text, signal);
  }
  const runs = byLanguage(sentencesOf(text), speakingLanguages(), listeningLanguage());
  signal.addEventListener("abort", voiceOut.stop, { once: true });
  let failure: unknown;
  runs.forEach((run, i) => {
    voiceOut.say(
      () => invoke("speak", { text: run.text, queue: i > 0, language: run.language }),
      (err) => { failure = err; },
    );
  });
  await voiceOut.sent();
  // The system voice acknowledges a command when queued, before playback ends.
  while (!signal.aborted && await invoke<boolean>("is_speaking")) {
    await new Promise(resolve => setTimeout(resolve, 150));
  }
  if (failure) throw failure;
});

function speak(text: string): void {
  announce(text);
  if (!speakReplies || (!speech.speak && !hasCallVoice()) || voiceCall || endingVoiceCall || note) return;
  void replies.automatic(text).catch(err => show("error", String(err)));
}

// A confirmation card that was waiting when the app closed is shown again: the trusted
// side takes it as a new request, and the task ends with what came of it.
async function askAgain(id: number): Promise<void> {
  const bubble = show("assistant pending", "");
  showWorking(bubble);
  let result: Extract<TurnEvent, { type: "result" }> | undefined;
  let answerShown = false;
  let resultShown = false;
  const showResult = () => {
    if (answerShown && result && !resultShown) {
      if (bubble.isConnected) addReplyResult(bubble, result);
      else if (showRecordedResult("", result.text)) addToLog(resultNode(result.text));
      resultShown = true;
    }
  };
  const cancellation = beginStop();
  const onEvent = new Channel<TurnEvent>();
  onEvent.onmessage = (event) => {
    if (event.type === "started") cancellation.started(event.task);
    else if (event.type === "approval" && !answerShown) showApproval(event.request, bubble, event.sources);
    else if (event.type === "tool") {
      if (bubble.isConnected) log.insertBefore(toolNode(event, currentTask, true), bubble);
      else addToLog(toolNode(event, currentTask, true));
    }
    else if (event.type === "result") {
      result = event;
      showResult();
    }
    follow();
  };
  setBusy(true);
  try {
    const reply = await invoke<string>("ask_again", { id, onEvent });
    bubble.classList.remove("pending");
    bubble.textContent = reply;
    timed(bubble);
    answerShown = true;
    showResult();
    speak(reply);
  } catch (err) {
    bubble.remove();
    show("error", String(err));
  } finally {
    cancellation.finish();
    setBusy(false);
    answerShown = true;
    showResult();
    refreshTaskAfterTurn();
  }
}

function chatControls(spoken: boolean, documents?: number[]) {
  if (searchFolder) return { web: false, websites: "", document_ids: [], spoken, folder_key: searchFolder.key };
  // Voice stays as usual while an ability is chosen.
  if (!spoken && !documents?.length && abilitySelect.value) {
    return { web: false, websites: "", document_ids: [], spoken, ability: abilitySelect.value, ...(needsFolder() && folder && { project: folder.id }) };
  }
  const web = !documents?.length && !photoFiles.pending && !workbooks.pending && researchOnline.checked;
  const deep = !spoken && !deepWork.hidden && deepWork.getAttribute("aria-pressed") === "true";
  return { web, websites: web ? researchWebsites.value.trim() : "", document_ids: documents ?? [], spoken, ...(deep && { deep }) };
}

// Deep work: more steps, a longer memory of the task and thinking before each step, for
// typed messages, until it is switched off. Only for a model measured with it.
function setDeepWork(on: boolean): void {
  deepWork.setAttribute("aria-pressed", String(on));
  deepWork.title = on
    ? "Deep work: on. An answer can take many steps and several minutes; Stop ends it. Research, documents and voice stay as usual."
    : "Deep work: off. Turn on for hard tasks that may take several minutes.";
}
deepWork.addEventListener("click", () => setDeepWork(deepWork.getAttribute("aria-pressed") !== "true"));
async function offerDeepWork(): Promise<void> {
  deepWork.hidden = !(await invoke<boolean>("deep_work_offered").catch(() => false));
  renderAbilityPicker();
}

// Abilities (docs RFC-004): one kind of work the user added, chosen for a chat's typed
// messages. Never chosen by PR3 itself.
let abilities: AbilityView[] = [];
/** The chat's choice. It outlives a time when it is not available, such as a loading model. */
let chatAbility = "";
function setAbility(id: string): void {
  chatAbility = id;
  // One that is gone, or that this model cannot run, shows none chosen.
  const option = [...abilitySelect.options].find((o) => o.value === id && !o.disabled);
  abilitySelect.value = option ? id : "";
  const name = abilitySelect.value ? option?.textContent ?? "" : "";
  find("#ability-name", HTMLElement).textContent = name;
  abilityPicker.classList.toggle("on", name !== "");
  abilityPicker.title = name
    ? `Ability: ${name}. Your typed messages in this chat use it, without Web, files or deep work. Voice stays as usual.`
    : "Ability: none";
  if (name) {
    researchOnline.checked = false;
    setDeepWork(false);
  }
  void renderResearchScope();
  renderFolder();
  setBusy(answering);
}
function renderAbilityPicker(): void {
  const options = abilityOptions(abilities, !deepWork.hidden).map((o) => {
    const option = el("option", o.text);
    option.value = o.id;
    option.disabled = o.disabled;
    return option;
  });
  const none = el("option", "No ability");
  none.value = "";
  abilitySelect.replaceChildren(none, ...options);
  abilityPicker.hidden = options.length === 0;
  setAbility(chatAbility);
}
abilitySelect.addEventListener("change", () => setAbility(abilitySelect.value));

// The folder the chat's ability works on (project.rs), and what PR3 changed in its copy.
let folder: ProjectView | null = null;
let choosingFolder = false;
let folderVersion = 0;
const needsFolder = (): boolean => usesFolder(abilities.find((a) => a.id === abilitySelect.value));
function renderFolder(): void {
  folderButton.hidden = !needsFolder();
  find("#project-name", HTMLElement).textContent = choosingFolder ? "Copying…" : folder?.name ?? "Choose folder";
  folderButton.classList.toggle("on", folder !== null);
  folderButton.title = folder
    ? `PR3 works on its own copy of ${folder.path}. Click to choose another folder.`
    : "Choose the folder PR3 may work on. It works on its own copy, and you review the changes.";
  folderButton.setAttribute("aria-label", folder ? `Project folder: ${folder.name}. Choose another` : "Choose the project folder");
}
/** The chat's folder; for a chat that is about to start, the one picked for it, or the
    one of the chat it follows up. */
async function refreshFolder(): Promise<void> {
  const version = ++folderVersion, chat = currentTask;
  const of = (task: number | null) => invoke<ProjectView | null>("chat_project", { task }).catch(() => null);
  let found = await of(chat);
  if (!found && chat === null) {
    const parent = log.querySelector<HTMLElement>("button.fold.following")?.dataset.task;
    if (parent) found = await of(Number(parent));
  }
  if (version !== folderVersion || chat !== currentTask) return;
  folder = found;
  renderFolder();
  await renderChanges();
}
async function chooseFolder(): Promise<void> {
  if (choosingFolder || answering) return;
  if (folder?.changed && !await confirmItemRemoval("Choose another folder?", `The changes in PR3’s copy of ${folder.name} that you have not applied are deleted. Your folder stays as it is.`, "Choose another")) return;
  choosingFolder = true;
  renderFolder();
  setBusy(answering);
  try {
    const chosen = await invoke<ProjectView | null>("choose_project", { task: currentTask });
    if (chosen) announce(`PR3 works on its own copy of ${chosen.name}.`);
  } catch (err) {
    show("error", String(err));
  } finally {
    choosingFolder = false;
    setBusy(answering);
    await refreshFolder();
    input.focus();
  }
}
folderButton.addEventListener("click", () => { void chooseFolder(); });

function dropChanges(): void {
  for (const card of log.querySelectorAll(".project-changes")) card.remove();
}
/** One card at the end of the chat: what PR3 changed, and what becomes of it. */
async function renderChanges(problem?: string): Promise<void> {
  const shown = folder, version = folderVersion;
  if (!shown || answering || (!shown.changed && !shown.can_undo && !problem)) { dropChanges(); return; }
  let changes: Change[] = [];
  try {
    if (shown.changed) changes = await invoke<Change[]>("project_changes", { id: shown.id });
  } catch (err) { problem ??= String(err); }
  if (version !== folderVersion || answering) return;
  dropChanges();
  const card = el("section", undefined, "msg project-changes");
  const title = el("h3", `Changes to ${shown.name}`);
  title.id = "project-changes-title";
  card.setAttribute("aria-labelledby", title.id);
  card.append(title, el("p", projectState(shown), "meta"));
  const warning = testWarning(changes);
  if (warning) card.append(el("p", warning, "project-warning"));
  for (const change of changes) card.append(changeNode(change));
  if (changes.length && shown.left_out.length) {
    const rest = el("details", undefined, "project-left-out");
    const list = el("ul");
    for (const line of shown.left_out) list.append(el("li", visible(line)));
    rest.append(el("summary", `Not given to PR3 (${shown.left_out.length})`), list);
    card.append(rest);
  }
  if (problem) card.append(el("p", problem, "project-warning"));
  const choices = el("div", undefined, "choices");
  const act = async (command: "apply_project" | "undo_project" | "discard_project", said: string) => {
    if (answering) return;
    for (const b of choices.querySelectorAll("button")) b.disabled = true;
    let failed: string | undefined;
    try {
      const now = await invoke<ProjectView>(command, { id: shown.id });
      if (folder?.id === shown.id) folder = now;
      announce(said);
    } catch (err) { failed = String(err); }
    if (folder?.id === shown.id) await renderChanges(failed);
  };
  if (shown.changed) {
    choices.append(
      makeButton("Apply to my folder", () => { void act("apply_project", `Applied to ${shown.name}.`); }, "small"),
      makeButton("Discard", () => {
        void confirmItemRemoval("Discard the changes?", `PR3’s changes to ${shown.name} are deleted. Your folder stays as it is.`, "Discard")
          .then((sure) => { if (sure) void act("discard_project", "Discarded."); });
      }, "secondary small"),
    );
  } else if (shown.can_undo) {
    choices.append(makeButton("Undo", () => { void act("undo_project", `Taken out of ${shown.name} again.`); }, "secondary small"));
  }
  card.append(choices);
  addToLog(card);
}
function changeNode(change: Change): HTMLElement {
  const file = el("details", undefined, "project-change");
  const line = el("summary");
  line.append(el("span", changeKind(change), `kind ${change.kind}`), el("code", visible(change.path)), el("span", changeSize(change), "meta"));
  file.append(line);
  // Built when it is opened: a change can hold thousands of lines.
  file.addEventListener("toggle", () => {
    if (!file.open || file.childElementCount > 1) return;
    if (change.hunks === null) { file.append(el("p", "This file is not text, so its content is not shown.", "meta")); return; }
    const code = el("div", undefined, "project-diff");
    for (const [i, hunk] of change.hunks.entries()) {
      if (i > 0) code.append(el("div", "⋯", "gap"));
      for (const { mark, number, text } of diffRows(hunk)) {
        const row = el("div", undefined, mark);
        row.append(el("span", String(number), "number"), el("span", `${mark === "added" ? "+" : mark === "removed" ? "−" : " "} ${text}`));
        code.append(row);
      }
    }
    file.append(code);
    if (change.cut) file.append(el("p", "The rest of this change is too long to show. Read the file after applying, before you use it.", "meta"));
  });
  return file;
}

// Lists arrive out of order when changes follow each other; only the last one counts.
let abilityVersion = 0;
async function refreshAbilities(problem?: string): Promise<void> {
  const version = ++abilityVersion;
  const list = await invoke<AbilityView[]>("list_abilities").catch(() => []);
  if (version !== abilityVersion) return;
  const finished = list.filter((a) => abilities.some((b) => b.id === a.id && b.downloading && !a.downloading));
  abilities = list;
  for (const a of finished) {
    announce(a.usable && a.offered === null ? `${a.name} is ready.` : a.error ? `${a.name}: ${a.error}` : `${a.name} stopped downloading.`);
  }
  for (const button of tabs) if (button.dataset.tab === "abilities") button.hidden = list.length === 0;
  renderAbilityPicker();
  if (showing("abilities")) renderAbilities(problem);
}
window.__TAURI__.event.listen("ability-changed", () => { void refreshAbilities(); });

function renderAbilities(problem?: string): void {
  const pane = panes.abilities;
  // Progress draws this several times a second: the focus stays on the same card.
  const focused = document.activeElement instanceof HTMLElement && pane.contains(document.activeElement)
    ? document.activeElement.closest<HTMLElement>("[data-ability]")?.dataset.ability : undefined;
  pane.replaceChildren(
    el("h2", "Abilities"),
    el("p", "Each adds one kind of work to PR3. PR3’s own chat, memory and models stay as they are, with or without one. An ability’s instructions are downloaded from PR3’s own project on GitHub, which sees your internet address and none of your chats or files.", "meta"),
  );
  if (problem) pane.append(el("p", problem, "error-text"));
  if (!abilities.length) pane.append(el("p", "This version of PR3 offers none yet.", "meta"));
  for (const a of abilities) pane.append(abilityCard(a));
  if (focused !== undefined) {
    const card = pane.querySelector<HTMLElement>(`[data-ability="${CSS.escape(focused)}"]`);
    (card?.querySelector("button") ?? settingsBack).focus();
  }
}

function abilityCard(a: AbilityView): HTMLElement {
  const card = el("section", undefined, "item ability-card");
  card.dataset.ability = a.id;
  const title = el("h3", a.name, "name");
  title.id = `ability-card-${a.id}`;
  card.setAttribute("aria-labelledby", title.id);
  card.append(title, el("p", a.about), el("p", abilityState(a), "meta"));
  if (a.permissions.length) {
    const list = el("ul", undefined, "ability-permissions");
    for (const name of a.permissions) {
      const row = el("li", permissionText(name));
      if (a.added.includes(name)) row.prepend(el("strong", "New: "));
      list.append(row);
    }
    card.append(el("p", "It may:", "meta"), list);
  } else {
    card.append(el("p", "It cannot read files or run programs.", "meta"));
  }
  if (a.downloading) {
    const bar = el("progress");
    bar.max = a.size;
    bar.value = a.bytes;
    bar.setAttribute("aria-label", `Downloading ${a.name}`);
    card.append(bar, el("p", abilityProgress(a), "meta"));
  }
  if (a.problem) card.append(el("p", a.problem, "error-text"));
  if (a.error) card.append(el("p", `Stopped: ${a.error}`, "error-text"));
  const choices = el("div", undefined, "choices");
  for (const { label, action } of abilityChoices(a)) {
    const run = async () => {
      if (action === "remove_ability") {
        const partial = a.installed === null && !a.damaged;
        const agreed = await confirmItemRemoval(
          partial ? "Discard the partial download?" : `Remove ${a.name}?`,
          partial ? `This deletes the unfinished download of ${a.name}.`
            : `This removes ${a.name} from this device. Your chats stay, and you can download it again.`,
          partial ? "Discard" : "Remove");
        if (!agreed) return;
      }
      try {
        await invoke(action, { id: a.id });
        if (action === "remove_ability") announce("Removed.");
        await refreshAbilities();
      } catch (err) {
        await refreshAbilities(String(err));
      }
    };
    choices.append(makeButton(label, () => void run(), action === "download_ability" ? "small" : "secondary small"));
  }
  if (choices.childElementCount) card.append(choices);
  return card;
}

async function sendFromComposer(text: string, spoken = false): Promise<void> {
  if (searchFolder) return send(text, undefined, undefined, undefined, spoken);
  const workbook = workbooks.consume(text);
  if (!spoken && workbook === "blocked") setDraft(text);
  if (workbook) return;
  if (!attachments.size) {
    const command = photoFiles.consume(text);
    if (!spoken && command === "blocked") setDraft(text);
    if (!command) await send(text, undefined, undefined, undefined, spoken);
    return;
  }
  if (photoCommand(text, false)) {
    attachStatus.textContent = "Remove the attached documents before converting photos.";
    if (!spoken) setDraft(text);
    return;
  }
  const ids = [...attachments.keys()];
  await send(text, undefined, ids, () => {
    for (const id of ids) attachments.delete(id);
    drawAttachments();
  }, spoken);
}

form.addEventListener("submit", (event) => {
  event.preventDefault();
  if (note) return;
  const text = input.value.trim();
  if (!text || button.disabled) return;
  if (text.toLowerCase() === "/dir") {
    setDraft("");
    void chooseSearchFolder();
    return;
  }
  // The draft waits until PR3 knows which folder it is about.
  if (needsFolder() && !folder) { void chooseFolder(); return; }
  setDraft("");
  messageSources.open = false;
  void sendFromComposer(text);
});

// Holding the microphone sends a single chat message on release. Calls
// use their own continuous audio session.
const talk = find("#talk", HTMLButtonElement);
const speakToggle = find("#voice-switch", HTMLButtonElement);
const voiceUnavailable = find("#voice-unavailable", HTMLParagraphElement);

// What talking can do here (speech.rs's SpeechStatus).
interface SpeechStatus {
  /** PR3 can listen here; otherwise `why_not` says why. */
  listen: boolean;
  why_not: string | null;
  /** Replies can be spoken. */
  speak: boolean;
  /** The language being recognized, which may be another region of the one picked. */
  locale: string | null;
  /** What the user picked; null follows the system. */
  chosen: string | null;
  /** PR3's speech pack hears it, not the device. */
  pack: boolean;
}

// What PR3 hears (speech.rs's Hearing).
type Hearing = { type: "partial"; text: string } | { type: "failed"; error: string };

let speech: SpeechStatus = { listen: false, why_not: null, speak: false, locale: null, chosen: null, pack: false };

type Hold = {
  source: number | string;
  recording: ReturnType<typeof voiceNote>;
  draft: string;
  workbook: boolean;
  releasing: boolean;
  limit: number;
};
let note: Hold | null = null;
let speakReplies = recall("pr3.speakReplies") === "on";

// Storage can be unavailable; a choice then lasts until the app closes.
function recall(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function remember(key: string, value: string): void {
  try {
    localStorage.setItem(key, value);
  } catch {}
}

async function setUpSpeech(): Promise<void> {
  renderVoiceStatus();
  try {
    // The language the user picked before, if any, else the system's.
    const picked = recall("pr3.voiceLanguage");
    speech = picked
      ? await invoke<SpeechStatus>("set_speech_language", { language: picked })
      : await invoke<SpeechStatus>("speech_status");
  } catch {
    return;
  }
  await refreshCalls();
  await setUpLanguages();
  renderVoiceStatus();
}

// Why PR3 cannot listen here, if it cannot.
function renderVoiceStatus(): void {
  const canSpeak = speech.speak || hasCallVoice();
  talk.hidden = !speech.listen && !speech.speak;
  speakToggle.disabled = !canSpeak;
  speakToggle.setAttribute("aria-pressed", String(canSpeak && speakReplies));
  speakToggle.title = !canSpeak ? "Spoken replies unavailable" : speakReplies ? "Disable voice" : "Enable voice";
  const listening = listeningLanguage();
  // The speech pack would help: the note under the default language says so.
  const pack = listening !== null && packCanHear(listening);
  voiceUnavailable.textContent = speech.listen || pack ? "" : speech.why_not || "PR3 cannot listen here.";
  voiceUnavailable.hidden = !voiceUnavailable.textContent;
}

speakToggle.addEventListener("click", () => {
  speakReplies = !speakReplies;
  renderVoiceStatus();
  remember("pr3.speakReplies", speakReplies ? "on" : "off");
  if (!speakReplies) replies.stopAutomatic();
});

// The user's languages (Settings, Language & Voice). One of them is the default: PR3
// listens in it and holds calls in it. It is picked here, with the switch beside the
// microphone or during a call. Each reply is said with a voice for the language it is
// written in.
const languageField = find("#voice-language", HTMLLabelElement);
const languageSelect = find("select", HTMLSelectElement, languageField);
const languagesSection = find("#voice-languages", HTMLElement);
const languageNote = find("#voice-language-note", HTMLParagraphElement);
const languageChoices = find("#voice-language-choices", HTMLDivElement);
const languageSwitch = find("#voice-language-switch", HTMLButtonElement);

// The languages this device hears and speaks (speech.rs's SpeechLanguages).
interface SpeechLanguages {
  /** What the user picked; null follows the system. */
  chosen: string | null;
  /** Recognized on the device now, as BCP 47 tags. */
  installed: string[];
  /** Recognized on the device after a download on first use (Android). */
  available: string[];
  /** The languages of the on-device voices. */
  voices: string[];
  /** Heard by PR3's speech pack, whose files for them are here. */
  pack: string[];
  /** The languages the chat models understand; empty when that is not known. */
  understood: string[];
  /** What the device calls them, where the web view may not know. */
  names: Record<string, string>;
}

let deviceLanguages: SpeechLanguages | null = null;
let myLanguages: string[] = parseLanguages(recall("pr3.voiceLanguages"));

const languageName = ((): ((tag: string) => string) => {
  try {
    const names = new Intl.DisplayNames([navigator.language], { type: "language" });
    return (tag) => nameOf(tag, (code) => names.of(code), deviceLanguages?.names ?? {});
  } catch {
    return (tag) => tag;
  }
})();

// The default language, which PR3 listens in now: the user's pick, else the system's as recognized.
function listeningLanguage(): string | null {
  return speech.chosen ?? speech.locale;
}

// Whether the chat models understand `tag`; so it is taken when that is not known.
function isUnderstood(tag: string): boolean {
  const understood = deviceLanguages?.understood ?? [];
  return understood.length === 0 || hasLanguage(understood, tag);
}

// Which of `tag` this device hears and speaks, and whether only PR3's speech pack hears
// it. A list the device cannot give (Android before 13, or voices before its engine is
// up) counts the language in use.
function supportOf(tag: string): { hears: boolean; speaks: boolean; device: boolean; pack: boolean } {
  const inUse = speech.locale ? [speech.locale] : [];
  const heard = [...(deviceLanguages?.installed ?? []), ...(deviceLanguages?.available ?? [])];
  const voices = deviceLanguages?.voices ?? [];
  const device = hasLanguage(heard.length ? heard : speech.listen && !speech.pack ? inUse : [], tag);
  const pack = !device && hasLanguage(deviceLanguages?.pack ?? [], tag);
  return {
    hears: device || pack,
    device,
    speaks: hasLanguage(voices.length ? voices : speech.speak ? inUse : [], tag),
    pack,
  };
}

// Whether PR3's speech pack would hear `tag` here, were its files for it downloaded.
function packCanHear(tag: string): boolean {
  return !!packStatus?.offered && hasLanguage(packStatus.languages, tag) && !supportOf(tag).hears;
}

// The same for calls, which hear some languages with the pack even where the device does.
function callsLackPack(tag: string): boolean {
  return !!packStatus?.offered && hasLanguage(packStatus.calls, tag) && !hasLanguage(packStatus.hears, tag);
}

// Whether all that Settings downloads for `tag` is here.
function isReady(tag: string): boolean {
  return packStatus !== null && !packCanHear(tag) && !callsLackPack(tag);
}

// The user's languages that PR3 can listen in here, in their order.
function hearingLanguages(): string[] {
  return myLanguages.filter((tag) => supportOf(tag).hears);
}

// The languages calls speak, once the call model is here.
function callTags(): string[] {
  return hasCallVoice() ? callStatus!.languages.map((l) => l.tag) : [];
}

// The user's languages that have a voice here.
function speakingLanguages(): string[] {
  return myLanguages.filter((tag) => supportOf(tag).speaks);
}

function saveLanguages(): void {
  remember("pr3.voiceLanguages", JSON.stringify(myLanguages.map((tag) => ({ tag }))));
}

async function setUpLanguages(problem?: string): Promise<void> {
  try {
    deviceLanguages = await invoke<SpeechLanguages>("speech_languages");
  } catch {
    deviceLanguages = null;
  }
  // One that PR3 no longer offers leaves the user's languages. The first time, they start
  // with the one in use.
  const kept = myLanguages.filter(isUnderstood);
  if (kept.length === 0) {
    kept.push([listeningLanguage(), navigator.language].find((tag) => tag && isUnderstood(tag)) ?? "en-US");
  }
  if (kept.join() !== myLanguages.join()) {
    myLanguages = kept;
    saveLanguages();
  }
  await refreshSpeechPack(problem);
  const listening = listeningLanguage();
  if (listening && !isUnderstood(listening)) await listenIn(hearingLanguages()[0] ?? kept[0]!);
  else renderLanguages();
}

function renderLanguages(): void {
  if (!speech.listen && !speech.speak && !callStatus?.available) return;
  const listening = listeningLanguage();
  renderLanguageChoices();
  languagesSection.hidden = false;

  const choices = listening && !myLanguages.includes(listening) ? [listening, ...myLanguages] : myLanguages;
  languageSelect.replaceChildren(...choices.map((tag) => new Option(languageName(tag), tag)));
  languageSelect.value = listening ?? "";
  languageField.hidden = choices.length === 0;
  // What the default language lacks here.
  const lacks: string[] = [];
  if (listening && packCanHear(listening)) lacks.push(`Download the speech pack below so PR3 can hear ${languageName(listening)}.`);
  if (listening && hasCallVoice() && !callLanguage(callTags(), listening)) {
    lacks.push(`Calls do not speak ${languageName(listening)} yet, so they use ${callLanguageName(callChoice().language)}.`);
  }
  languageNote.textContent = lacks.join(" ");
  languageNote.hidden = lacks.length === 0;
  renderLanguageSwitch();
  // A language came or went, or its files did.
  if (voiceCall) renderCallLanguage(voiceCall);
}

// The languages to add or remove, each with its own button: the user's, and of what this
// device hears or speaks and what the speech pack hears, those the models understand; none
// more while that is not known. The rows stay while they are of the same languages, so the focus and the place in the list
// do too.
function renderLanguageChoices(): void {
  const mine = new Set(myLanguages);
  const device = [...(deviceLanguages?.installed ?? []), ...(deviceLanguages?.available ?? []), ...(deviceLanguages?.voices ?? [])];
  const known = [...myLanguages, ...device];
  const others = deviceLanguages
    ? [...device, ...(packStatus?.languages ?? []).filter((tag) => !hasLanguage(known, tag))].filter(isUnderstood)
    : [];
  const offered = [...new Set([...mine, ...others])]
    .map((tag) => ({ tag, name: languageName(tag) }))
    .sort((a, b) => a.name.localeCompare(b.name));
  const rows = [...languageChoices.children] as HTMLElement[];
  if (rows.length !== offered.length || rows.some((row, i) => row.dataset.tag !== offered[i]!.tag)) {
    languageChoices.replaceChildren(...offered.map(({ tag, name }) => {
      const row = el("div", undefined, "language-choice");
      row.dataset.tag = tag;
      row.append(el("span", name, "name"), makeButton("", () => changeLanguage(tag), "small"));
      return row;
    }));
  }
  offered.forEach(({ tag, name }, i) => {
    const button = find("button", HTMLButtonElement, languageChoices.children[i] as HTMLElement);
    const action = mine.has(tag) ? "Remove" : "Add";
    button.textContent = action;
    button.setAttribute("aria-label", `${action} ${name}`);
    button.classList.toggle("secondary", mine.has(tag));
    // One is always the default.
    button.disabled = mine.has(tag) && mine.size === 1;
  });
}

// Adds `tag` to the user's languages, or removes it when it is one of them.
function changeLanguage(tag: string): void {
  if (myLanguages.includes(tag)) {
    myLanguages = myLanguages.filter((other) => other !== tag);
    saveLanguages();
    void languagesChanged();
  } else {
    myLanguages.push(tag);
    saveLanguages();
    void refreshSpeechPack().then(renderLanguages);
  }
}

// The switch beside the microphone: shown with two or more languages to listen in.
function renderLanguageSwitch(): void {
  const hearing = hearingLanguages();
  const listening = listeningLanguage();
  languageSwitch.hidden = hearing.length < 2;
  languageSwitch.disabled = languageSelect.disabled || note !== null;
  languageSwitch.textContent = listening ? base(listening).toUpperCase() : "";
  const next = nextLanguage(hearing, listening);
  languageSwitch.setAttribute("aria-label", `Listening in ${listening ? languageName(listening) : "the system language"}; switch to ${next ? languageName(next) : "another"}`);
  languageSwitch.title = "Switch the default language";
}

// After a language is removed: when it was the default, the next one takes its place.
async function languagesChanged(): Promise<void> {
  await refreshSpeechPack();
  const listening = listeningLanguage();
  const next = hearingLanguages()[0] ?? myLanguages[0];
  if (listening && !myLanguages.includes(listening) && next) {
    await listenIn(next);
  } else {
    renderLanguages();
  }
}

// Makes `tag` the default language.
async function listenIn(tag: string): Promise<void> {
  remember("pr3.voiceLanguage", tag);
  try {
    speech = await invoke<SpeechStatus>("set_speech_language", { language: tag });
  } catch (err) {
    show("error", String(err));
  }
  // Calls in some languages hear with the speech pack.
  await refreshSpeechPack();
  renderVoiceStatus();
  renderLanguages();
}

// The language picked in a call becomes the default: the user's own, such as ar-SA for
// calls' ar.
async function listenAsInCall(language: string): Promise<void> {
  const mine = myLanguages.find((tag) => callLanguage(callTags(), tag) === language);
  if (mine) await listenIn(mine);
}

languageSelect.addEventListener("change", () => {
  if (languageSelect.value) void listenIn(languageSelect.value);
});

languageSwitch.addEventListener("click", () => {
  const next = nextLanguage(hearingLanguages(), listeningLanguage());
  if (next) void listenIn(next);
});

// Capture the initiating finger, including a release outside the button.
// A release during permission setup still closes that same recording.
function holdMic(source: Hold["source"]): void {
  if (note || talk.disabled || voiceCall || endingVoiceCall) return;
  if (!speech.listen) {
    show("error", speech.why_not || "PR3 cannot listen here.");
    return;
  }
  replies.stop();
  const onEvent = new Channel<Hearing>();
  const current: Hold = {
    source, draft: input.value, workbook: workbooks.pending, releasing: false,
    limit: setTimeout(() => cancelHold("Recording cancelled after two minutes."), 120000),
    recording: voiceNote({
      start: () => invoke("start_listening", { onEvent }),
      stop: () => invoke<string>("stop_listening"),
      cancel: () => invoke("cancel_listening"),
    }),
  };
  note = current;
  setDraft("");
  talk.classList.add("recording");
  talk.setAttribute("aria-pressed", "true");
  setBusy(answering);
  announce("Listening. Release to send.");
  onEvent.onmessage = event => {
    if (note !== current || current.releasing) return;
    if (event.type === "partial") setDraft(event.text);
    else cancelHold(event.error);
  };
  current.recording.ready.catch(err => {
    if (note === current && !current.releasing) cancelHold(String(err));
  });
}

async function finishHold(current: Hold, sendNote: boolean, problem?: string): Promise<void> {
  if (current.releasing) {
    if (!sendNote) current.recording.discard();
    return;
  }
  current.releasing = true;
  clearTimeout(current.limit);
  talk.classList.remove("recording");
  talk.setAttribute("aria-pressed", "false");
  setBusy(answering);
  let text = "";
  try {
    text = await current.recording.end(sendNote);
  } catch (err) {
    problem ??= String(err);
  } finally {
    note = null;
    // Detaching a workbook also discards any unsent workbook question.
    setDraft(current.workbook && !workbooks.pending ? "" : current.draft);
    setBusy(answering);
  }
  if (problem) show("error", problem);
  else if (text) {
    messageSources.open = false;
    await sendFromComposer(text, true);
  } else announce(sendNote ? "No voice message sent." : "Recording cancelled.");
}

function cancelHold(problem?: string): void {
  if (note) void finishHold(note, false, problem);
}

talk.addEventListener("pointerdown", event => {
  if (!event.isPrimary || event.button !== 0 || note) return;
  event.preventDefault();
  try { talk.setPointerCapture(event.pointerId); } catch { /* Window release still ends the hold. */ }
  holdMic(event.pointerId);
});
window.addEventListener("pointerup", event => {
  if (note?.source === event.pointerId) void finishHold(note, true);
});
for (const name of ["pointercancel", "lostpointercapture"] as const) {
  window.addEventListener(name, event => {
    if (note?.source === event.pointerId && !note.releasing) cancelHold();
  });
}
talk.addEventListener("contextmenu", event => event.preventDefault());
talk.addEventListener("keydown", event => {
  if (event.key !== " " && event.key !== "Enter") return;
  event.preventDefault();
  if (!event.repeat) holdMic(event.key);
});
talk.addEventListener("keyup", event => {
  if (note?.source === event.key) {
    event.preventDefault();
    void finishHold(note, true);
  }
});
// Assistive technology may send only activation, without a down/up pair.
talk.addEventListener("click", event => {
  if (event.detail !== 0) return;
  if (!note) holdMic("assist");
  else if (note.source === "assist") void finishHold(note, true);
});
talk.addEventListener("blur", () => { if (typeof note?.source === "string") cancelHold(); });
window.addEventListener("blur", () => cancelHold());
window.addEventListener("pagehide", () => cancelHold());
document.addEventListener("visibilitychange", () => { if (document.hidden) cancelHold(); });

document.addEventListener("keydown", (event) => {
  // Let the open confirmation handle Escape without closing the settings beneath it.
  if (event.key === "Escape" && document.querySelector("dialog[open]")) return;
  if (event.key === "Escape" && voiceCall && !callScreen.hidden) minimizeVoiceCall(true);
  else if (event.key === "Escape" && note) cancelHold();
  else if (event.key === "Escape" && closeMenu) closeMenu();
  else if (event.key === "Escape" && !settings.hidden) closeSettings();
  else if (event.key === "Escape" && messageSources.open) {
    messageSources.open = false; find("summary", HTMLElement, messageSources).focus();
  }
});

// This build and the model answering (lib.rs's PlatformInfo).
interface PlatformInfo {
  theme: string | null;
  os: string;
  arch: string;
  /** A CI build's version, such as 2026.10.27.30184-dev+fd9a2875dc06; null for a local build. */
  version: string | null;
  model: string;
}

// Marks the page with its OS, for the insets and defaults that differ.
async function markPlatform(): Promise<void> {
  let platform = await invoke<PlatformInfo | null>("platform_info");
  while (!platform) {
    await new Promise(resolve => setTimeout(resolve, 100));
    platform = await invoke<PlatformInfo | null>("platform_info");
  }
  document.body.classList.add(platform.os);
  const theme = platform.theme;
  const saved = themes.find(option => option.value === theme);
  if (!themeChanged && saved) {
    saved.checked = true;
    remember("pr3.theme", saved.value);
    applyTheme();
  }
  syncNativeTheme();
}

// Devices: on a computer, pair phones and see them; on a phone, pair with a computer.
// Everything shown here comes from the Rust side; pairing codes are typed, never sent
// anywhere else.
const panel = find("#devices", HTMLElement);
let pairingTimer: number | undefined;

// A paired phone, or the computer a phone is paired with (hybrid.rs's PeerInfo).
interface Peer {
  id: string;
  name: string;
  address: string | null;
  /** Milliseconds since the epoch. */
  paired_at: number;
}

interface PairingNetwork {
  addresses: string[];
  problem: string | null;
}

// What the devices panel shows (hybrid.rs's DevicesInfo).
type DevicesInfo =
  | { role: "node"; name: string; network: PairingNetwork; phones: Peer[]; pairing: boolean }
  | { role: "phone"; node: Peer | null }
  | { role: "off" };

// A fresh pairing code to type on the phone (lib.rs's PairingInfo).
interface Pairing {
  code: string;
  expires_in_s: number;
  network: PairingNetwork;
}

function el<K extends keyof HTMLElementTagNameMap>(tag: K, text?: string, className?: string): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (text !== undefined) node.textContent = text;
  if (className) node.className = className;
  return node;
}

function makeButton(text: string, onClick: () => void, className = ""): HTMLButtonElement {
  const b = el("button", text, className);
  b.type = "button";
  b.addEventListener("click", onClick);
  return b;
}

const removeItemDialog = find("#remove-item-dialog", HTMLDialogElement);
removeItemDialog.addEventListener("click", ({ target }) => {
  if (target === removeItemDialog) removeItemDialog.close();
});

async function confirmItemRemoval(title: string, description: string, action: string): Promise<boolean> {
  if (removeItemDialog.open) return false;
  find("#remove-item-title", HTMLElement).textContent = title;
  find("#remove-item-description", HTMLElement).textContent = description;
  find("#remove-item-action", HTMLButtonElement).textContent = action;
  removeItemDialog.returnValue = "";
  removeItemDialog.showModal();
  await new Promise((closed) => removeItemDialog.addEventListener("close", closed, { once: true }));
  return removeItemDialog.returnValue === "remove";
}

const forgetDeviceDialog = find("#forget-device-dialog", HTMLDialogElement);
forgetDeviceDialog.addEventListener("click", ({ target }) => {
  if (target === forgetDeviceDialog) forgetDeviceDialog.close();
});

async function forgetDevice(peer: Peer, command: "forget_phone" | "unpair"): Promise<void> {
  if (forgetDeviceDialog.open) return;
  find("#forget-device-description", HTMLElement).textContent = `This will unpair ${peer.name} and stop syncing with it. You can pair it again later.`;
  forgetDeviceDialog.returnValue = "";
  forgetDeviceDialog.showModal();
  await new Promise((closed) => forgetDeviceDialog.addEventListener("close", closed, { once: true }));
  if (forgetDeviceDialog.returnValue !== "forget") return;
  try {
    await invoke(command, command === "forget_phone" ? { id: peer.id } : {});
  } catch (err) {
    show("error", String(err));
  }
  await renderDevices();
}

// Opening the tab and a change after pairing can overlap: only the latest draws.
let devicesRenderVersion = 0;
async function renderDevices(): Promise<void> {
  const version = ++devicesRenderVersion;
  const current = () => version === devicesRenderVersion && showing("devices");
  clearInterval(pairingTimer);
  panel.replaceChildren();
  let info: DevicesInfo;
  try {
    info = await invoke<DevicesInfo>("devices_info");
  } catch (err) {
    if (current()) panel.replaceChildren(el("p", String(err), "error-text"));
    return;
  }
  if (!current()) return;
  panel.replaceChildren();
  if (info.role === "node") {
    panel.append(el("h2", "Share this computer’s model"), el("p", info.name, "meta"));
    const network = el("div", undefined, "pairing-network");
    network.setAttribute("aria-live", "polite");
    function showNetwork({ addresses, problem }: PairingNetwork): void {
      const text = problem ?? addresses.join("\n");
      if (network.textContent === text) return;
      network.textContent = text;
      network.classList.toggle("meta", !!problem);
    }
    showNetwork(info.network);
    const pairArea = el("div");
    const remaining = el("p", "", "meta");
    let until = 0;
    let attempt = 0;
    const pair = makeButton("Pair a phone", async () => {
      pair.disabled = true;
      attempt++;
      try {
        const p = await invoke<Pairing>("start_pairing");
        if (!current()) return;
        showNetwork(p.network);
        until = Date.now() + p.expires_in_s * 1000;
        pairArea.replaceChildren(
          el("p", "On your phone, enter the address and code in Settings → Devices.", "meta"),
          el("p", p.code.replace(/(\d{3})(\d{3})/, "$1 $2"), "code"),
          remaining,
        );
        countdown();
      } catch (err) {
        until = 0;
        pairArea.replaceChildren(el("p", String(err), "error-text"));
      } finally {
        pair.disabled = false;
      }
    }, "small");
    function countdown(): void {
      if (!until) return;
      const seconds = Math.ceil((until - Date.now()) / 1000);
      if (seconds > 0) remaining.textContent = `One try · ${seconds}s left`;
      else {
        until = 0;
        pairArea.replaceChildren(el("p", "Code expired. Pair again for a new code.", "meta"));
      }
    }
    // Refresh only the addresses while a code is visible. Never issue a new code on
    // a network change, or let a slow status request overwrite a newer attempt.
    const phones = JSON.stringify(info.phones);
    let checking = false;
    let ticks = 0;
    pairingTimer = setInterval(async () => {
      countdown();
      if (++ticks % 3 || checking || pair.disabled || document.hidden) return;
      const started = attempt;
      checking = true;
      try {
        const latest = await invoke<DevicesInfo>("devices_info");
        if (!current() || started !== attempt || latest.role !== "node") return;
        if (JSON.stringify(latest.phones) !== phones) {
          void renderDevices();
          return;
        }
        showNetwork(latest.network);
        if (until && !latest.pairing) {
          until = 0;
          pairArea.replaceChildren(el("p", "Code used. Pair again if needed.", "meta"));
        }
      } catch {
        if (current() && started === attempt) showNetwork({ addresses: [], problem: "Checking network…" });
      } finally {
        checking = false;
      }
    }, 1000);
    panel.append(pair, network, pairArea, el("h3", "Paired phones"));
    if (info.phones.length === 0) panel.append(el("p", "None yet.", "meta"));
    for (const phone of info.phones) {
      const row = el("div", undefined, "row");
      row.append(
        el("span", `${phone.name} · ${new Date(phone.paired_at).toLocaleString()}`),
        makeButton("Forget", () => { void forgetDevice(phone, "forget_phone"); }, "secondary small"),
      );
      panel.append(row);
    }
  } else if (info.role === "phone" && info.node) {
    const node = info.node;
    panel.append(el("h2", `Paired with ${info.node.name}`));
    panel.append(el("p", `${info.node.address} · Uses this phone if disconnected`, "meta"));
    panel.append(makeButton("Unpair", () => { void forgetDevice(node, "unpair"); }, "secondary small"));
  } else if (info.role === "phone") {
    panel.append(el("h2", "Pair with your computer"));
    panel.append(el("p", "On your computer, choose Settings → Devices → Pair a phone.", "meta"));
    const form = el("form");
    const address = el("input");
    address.placeholder = "Address shown on computer";
    address.required = true;
    address.autocapitalize = "none";
    address.spellcheck = false;
    address.setAttribute("aria-label", "Computer address");
    const code = el("input");
    code.inputMode = "numeric";
    code.required = true;
    code.placeholder = "6-digit code";
    code.setAttribute("aria-label", "Pairing code");
    const status = el("p", "", "meta");
    const submit = el("button", "Pair");
    submit.type = "submit";
    form.append(address, code, submit);
    form.addEventListener("submit", async (event) => {
      event.preventDefault();
      submit.disabled = true;
      status.textContent = "Pairing…";
      try {
        const node = await invoke<Peer>("pair_with_node", { address: address.value.trim(), code: code.value });
        status.textContent = `Paired with ${node.name}.`;
        renderDevices();
        void syncContinuity();
      } catch (err) {
        status.textContent = String(err);
        submit.disabled = false;
      }
    });
    panel.append(form, status);
  } else {
    panel.append(el("p", "Pairing is off on this computer ([node] in pr3.toml).", "meta"));
  }
  await continuitySettings(info, current);
}

interface ContinuityInfo {
  enabled: boolean;
  peer: string | null;
  last_sync: number | null;
  pending: number;
  generation: number;
  problem: string | null;
  items: {kind: string; id: number; owned: boolean; deleted: boolean; problem?: string | null}[];
}
let continuity: ContinuityInfo | null = null;
let syncRunning = false;
async function refreshContinuity(): Promise<void> {
  continuity = await invoke<ContinuityInfo>("continuity_info").catch(() => null);
}
async function continuitySettings(info: DevicesInfo, current: () => boolean): Promise<void> {
  await refreshContinuity();
  if (!continuity || !current()) return;
  const section = el("section", undefined, "continuity-settings");
  for (const item of continuity.items) {
    if (item.problem) section.append(el("p", `${item.kind === "task" ? "Task" : "Memory"} #${item.id}: ${item.problem}`, "error-text"));
  }
  if (continuity.problem || continuity.last_sync || continuity.pending) {
    const status = continuity.problem ? `Needs attention: ${continuity.problem}` : continuity.last_sync ? `Last exchange: ${new Date(continuity.last_sync).toLocaleString()}` : "No sync completed yet.";
    section.append(el("p", `${status}${continuity.pending ? ` · ${continuity.pending} changes awaiting acknowledgement` : ""}`, "meta"));
  }
  if (continuity.enabled && info.role === "phone") section.append(makeButton("Sync now / retry", async () => { await syncContinuity(true); await renderDevices(); }, "secondary small"));
  if (section.childElementCount) panel.append(section);
}
async function syncContinuity(manual = false): Promise<void> {
  if (syncRunning || answering || document.hidden) return;
  await refreshContinuity();
  if (!continuity?.enabled) return;
  const devices = await invoke<DevicesInfo>("devices_info").catch(() => null);
  if (devices?.role !== "phone") return;
  syncRunning = true;
  try { continuity = await invoke<ContinuityInfo>("sync_continuity"); }
  catch (err) { if (manual) show("error", String(err)); }
  finally { syncRunning = false; }
}
function continuityChoices(kind: "memory" | "task", id: number, after: () => void): HTMLButtonElement[] {
  if (!continuity) return [];
  const item = continuity.items.find(i => i.kind === kind && i.id === id && !i.deleted);
  const owned = item?.owned !== false;
  const perform = async (command: string, args: Record<string, unknown>) => {
    try { await invoke(command, args); await refreshContinuity(); after(); void syncContinuity(); }
    catch (err) { show("error", String(err)); }
  };
  if (continuity.enabled && owned) return [
    ...(!item ? [makeButton("Share with paired device", () => {
      void perform("share_item", { kind, id, moveOwnership: false });
    }, "secondary small")] : []),
    makeButton("Move to paired device", () => {
      void perform("share_item", { kind, id, moveOwnership: true });
    }, "secondary small"),
  ];
  if (!continuity.enabled && !owned) {
    const recover = makeButton("Recover a separate copy", () => {
      if (recover.dataset.sure) void perform("recover_item", { kind, id });
      else { recover.dataset.sure = "yes"; recover.textContent = "Recover copy and retire shared item?"; }
    }, "secondary small");
    return [recover];
  }
  return [];
}
setInterval(() => { void syncContinuity(); }, 15000);
document.addEventListener("visibilitychange", () => { if (!document.hidden) void syncContinuity(); });
window.__TAURI__.event.listen("continuity-changed", async () => {
  const previous = continuity?.generation;
  await refreshContinuity();
  if (answering) return;
  if (currentTask !== null) {
    const item = continuity?.items.find(i => i.kind === "task" && i.id === currentTask);
    if (item && (!item.owned || item.deleted)) { currentTask = null; clearConversation(); }
  }
  if (previous === continuity?.generation) return;
  if (!tasksSection.hidden) refreshTaskAfterTurn();
  // Refresh only visible panels, preserving an in-progress memory edit.
  if (showing("memory") && !memoryPanel.contains(document.activeElement)) void renderMemory();
});

// Memory: what PR3 remembers about the user. The model can only propose memories;
// confirming, correcting, adding and forgetting happen here, by the user. Everything
// shown is text from the store, never markup.
const memoryPanel = find("#memory", HTMLElement);

// A memory as the panel shows it (memory.rs's MemoryView).
interface Memory {
  id: number;
  text: string;
  /** Proposed by the model and not yet reviewed, or confirmed by the user. */
  status: "proposed" | "confirmed";
  /** Whose information it is: `user`, or the person it is about. */
  about: string;
  /** Milliseconds since the epoch. */
  created_at: number;
  /** The user's words it was proposed from, if it came from a conversation. */
  source: string | null;
  /** It replaces an earlier version the user corrected. */
  corrects: boolean;
  /** The user's words were spoken, as on a call: speech can mishear, anyone can speak. */
  spoken: boolean;
  /** When a passing state stops being recalled, in milliseconds since the epoch. */
  until: number | null;
  conflicts: { id: number; text: string }[];
  review_note?: string;
  needs_review?: boolean;
}

interface MemoryConfirmation {
  id: number;
  confirmed: boolean;
  conflicts: { id: number; text: string }[];
  notice: string | null;
}

type MemoryCommand = "add_memory" | "confirm_memory" | "keep_memory_separately" | "correct_memory" | "forget_memory";

const clip = (text: string, max: number) => (text.length > max ? `${text.slice(0, max - 1)}…` : text);

// The panel lists the newest memories, and older ones on request, so every memory can be
// seen, corrected and forgotten, up to the 20,000 the host lists.
const MEMORY_PAGE = 200;
let memoriesShown = MEMORY_PAGE;
let memoryRenderVersion = 0;
async function renderMemory(problem?: string, review?: MemoryConfirmation): Promise<void> {
  const version = ++memoryRenderVersion;
  await refreshContinuity();
  let memories: Memory[];
  try {
    memories = await invoke<Memory[]>("list_memories", { limit: memoriesShown + 1 });
  } catch (err) {
    if (version === memoryRenderVersion) {
      memoryPanel.replaceChildren(el("p", String(err), "error-text"));
      announce(String(err));
    }
    return;
  }
  if (version !== memoryRenderVersion) return;
  const older = memories.length > memoriesShown;
  if (older) memories = memories.slice(0, memoriesShown);
  memoryPanel.replaceChildren(
    el("h2", "Memory"),
    el("p", "Memories stay on this device unless you share them.", "meta"),
  );
  if (problem) {
    memoryPanel.append(el("p", problem, "error-text"));
    announce(problem);
  }
  if (review?.notice) announce(review.notice);
  if (review?.confirmed && review.notice) memoryPanel.append(el("p", review.notice, "meta"));
  if (review && !review.confirmed) {
    const target = memories.find(m => m.id === review.id);
    if (target) {
      target.conflicts = review.conflicts;
      target.needs_review = true;
      if (review.notice) target.review_note = review.notice;
    }
  }

  const form = el("form");
  const input = el("input");
  input.placeholder = "Something PR3 should remember";
  input.setAttribute("aria-label", "New memory");
  const add = el("button", "Add");
  add.type = "submit";
  form.append(input, add);
  form.addEventListener("submit", (event) => {
    event.preventDefault();
    if (input.value.trim()) act("add_memory", { text: input.value });
  });
  memoryPanel.append(form);

  const proposed = memories.filter((m) => m.status === "proposed");
  const confirmed = memories.filter((m) => m.status === "confirmed");
  const more = older ? "+" : "";
  const digest = learnedThisWeek(memories);
  if (digest) memoryPanel.append(digest);
  if (proposed.length) memoryPanel.append(el("h3", `To review (${proposed.length}${more})`));
  for (const m of proposed) memoryPanel.append(memoryItem(m));
  if (confirmed.length) memoryPanel.append(el("h3", `Confirmed (${confirmed.length}${more})`));
  for (const m of confirmed) memoryPanel.append(memoryItem(m));
  if (older) {
    memoryPanel.append(el("p", `Showing the newest ${memoriesShown} memories.`, "meta"), makeButton("Show older memories", () => {
      memoriesShown += 500;
      void keepMemoryFocus(() => renderMemory());
    }, "secondary"));
  }
}

/** What PR3 learned in the past week: a digest to catch mistakes, and how often it
 * needed correcting, which should fall as it learns. */
function learnedThisWeek(memories: Memory[]): HTMLParagraphElement | null {
  const since = Date.now() - 7 * 24 * 60 * 60 * 1000;
  const learned = memories.filter(m => m.status === "confirmed" && m.created_at >= since);
  const corrections = learned.filter(m => m.corrects).length;
  const spoken = learned.filter(m => m.spoken).length;
  if (learned.length === 0) return null;
  const facts = learned.length === 1 ? "1 fact" : `${learned.length} facts`;
  const fixes = corrections === 0 ? "no corrections" : corrections === 1 ? "1 correction" : `${corrections} corrections`;
  const calls = spoken === 0 ? "" : `, ${spoken} from voice`;
  return el("p", `This week · ${facts} · ${fixes}${calls}`, "meta");
}

function memoryItem(m: Memory): HTMLDivElement {
  const item = el("div", undefined, `item ${m.status}`);
  item.dataset.memory = String(m.id);
  const when = new Date(m.created_at).toLocaleDateString();
  const origin = (m.source
    ? `From what you said${m.spoken ? " aloud" : ""} on ${when}: “${clip(m.source, 140)}”`
    : m.corrects
      ? `Corrected by you on ${when}`
      : `Added by you on ${when}`)
    + (m.until ? ` · until ${new Date(m.until).toLocaleDateString()}` : "");
  const about = m.about === "user" ? "" : ` · about ${m.about === "PR3" ? "PR3 itself" : m.about}`;

  const choices = el("div", undefined, "choices");
  if (m.status === "proposed") {
    if (m.review_note) item.append(el("p", m.review_note, "meta"));
    if (m.conflicts.length > 0 || m.needs_review) {
      item.append(el("p", "This may update an existing memory. Choose what to keep:", "meta"));
      for (const old of m.conflicts) {
        item.append(el("p", `#${old.id}: ${old.text}`, "meta"));
        choices.append(makeButton(`Replace #${old.id}`, () => act("correct_memory", { id: old.id, text: m.text }), "small"));
      }
      choices.append(makeButton(m.conflicts.length > 0 ? "Keep both" : "Confirm separately", () => act("keep_memory_separately", { id: m.id }), "secondary small"));
    }
    choices.append(makeButton("Review & confirm", () => act("confirm_memory", { id: m.id }), "small"));
  }
  const shared = continuity?.items.find(i => i.kind === "memory" && i.id === m.id && !i.deleted);
  if (shared?.owned === true) item.append(el("p", "Selected for sync. Editing is on this device.", "meta"));
  if (shared?.owned === false) item.append(el("p", "Editing belongs to your paired device.", "meta"));
  if (shared?.owned !== false) choices.append(
    makeButton("Edit", () => {
      const field = el("input");
      field.value = m.text;
      field.setAttribute("aria-label", "Memory");
      const row = el("div", undefined, "choices");
      row.append(
        makeButton("Save", () => act("correct_memory", { id: m.id, text: field.value }), "small"),
        makeButton("Cancel", () => { void keepMemoryFocus(() => renderMemory()); }, "secondary small"),
      );
      item.replaceChildren(field, row);
      field.focus();
    }, "secondary small"),
  );
  const forget = makeButton("Forget", async () => {
    const description = `This will permanently forget memory #${m.id}: “${clip(m.text, 160)}”. This can't be undone.`
      + (shared ? " This deletion will also sync to your paired device." : "");
    if (await confirmItemRemoval("Forget memory?", description, "Forget")) await act("forget_memory", { id: m.id });
  }, "secondary small");
  choices.append(forget);
  if (m.status === "confirmed") choices.append(...continuityChoices("memory", m.id, () => { void renderMemory(); }));

  item.prepend(el("p", `#${m.id}: ${m.text}`), el("p", origin + about, "meta"));
  item.append(choices);
  return item;
}

// The panel is drawn anew after every change, which takes the focus with it. It goes
// back where it was: to the form, to the same memory (or the one `redraw` names, such
// as a correction), to the one now in its place if that one is gone, or to the same
// button.
async function keepMemoryFocus(redraw: () => Promise<number | void>): Promise<void> {
  const was = document.activeElement;
  const at = was instanceof HTMLElement && memoryPanel.contains(was) ? was : null;
  const items = () => Array.from(memoryPanel.querySelectorAll<HTMLElement>(".item"));
  const item = at?.closest<HTMLElement>(".item");
  const index = item ? items().indexOf(item) : -1;
  const label = at instanceof HTMLButtonElement ? at.textContent : null;
  const named = await redraw();
  // Left alone where the redraw did not take it, or something else took it since.
  if (!at || (document.activeElement !== null && document.activeElement !== document.body)) return;
  let target: HTMLElement | null | undefined;
  if (at.closest("form")) target = memoryPanel.querySelector<HTMLElement>("form input");
  else if (item) {
    const now = items();
    const id = typeof named === "number" ? String(named) : item.dataset.memory;
    target = now.find(i => i.dataset.memory === id) ?? now[Math.min(index, now.length - 1)];
  } else if (label) {
    target = Array.from(memoryPanel.querySelectorAll("button")).find(b => b.textContent === label);
  }
  target ??= memoryPanel.querySelector<HTMLElement>("h2");
  if (!target) return;
  // A memory or the heading takes the focus only when the script gives it.
  if (!target.matches("input, button")) target.tabIndex = -1;
  target.focus();
}

async function act(command: MemoryCommand, args: Record<string, unknown>): Promise<void> {
  await keepMemoryFocus(() => change(command, args));
}

// Returns the memory a correction made, if this was one.
async function change(command: MemoryCommand, args: Record<string, unknown>): Promise<number | void> {
  let problem: string | undefined;
  let corrected: number | undefined;
  let review: MemoryConfirmation | undefined;
  const buttons = Array.from(memoryPanel.querySelectorAll("button"));
  for (const b of buttons) b.disabled = true;
  if (command === "confirm_memory") memoryPanel.append(el("p", "Checking related memories…", "meta"));
  try {
    if (command === "confirm_memory") {
      review = await invoke<MemoryConfirmation>(command, args);
    } else if (command === "correct_memory") {
      corrected = await invoke<number>(command, args);
    } else {
      await invoke(command, args);
    }
  } catch (err) {
    problem = String(err);
  }
  await renderMemory(problem, review);
  return corrected;
}

// Models: which of the pinned models are on this device, and which one answers. They
// are kept apart from the app, so an update keeps them, and a download is used only if
// it matches the SHA-256 the config pins (models.rs).
const modelsPane = find("#models", HTMLElement);

// A model as the panel shows it (models.rs's ModelView).
interface ModelView {
  id: string;
  file: string;
  size: number;
  /** The one the config picks for this device. */
  recommended: boolean;
  /** Small enough for this device's memory. */
  fits: boolean;
  /** In the app's model folder. */
  downloaded: boolean;
  /** Only in the repository's model folder (debug builds): usable, not deletable. */
  in_repository: boolean;
  /** Bytes downloaded so far, if a download is unfinished. */
  partial: number;
  downloading: boolean;
  /** Downloading, but waiting for Wi-Fi. */
  waiting: boolean;
  /** Why the last download stopped. */
  error: string | null;
  /** Running, or loading to run. */
  active: boolean;
}

// What the panel shows (models.rs's ModelsInfo).
interface ModelsInfo {
  folder: string | null;
  /** PR3_MODEL chooses the model, so the panel cannot. */
  forced: string | null;
  problem: string | null;
  /** Whether downloads may use mobile data; null on a computer, which never asks. */
  mobile_data: boolean | null;
  models: ModelView[];
}

// A download's progress (models.rs's Progress).
interface DownloadProgress {
  id: string;
  bytes: number;
  size: number;
  done: boolean;
  /** Waiting for Wi-Fi. */
  waiting: boolean;
  error: string | null;
}

// Where each download in the panel shows its progress, by model id.
const progressBars = new Map<string, { bar: HTMLProgressElement; text: HTMLElement; waiting: boolean }>();

const amount = (n: number) => (n >= 1e9 ? `${(n / 1e9).toFixed(1)} GB` : `${Math.round(n / 1e6)} MB`);
const progressText = (bytes: number, size: number) =>
  `${amount(bytes)} of ${amount(size)} (${Math.floor((100 * bytes) / size)}%)`;

interface EmbeddingStatus {
  installed: boolean;
  enabled: boolean;
  folder: string | null;
  peer: Peer | null;
}

async function folderModel(): Promise<HTMLElement | null> {
  const info = await invoke<EmbeddingStatus>("folder_embeddings");
  if (!info.folder) return null;
  const section = el("details", undefined, "settings-help");
  section.id = "folder-embedding-settings";
  section.append(el("summary", "Folder search · " + (info.enabled && info.installed ? "Qwen + native" : "Native")));
  if (info.installed || info.enabled) {
    const label = el("label", undefined, "toggle");
    const box = el("input");
    box.type = "checkbox";
    box.checked = info.enabled;
    const hint = el("p", "Search new folders offline. Paired phones can also use this model.", "meta");
    box.addEventListener("change", async () => {
      box.disabled = true;
      hint.textContent = box.checked ? "Checking local model…" : "Unloading…";
      try {
        await invoke("set_folder_embeddings", {enabled: box.checked});
        await renderModels();
      } catch (err) {
        hint.textContent = String(err);
        box.checked = info.enabled;
        box.disabled = false;
      }
    });
    label.append(box, "Qwen3-VL-Embedding-2B");
    section.append(label, hint);
  }
  if (!info.installed) {
    section.append(el("p", "Optional Qwen3-VL-Embedding-2B · Install the offline search pack here.", "meta"),
      el("p", info.folder, "meta"));
  }
  return section;
}

async function renderModels(problem?: string): Promise<void> {
  let info: ModelsInfo;
  try {
    info = await invoke<ModelsInfo>("list_models");
  } catch (err) {
    modelsPane.replaceChildren(el("p", String(err), "error-text"));
    return;
  }
  progressBars.clear();
  modelsPane.replaceChildren(el("h2", "Models"));
  if (problem) modelsPane.append(el("p", problem, "error-text"));
  if (info.problem) modelsPane.append(el("p", info.problem, "error-text"));
  if (info.forced) modelsPane.append(el("p", `PR3_MODEL chooses the model: ${info.forced}`, "meta"));
  if (info.mobile_data !== null) modelsPane.append(mobileDataToggle(info.mobile_data));
  const folderSearch = await folderModel().catch(() => null);
  if (folderSearch) modelsPane.append(folderSearch);
  const unavailable = el("details", undefined, "settings-help");
  for (const m of info.models.sort((a, b) => Number(b.active) - Number(a.active))) {
    // Keep downloads, errors and anything the user can manage in the main list.
    const tooLarge = !m.fits && !m.active && !m.downloaded && !m.in_repository &&
      !m.partial && !m.downloading && !m.error;
    (tooLarge ? unavailable : modelsPane).append(modelItem(m, info.forced !== null));
  }
  if (unavailable.childElementCount) {
    unavailable.prepend(el("summary", `Needs more memory (${unavailable.childElementCount})`));
    modelsPane.append(unavailable);
  }
  if (info.folder) {
    const folder = el("details", undefined, "settings-help");
    folder.append(el("summary", "Model folder"), el("p", info.folder));
    modelsPane.append(folder);
  }
}

// On a phone, downloads wait for Wi-Fi unless the user allows mobile data; a download
// that is waiting goes on as soon as they do.
function mobileDataToggle(allowed: boolean): HTMLLabelElement {
  const toggle = el("label", undefined, "toggle");
  const box = el("input");
  box.type = "checkbox";
  box.checked = allowed;
  box.addEventListener("change", () => {
    invoke("set_mobile_data", { allowed: box.checked })
      .then(() => renderModels())
      .catch((err) => renderModels(String(err)));
  });
  toggle.append(box, el("span", "Download over mobile data"));
  return toggle;
}

function modelItem(m: ModelView, forced: boolean): HTMLDivElement {
  const item = el("div", undefined, `item${m.active ? " active" : ""}`);
  item.append(el("p", m.file, "name"));

  const usable = m.downloaded || m.in_repository;
  let state = (m.active ? "In use · " : "") + amount(m.size);
  if (m.recommended) state += " · Recommended";
  if (m.downloaded && !m.active) state += " · Downloaded";
  else if (m.in_repository) state += " · Repository";
  else if (!m.fits && usable) state += " · Needs more memory";
  else if (m.partial > 0 && !m.downloading) state += ` · ${Math.floor((100 * m.partial) / m.size)}% downloaded`;
  item.append(el("p", state, m.active ? "tags" : "meta"));

  if (m.downloading) {
    const bar = el("progress");
    bar.max = m.size;
    bar.value = m.partial;
    const text = el("p", progressText(m.partial, m.size), "meta");
    progressBars.set(m.id, { bar, text, waiting: m.waiting });
    item.append(bar, text);
    if (m.waiting) {
      text.textContent = `Waiting for Wi-Fi · ${amount(m.partial)} of ${amount(m.size)}`;
      item.append(el("p", "Enable mobile data above to resume.", "meta"));
    }
  }
  if (m.error) item.append(el("p", `Stopped: ${m.error}`, "error-text"));

  const choices = el("div", undefined, "choices");
  const act = (command: string) => () => {
    invoke(command, { id: m.id })
      .then(() => renderModels())
      .catch((err) => renderModels(String(err)));
  };
  if (m.downloading) {
    choices.append(makeButton("Cancel", act("cancel_download"), "secondary small"));
  } else if (!usable && m.fits) {
    choices.append(makeButton(m.partial > 0 ? "Resume" : "Download", act("download_model"), "small"));
  }
  if (usable && !m.active && !forced && m.fits) {
    choices.append(makeButton("Use", act("use_model"), "small"));
  }
  if (!m.downloading && (m.downloaded || m.partial > 0)) {
    const label = m.downloaded ? "Delete" : "Discard";
    const remove = makeButton(label, async () => {
      const title = m.downloaded ? "Delete model?" : "Discard download?";
      const description = `This will ${label.toLowerCase()} the ${m.downloaded ? "downloaded copy" : "unfinished download"} of ${m.file} (${amount(m.downloaded ? m.size : m.partial)}). You can download it again later.`;
      if (await confirmItemRemoval(title, description, label)) act("delete_model")();
    }, "secondary small");
    choices.append(remove);
  }
  if (choices.childElementCount) item.append(choices);
  return item;
}

// A speech model downloaded only when the user asks (model_files.rs's FilesStatus):
// PR3's speech pack and its call model, each shown in Settings under Language & Voice.
interface FilesStatus {
  offered: boolean;
  // Those needed here are all here; their size, and that of every file here.
  installed: boolean;
  size: number;
  stored: number;
  downloading: boolean;
  bytes: number;
  waiting: boolean;
  error: string | null;
  // A removal waits for the download it stopped to end; why one left files behind.
  removing: boolean;
  remove_error: string | null;
}

interface FilesProgress { bytes: number; size: number; done: boolean; waiting: boolean; error: string | null }

// Where Settings shows the files, and what it does with them.
interface FilesView {
  state: HTMLParagraphElement;
  bar: HTMLProgressElement;
  error: HTMLParagraphElement;
  choices: HTMLDivElement;
  download: () => Promise<unknown>;
  cancel: () => Promise<unknown>;
  remove: () => Promise<void>;
  // What is still missing, for files of which a part is of use: "for Persian".
  missing?: () => string;
  refresh: (problem?: string) => Promise<void>;
  render: (problem?: string) => void;
  // Whether it last showed a removal waiting for a stopped download; its buttons' labels.
  wasRemoving?: boolean;
  shownChoices?: string;
}

function renderFiles(view: FilesView, p: FilesStatus, problem?: string): void {
  if (p.removing !== Boolean(view.wasRemoving)) {
    announce(p.removing ? "Removing…" : p.remove_error ? "Not all removed." : "Removed.");
    view.wasRemoving = p.removing;
  }
  view.bar.hidden = !p.downloading;
  view.bar.max = p.size;
  view.bar.value = p.bytes;
  if (p.removing) view.state.textContent = "Finishing removal…";
  else if (p.installed || (p.size === 0 && p.stored > 0)) view.state.textContent = `On this device · ${amount(p.stored)}`;
  else if (p.downloading && p.waiting) view.state.textContent = `Waiting for Wi-Fi · ${amount(p.bytes)} of ${amount(p.size)}. Enable mobile data in Models to resume.`;
  else if (p.downloading) view.state.textContent = `Downloading · ${progressText(p.bytes, p.size)}`;
  else if (view.missing && p.stored > 0) view.state.textContent = `On this device · ${amount(p.stored)}. ${amount(p.size - p.bytes)} more ${view.missing()}`;
  else if (p.bytes > 0) view.state.textContent = `${amount(p.size)} · ${Math.floor((100 * p.bytes) / p.size)}% downloaded`;
  else view.state.textContent = `${amount(p.size)} download`;
  const error = problem ?? (p.remove_error ? `Not all removed: ${p.remove_error}` : p.error ? `Stopped: ${p.error}` : "");
  view.error.textContent = error;
  view.error.hidden = !error;
  const act = (command: () => Promise<unknown>) => () => {
    command()
      .then(() => view.refresh())
      .catch((err) => view.render(String(err)));
  };
  const remove = () => void view.remove();
  // Some languages of the pack are here, and the download adds another.
  const more = Boolean(view.missing) && p.stored > 0;
  // Settings hears when a removal is done, so it has none then.
  const choices: [string, () => void, string][] = [];
  if (p.removing) {
    // None.
  } else if (p.installed || p.size === 0) {
    if (p.stored > 0) choices.push(["Remove", remove, "secondary small"]);
  } else if (p.downloading) {
    choices.push(["Cancel", act(view.cancel), "secondary small"]);
  } else {
    choices.push([p.error ? "Try again" : p.bytes > 0 && !more ? "Resume" : "Download", act(view.download), "small"]);
    if (p.remove_error || more) choices.push(["Remove", remove, "secondary small"]);
    else if (p.bytes > 0) choices.push(["Discard download", remove, "secondary small"]);
  }
  // Replaced only when they change, as progress renders this several times a second:
  // focus on one then moves to what replaces it.
  const shown = choices.map(([label]) => label).join("\n");
  if (shown === view.shownChoices) return;
  view.shownChoices = shown;
  const hadFocus = view.choices.contains(document.activeElement);
  view.choices.replaceChildren(...choices.map(([label, run, kind]) => makeButton(label, run, kind)));
  if (hadFocus) {
    const next = view.choices.querySelector("button");
    if (next) next.focus();
    else {
      view.state.tabIndex = -1;
      view.state.focus();
    }
  }
}

// Follows a download's progress; `done` when it ended, either way.
function followFiles(event: string, status: () => FilesStatus | null, set: (p: FilesStatus) => void, render: () => void, done: () => void): void {
  window.__TAURI__.event.listen<FilesProgress>(event, ({ payload: p }) => {
    if (p.done) {
      done();
      return;
    }
    const current = status();
    // One that arrives after a removal began, as events and replies are not ordered.
    if (!current || current.removing) return;
    set({ ...current, downloading: true, bytes: p.bytes, waiting: p.waiting, error: null });
    render();
  });
}

// PR3's speech pack (Settings, Language & Voice; speech_pack.rs's PackStatus): downloaded only when
// the user asks, and only what their languages need, it hears those the device does not.
interface PackStatus extends FilesStatus {
  /** The languages it can hear, and those whose files are here. */
  languages: string[];
  hears: string[];
  /** The languages calls hear with it. */
  calls: string[];
}

// What the speech pack is for here: the user's languages that the device does not
// hear, and those a call can be in, some of which hear with it.
function packNeeds(): { languages: string[]; calls: string[] } {
  const languages = myLanguages.filter((tag) => !supportOf(tag).device);
  return { languages, calls: callStatus?.installed ? [...new Set([...myLanguages, callChoice().language])] : [] };
}

let packStatus: PackStatus | null = null;
const packSection = find("#speech-pack", HTMLElement);
const packView: FilesView = {
  state: find("#speech-pack-state", HTMLParagraphElement),
  bar: find("#speech-pack-progress", HTMLProgressElement),
  error: find("#speech-pack-error", HTMLParagraphElement),
  choices: find("#speech-pack-choices", HTMLDivElement),
  download: () => invoke("download_speech_pack", packNeeds()),
  cancel: () => invoke("cancel_speech_pack"),
  missing: () => {
    const { languages, calls } = packNeeds();
    const wanted = languages.filter(packCanHear);
    const inCalls = calls.filter((tag) => callsLackPack(tag) && !hasLanguage(wanted, tag));
    return [
      ...(wanted.length ? [`for ${wanted.map(languageName).join(", ")}`] : []),
      ...(inCalls.length ? [`for calls in ${inCalls.map(languageName).join(", ")}`] : []),
    ].join(" and ");
  },
  remove: async () => {
    const partial = packStatus && packStatus.stored === 0 ? packStatus : null;
    const size = packStatus ? ` (${amount(packStatus.stored)})` : "";
    const description = partial?.remove_error
      ? `The last removal left some of the speech pack's files: ${partial.remove_error}. PR3 tries to delete them again.`
      : partial
        ? `This frees ${amount(partial.bytes)} used by the unfinished speech pack download.`
        : `This removes PR3's speech pack${size} from this device. Talking in languages only it hears stops working until you download it again.`;
    const title = partial?.remove_error ? "Try removing it again?" : partial ? "Discard the partial download?" : "Remove the speech pack?";
    if (!(await confirmItemRemoval(title, description, partial && !partial.remove_error ? "Discard" : "Remove"))) return;
    let problem: string | undefined;
    try {
      await invoke("remove_speech_pack");
    } catch (err) {
      problem = String(err);
    }
    await afterPackChanged(problem);
  },
  refresh: (problem) => refreshSpeechPack(problem),
  render: (problem) => renderSpeechPack(problem),
};

async function refreshSpeechPack(problem?: string): Promise<void> {
  try {
    packStatus = await invoke<PackStatus>("speech_pack_status", packNeeds());
  } catch {
    packStatus = null;
  }
  renderSpeechPack(problem);
}

function renderSpeechPack(problem?: string): void {
  const p = packStatus;
  // It has no place while nothing here needs it.
  packSection.hidden = !p?.offered || (p.size === 0 && p.stored === 0 && !p.removing && !p.remove_error && !problem);
  if (p?.offered) renderFiles(packView, p, problem);
}

// The pack came or went: what PR3 hears, and in which languages, may have changed.
async function afterPackChanged(problem?: string): Promise<void> {
  try {
    speech = await invoke<SpeechStatus>("speech_status");
  } catch {}
  await setUpLanguages(problem);
  renderVoiceStatus();
}

followFiles("speech-pack", () => packStatus, (p) => { packStatus = { ...packStatus!, ...p }; }, () => renderSpeechPack(), () => void afterPackChanged());

// Calls (voice_call.rs): voice to voice with LFM3-Omni, a speech model on the device.
// The call button opens the call screen, where PR3 hears the user and answers in its
// own voice; each exchange is written into the chat. Settings, under Language & Voice, has the
// model, the language calls speak and PR3's voice in them.
interface CallStatus extends FilesStatus {
  /** Calls work on this device; otherwise `why_not` says why. */
  available: boolean;
  why_not: string | null;
  languages: { tag: string; name: string }[];
}

// What the call screen hears of a call (voice_call.rs's CallUpdate).
type CallUpdate =
  | { type: "hang_up" }
  | { type: "chat"; event: TurnEvent }
  | { type: "chat_reply"; text: string }
  | { type: "connected"; generation: number; duplex: boolean }
  | { type: "audio_route"; private_route: "bluetooth" | "headset" | "phone"; speaker: boolean }
  | { type: "listening" | "hearing" | "thinking" | "speaking" }
  | { type: "heard" | "text"; text: string }
  | { type: "answered"; stopped: boolean }
  | { type: "not_saved" | "failed"; error: string };

let callStatus: CallStatus | null = null;
const callsSection = find("#calls", HTMLElement);
const callsUnavailable = find("#calls-unavailable", HTMLParagraphElement);
const callVoice = find("#call-voice", HTMLSelectElement);
const callButton = find("#call", HTMLButtonElement);
const callsView: FilesView = {
  state: find("#calls-state", HTMLParagraphElement),
  bar: find("#calls-progress", HTMLProgressElement),
  error: find("#calls-error", HTMLParagraphElement),
  choices: find("#calls-choices", HTMLDivElement),
  download: () => invoke("download_call_model"),
  cancel: () => invoke("cancel_call_model"),
  remove: async () => {
    const partial = callStatus && !callStatus.installed ? callStatus : null;
    const size = callStatus ? ` (${amount(callStatus.size)})` : "";
    const description = partial?.remove_error
      ? `The last removal left some of the call model's files: ${partial.remove_error}. PR3 tries to delete them again.`
      : partial
        ? `This frees ${amount(partial.bytes)} used by the unfinished call model download.`
        : `This removes the call model${size} from this device. Calls stop working until you download it again; the microphone button still works.`;
    const title = partial?.remove_error ? "Try removing it again?" : partial ? "Discard the partial download?" : "Remove the call model?";
    if (!(await confirmItemRemoval(title, description, partial && !partial.remove_error ? "Discard" : "Remove"))) return;
    let problem: string | undefined;
    try {
      await endVoiceCall();
      replies.stop();
      await invoke("remove_call_model");
    } catch (err) {
      problem = String(err);
    }
    await refreshCalls(problem);
  },
  refresh: (problem) => refreshCalls(problem),
  render: (problem) => renderCalls(problem),
};

async function refreshCalls(problem?: string): Promise<void> {
  try {
    callStatus = await invoke<CallStatus>("call_model_status");
  } catch {
    callStatus = null;
  }
  renderCalls(problem);
}

function renderCalls(problem?: string): void {
  const c = callStatus;
  callsSection.hidden = !c?.offered;
  renderVoiceStatus();
  renderCallButton();
  if (!c?.offered) return;
  callsUnavailable.hidden = c.available;
  callsUnavailable.textContent = c.why_not ?? "";
  for (const part of [callsView.state, callsView.choices, callVoice.parentElement!]) part.hidden = !c.available;
  renderLanguages();
  if (!c.available) {
    callsView.bar.hidden = true;
    callsView.error.hidden = true;
    return;
  }
  renderFiles(callsView, c, problem);
  callVoice.value = callChoice().voice;
}

// The language and voice of the next call: the default language, where calls speak it,
// else the last one the user picked in a call or the system's.
function callChoice(): { language: string; voice: "female" | "male" } {
  const tags = callStatus?.languages.map((l) => l.tag) ?? [];
  const language = callLanguageFor(tags, [listeningLanguage(), recall("pr3.callLanguage"), navigator.language]);
  return { language, voice: recall("pr3.callVoice") === "male" ? "male" : "female" };
}

callVoice.addEventListener("change", () => remember("pr3.callVoice", callVoice.value));
followFiles("call-model", () => callStatus, (p) => { callStatus = { ...callStatus!, ...p }; }, () => renderCalls(), () => void refreshCalls().then(() => refreshSpeechPack()));

// The call screen, and the call under way.
const callScreen = find("#call-screen", HTMLElement);
const callTime = find("#call-time", HTMLParagraphElement);
const callState = find("#call-state", HTMLParagraphElement);
const callCaption = find("#call-caption", HTMLParagraphElement);
const callMute = find("#call-mute", HTMLButtonElement);
const callMuteLabel = find("#call-mute-label", HTMLSpanElement);
const callOutput = find("#call-output", HTMLSelectElement);
const callOutputLabel = find("#call-output-label", HTMLSpanElement);
const callSpeaks = find("#call-language", HTMLSelectElement);
const callSpeaksLabel = find("#call-language-label", HTMLSpanElement);
const callReturn = find("#call-return", HTMLButtonElement);
const callReturnTime = find("#call-return-time", HTMLSpanElement);

interface VoiceCall {
  generation?: number;
  state: "" | "Listening" | "Hearing you" | "Thinking" | "Replying" | "Speaking";
  /** When the call connected; null while it connects. */
  since: number | null;
  timer: number;
  duplex: boolean;
  muted: boolean;
  output: CallOutput;
  /** One of the languages calls speak. */
  language: string;
  privateRoute: "phone" | "bluetooth" | "headset";
  /** Chat events can arrive from the writer before the audio worker reports Heard. */
  heard: HTMLElement | null;
  reply: HTMLElement | null;
  replyText: string;
  question: string;
  canonical: boolean;
  pending: CallUpdate[];
  tools: ReturnType<typeof turnTools>;
  result?: Extract<TurnEvent, { type: "result" }>;
}
let voiceCall: VoiceCall | null = null;
let endingVoiceCall = false;

function renderCallButton(): void {
  const c = callStatus;
  callButton.hidden = !c?.offered || !c.available;
  callButton.disabled = searchFolder?.preparing === true || workbooks.pending || photoFiles.pending || endingVoiceCall || voiceCall !== null || note !== null || answering || storageLocked || attaching;
}

// "1:05", or "1:02:05" past an hour.
function callClock(since: number): string {
  const seconds = Math.max(0, Math.floor((Date.now() - since) / 1000));
  const [h, m, s] = [Math.floor(seconds / 3600), Math.floor(seconds / 60) % 60, seconds % 60];
  const two = (n: number) => String(n).padStart(2, "0");
  return h > 0 ? `${h}:${two(m)}:${two(s)}` : `${m}:${two(s)}`;
}

function renderCallTime(current: VoiceCall): void {
  const time = current.since === null ? "Connecting…" : callClock(current.since);
  callTime.textContent = time;
  callReturnTime.textContent = current.since === null ? "" : time;
}

function setCallState(current: VoiceCall, state: VoiceCall["state"]): void {
  current.state = state;
  callScreen.classList.toggle("hearing", !current.muted && state === "Hearing you");
  callScreen.classList.toggle("speaking", state === "Speaking");
  if (state === "Thinking") showWorking(callState, state);
  else callState.textContent = current.muted && (state === "Listening" || state === "Hearing you") ? "Mic muted" : state;
}

function renderCallMic(current: VoiceCall): void {
  callMute.setAttribute("aria-pressed", String(current.muted));
  callMute.title = current.muted ? "Unmute your microphone" : "Mute your microphone";
  callMuteLabel.textContent = current.muted ? "Unmute mic" : "Mute mic";
  if (current.state === "Listening" || current.state === "Hearing you") setCallState(current, current.state);
}

function renderCallOutput(current: VoiceCall): void {
  const phone = callOutput.querySelector<HTMLOptionElement>('option[value="phone"]');
  if (phone) phone.text = current.privateRoute === "bluetooth" ? "Bluetooth"
    : current.privateRoute === "headset" ? "Headset" : "In phone";
  callOutput.value = current.output;
  callOutputLabel.textContent = callOutput.selectedOptions[0]!.text;
  callOutput.parentElement!.dataset.output = current.output === "phone" ? current.privateRoute : current.output;
}

function callLanguageName(tag: string): string {
  return callStatus?.languages.find((l) => l.tag === tag)?.name ?? languageName(tag);
}

// Of the user's languages, those that are ready here. One calls do not speak is named, so
// it is no riddle why it cannot be picked.
function renderCallLanguage(current: VoiceCall): void {
  const { spoken, unspoken } = callLanguageChoices(callTags(), myLanguages, isReady, current.language);
  callSpeaks.replaceChildren(
    ...spoken.map((tag) => new Option(callLanguageName(tag), tag)),
    ...unspoken.map((tag) => {
      const off = new Option(`${languageName(tag)} (not in calls)`, tag);
      off.disabled = true;
      return off;
    }),
  );
  callSpeaks.value = current.language;
  callSpeaksLabel.textContent = callLanguageName(current.language);
}

function openCallSettings(): void {
  showSettings(true);
  openTab("voice");
  callsSection.scrollIntoView({ block: "start" });
  focusSettings(callsView.choices.querySelector("button") ?? undefined);
  announce("Download the call model to use PR3’s voice.");
}

// The model is downloaded in Settings first; the button takes the user there.
async function startVoiceCall(): Promise<void> {
  if (searchFolder?.preparing || endingVoiceCall || voiceCall || answering || storageLocked || attaching || workbooks.pending || photoFiles.pending) return;
  const c = callStatus;
  if (!c?.available) return;
  if (!c.installed) {
    openCallSettings();
    return;
  }
  if (note) return;
  replies.stop();
  const phone = document.body.classList.contains("android") || document.body.classList.contains("ios");
  if (phone && !callOutput.querySelector('option[value="phone"]')) {
    callOutput.add(new Option("In phone", "phone"), 0);
  }
  const { language, voice } = callChoice();
  const current: VoiceCall = {
    language, state: "", since: null, timer: 0, duplex: false, muted: false, output: phone ? "phone" : "speaker", privateRoute: "phone",
    heard: null, reply: null, replyText: "", question: "", canonical: false, pending: [],
    tools: turnTools(addToLog),
  };
  voiceCall = current;
  callMute.disabled = callOutput.disabled = callSpeaks.disabled = true;
  renderCallMic(current);
  renderCallOutput(current);
  renderCallLanguage(current);
  const wanted = listeningLanguage();
  showWords(callCaption, wanted && !callLanguage(callTags(), wanted)
    ? `Calls don't speak ${languageName(wanted)} yet, so this one is in ${callLanguageName(language)}.` : "");
  renderCallTime(current);
  setCallState(current, "");
  minimizeVoiceCall(false);
  setBusy(answering);
  const onEvent = new Channel<CallUpdate>();
  onEvent.onmessage = (update) => {
    if (voiceCall === current) onCallUpdate(current, update);
  };
  try {
    // Loads the model; the first time, the system asks for the microphone.
    await invoke("start_voice_call", {
      language, voice, onEvent, utcOffsetMinutes: -new Date().getTimezoneOffset(),
      researchControls: chatControls(true, [...attachments.keys()]),
    });
  } catch (err) {
    if (voiceCall === current) await endVoiceCall(`The call could not start: ${String(err)}`);
    return;
  }
}

function onCallUpdate(current: VoiceCall, update: CallUpdate): void {
  if (!current.heard && (update.type === "chat" || update.type === "chat_reply")) {
    current.pending.push(update);
    return;
  }
  switch (update.type) {
    case "hang_up":
      void endVoiceCall(undefined, true);
      break;
    case "chat": {
      const event = update.event;
      if (event.type === "task_opened") {
        currentTask = event.id;
        clearConversation(current.heard ?? undefined);
      } else if (event.type === "program") {
        current.tools.show(event);
      } else if (event.type === "tool") {
        current.tools.record(event);
      } else if (event.type === "approval") {
        minimizeVoiceCall(true);
        current.reply ??= show("assistant pending", "");
        showApproval(event.request, current.reply, event.sources);
      } else if (event.type === "result") {
        current.result = event;
        if (current.canonical && current.reply) addReplyResult(current.reply, event, current.question);
      }
      follow();
      break;
    }
    case "chat_reply": {
      const bubble = current.reply ??= show("assistant pending", "");
      current.canonical = true;
      bubble.classList.remove("pending");
      refreshKeptFindings();
      const spoken = presentReply(bubble, current.question, update.text, current.tools.steps);
      showWords(callCaption, spoken);
      keptFindings(bubble, update.text, currentTask);
      timed(bubble, Date.now(), undefined, spoken);
      if (current.result) addReplyResult(bubble, current.result, current.question);
      follow();
      break;
    }
    case "audio_route":
      current.privateRoute = update.private_route;
      if (current.output !== "mute") current.output = update.speaker ? "speaker" : "phone";
      renderCallOutput(current);
      break;
    case "connected":
      current.generation = update.generation;
      current.duplex = update.duplex;
      current.since = Date.now();
      callMute.disabled = callOutput.disabled = callSpeaks.disabled = false;
      current.timer = setInterval(() => renderCallTime(current), 1000);
      renderCallTime(current);
      announce(current.duplex ? "Connected. Talk any time, even over PR3." : "Connected. PR3 listens again once it has answered.");
      break;
    case "listening":
      setCallState(current, "Listening");
      break;
    case "hearing":
      setCallState(current, "Hearing you");
      break;
    case "thinking":
      setCallState(current, "Thinking");
      break;
    case "heard":
      // A noise with no words is not an exchange.
      if (!update.text) break;
      toEnd();
      current.heard = show("user", update.text);
      current.reply = null;
      current.replyText = "";
      current.question = update.text;
      showWords(callCaption, update.text);
      for (const event of current.pending.splice(0)) onCallUpdate(current, event);
      break;
    case "text":
      current.replyText += update.text;
      // A greeting or recognition prompt can arrive without a chat turn.
      // Speech formatting must never overwrite the full answer and citations.
      if (!current.canonical) {
        current.reply ??= show("assistant", "");
        current.reply.replaceChildren(markdown(current.replyText));
      }
      showWords(callCaption, current.replyText);
      if (current.output === "mute") setCallState(current, "Replying");
      follow();
      break;
    case "speaking":
      setCallState(current, current.output === "mute" ? "Replying" : "Speaking");
      break;
    case "answered":
      if (current.reply && !current.canonical && current.replyText && !current.reply.classList.contains("pending")) {
        timed(current.reply, Date.now(), undefined, plain(current.replyText));
      }
      current.tools.end(update.stopped);
      current.tools = turnTools(addToLog);
      current.pending.length = 0;
      current.canonical = false;
      delete current.result;
      if (current.reply?.classList.contains("pending")) current.reply.remove();
      current.heard = null;
      current.reply = null;
      current.replyText = "";
      setCallState(current, update.stopped ? "Listening" : "");
      break;
    case "not_saved":
      show("error", `This exchange is not kept in the chat: ${update.error}`);
      break;
    case "failed":
      void endVoiceCall(`The call ended: ${update.error}`);
      break;
  }
}

async function endVoiceCall(why?: string, alreadyEnded = false): Promise<void> {
  const ended = voiceCall;
  if (!ended) return;
  voiceCall = null;
  endingVoiceCall = true;
  clearInterval(ended.timer);
  ended.tools.end(true);
  if (ended.reply?.classList.contains("pending")) ended.reply.remove();
  callScreen.hidden = true;
  setCallState(ended, "");
  callReturn.hidden = true;
  setBusy(answering);
  callButton.focus();
  if (!alreadyEnded) await invoke("end_voice_call").catch(() => {});
  endingVoiceCall = false;
  setBusy(answering);
  refreshTaskAfterTurn();
  if (why) show("error", why);
  else announce(ended.since === null ? "Call cancelled." : `Call ended after ${callClock(ended.since)}.`);
}

// Back to the chat while the call goes on, or back to the call.
function minimizeVoiceCall(minimized: boolean): void {
  callScreen.hidden = minimized;
  callReturn.hidden = !minimized;
  (minimized ? callReturn : find("#call-end", HTMLButtonElement)).focus();
}

callButton.addEventListener("click", () => void startVoiceCall());
find("#call-end", HTMLButtonElement).addEventListener("click", () => void endVoiceCall());
find("#call-minimize", HTMLButtonElement).addEventListener("click", () => minimizeVoiceCall(true));
callReturn.addEventListener("click", () => minimizeVoiceCall(false));
callMute.addEventListener("click", async () => {
  const current = voiceCall;
  if (!current || current.since === null || callMute.disabled) return;
  const muted = !current.muted;
  callMute.disabled = true;
  try {
    await invoke("mute_voice_call", { muted });
    if (voiceCall !== current) return;
    current.muted = muted;
    renderCallMic(current);
    announce(muted ? "Microphone muted." : "Microphone on.");
  } catch (err) {
    if (voiceCall === current) announce(String(err));
  } finally {
    if (voiceCall === current) callMute.disabled = false;
  }
});

callOutput.addEventListener("change", async () => {
  const current = voiceCall;
  if (!current || current.since === null || callOutput.disabled) return;
  const selected = callOutput.value;
  if (selected !== "phone" && selected !== "speaker" && selected !== "mute") return;
  callOutput.disabled = true;
  try {
    await changeCallOutput(current.output, selected, {
      route: callOutput.querySelector('option[value="phone"]')
        ? on => invoke<boolean>("voice_call_loudspeaker", { on }) : null,
      mute: async muted => {
        if (voiceCall === current) await invoke("mute_voice_output", { muted });
      },
    });
    if (voiceCall !== current) return;
    current.output = selected;
    if (selected === "mute" && (current.state === "Speaking" || current.replyText)) {
      setCallState(current, "Replying");
    }
    announce(selected === "mute" ? "Call audio muted. Captions stay on."
      : selected === "speaker" ? "Speaker on."
      : current.privateRoute === "bluetooth" ? "Bluetooth audio."
      : current.privateRoute === "headset" ? "Headset audio." : "In phone.");
  } catch (err) {
    if (voiceCall === current) announce(String(err));
  } finally {
    if (voiceCall === current) {
      renderCallOutput(current);
      callOutput.disabled = false;
    }
  }
});

// The call goes on in the language picked, which is the default from now on.
callSpeaks.addEventListener("change", async () => {
  const current = voiceCall;
  if (current?.generation === undefined || callSpeaks.disabled) return;
  const language = callSpeaks.value;
  callSpeaks.disabled = true;
  try {
    await invoke("change_voice_call_language", { generation: current.generation, language });
    if (voiceCall !== current) return;
    current.language = language;
    remember("pr3.callLanguage", language);
    await listenAsInCall(language);
    if (voiceCall === current) announce(`This call is now in ${callLanguageName(language)}, your default language.`);
  } catch (err) {
    if (voiceCall === current) showWords(callCaption, String(err));
  } finally {
    if (voiceCall === current) {
      renderCallLanguage(current);
      callSpeaks.disabled = false;
    }
  }
});

window.__TAURI__.event.listen<DownloadProgress>("model-download", ({ payload: p }) => {
  if (!showing("models")) return;
  const shown = progressBars.get(p.id);
  if (p.done || !shown || p.waiting !== shown.waiting) {
    renderModels();
    return;
  }
  shown.bar.value = p.bytes;
  shown.text.textContent = progressText(p.bytes, p.size);
});

// Reading the web pages the user links (web.rs's WebInfo).
interface WebInfo {
  /** False when the config leaves reading out. */
  available: boolean;
  on: boolean;
}

type SearchProvider = "tavily" | "brave";
interface ResearchSettings { provider: SearchProvider; configured: boolean; web_enabled: boolean }
const searchProviderNames: Record<SearchProvider, string> = { tavily: "Tavily", brave: "Brave Search" };
const webPane = find("#web", HTMLElement);
let webRenderVersion = 0;

// Whether PR3 reads the pages the user links. Off, the model is told so when it tries.
async function renderWeb(problem?: string): Promise<void> {
  void renderResearchScope();
  const version = ++webRenderVersion;
  // Opening Settings and selecting its remembered tab can overlap. Do not leave
  // stale controls interactive or append results from an older refresh.
  for (const control of webPane.querySelectorAll<HTMLInputElement | HTMLSelectElement | HTMLButtonElement>("input, select, button")) control.disabled = true;
  let info: WebInfo;
  try {
    info = await invoke<WebInfo>("web_reading");
  } catch (err) {
    if (version === webRenderVersion) webPane.replaceChildren(el("p", String(err), "error-text"));
    return;
  }
  if (version !== webRenderVersion) return;
  webPane.replaceChildren(el("h2", "Web"));
  if (problem) webPane.append(el("p", problem, "error-text"));
  if (!info.available) {
    webPane.append(el("p", "Reading web pages is left out by pr3.toml.", "meta"));
    return;
  }
  const toggle = el("label", undefined, "toggle");
  const box = el("input");
  box.type = "checkbox";
  box.checked = info.on;
  box.addEventListener("change", () => {
    invoke("set_web_reading", { on: box.checked })
      .then(() => renderWeb())
      .catch((err) => renderWeb(String(err)));
  });
  toggle.append(box, el("span", "Allow web reading and research"));
  webPane.append(toggle, el("p", "Web can read public HTTPS links. Search sends your topic to the selected provider.", "meta"));
  try {
    const info = await invoke<ResearchSettings>("research_settings");
    if (version !== webRenderVersion) return;
    const provider = info.provider;
    const name = searchProviderNames[provider];
    const providerLabel = el("label", "Search provider", "field");
    const select = el("select"); select.id = "research-provider";
    for (const [value, label] of Object.entries(searchProviderNames)) {
      const option = el("option", label);
      option.value = value; select.append(option);
    }
    select.value = provider;
    providerLabel.append(select);
    webPane.append(providerLabel);
    const form = el("form");
    const controls = el("fieldset"); controls.className = "research-key-controls";
    const key = el("input"); key.type = "password"; key.autocomplete = "off"; key.maxLength = 512;
    key.placeholder = info.configured ? "Replace saved API key" : `${name} API key`;
    key.setAttribute("aria-label", `${name} API key`);
    const save = el("button", "Save key"); save.type = "submit";
    controls.append(key, save); form.append(controls);
    select.addEventListener("change", async () => {
      select.disabled = true; controls.disabled = true;
      try { await invoke("set_research_provider", { provider: select.value }); await renderWeb(); }
      catch (err) { await renderWeb(String(err)); }
    });
    form.addEventListener("submit", async event => {
      event.preventDefault(); if (!key.value.trim()) return;
      const value = key.value; key.value = ""; controls.disabled = true; select.disabled = true;
      try { await invoke("set_research_key", { provider, key: value }); await renderWeb(); }
      catch (err) { await renderWeb(String(err)); }
    });
    webPane.append(form, el("p", info.configured ? `${name} key saved on this device.` :
      "Without a key, only local files and links you supply are available.", "meta"));
    const help = el("details", undefined, "settings-help");
    help.append(el("summary", "Search access and billing"),
      el("p", provider === "tavily" ? "Basic search requires a free Tavily account and API key." : "Search requires a Brave Search API key."),
      el("p", "Your provider sets quotas and charges. Turn on Web in chat to allow searches in chat and calls."));
    webPane.append(help);
    if (info.configured) controls.append(makeButton("Remove key", async () => {
      if (!await confirmItemRemoval(`Remove ${name} key?`, "Automatic search with this provider will stop. Your documents and saved research remain.", "Remove")) return;
      controls.disabled = true; select.disabled = true;
      try { await invoke("set_research_key", { provider, key: "" }); await renderWeb(); }
      catch (err) { await renderWeb(String(err)); }
    }, "danger small"));
    await renderFindings(version);
  } catch (err) {
    if (version === webRenderVersion) webPane.append(el("p", String(err), "error-text"));
  }
}

// Checked quotations a later research task may cite with their dates (docs RFC-003).
interface FindingView { id: number; task: number; question: string; quote: string; url: string; title: string; captured_at: number; found_at: number }
function pageHost(url: string): string {
  try { return new URL(url).host; } catch { return url; }
}
async function renderFindings(version: number): Promise<void> {
  const findings = await invoke<FindingView[]>("research_findings", { task: null });
  if (version !== webRenderVersion) return;
  if (!findings.length) return;
  webPane.append(el("h3", `Research findings (${findings.length})`),
    el("p", "PR3 can cite saved quotes again. Deleting a thread removes its quotes.", "meta"));
  for (const f of findings) {
    const item = el("div", undefined, "item research-finding");
    item.dataset.finding = String(f.id);
    const quote = el("p", `“${clip(f.quote, 300)}”`);
    quote.dir = "auto";
    const asked = el("p", `Asked: ${clip(f.question, 140)}`, "meta");
    asked.dir = "auto";
    const choices = el("div", undefined, "choices");
    choices.append(
      makeButton("Open task", () => { closeSettings(); openTasks(f.task); }, "small"),
      makeButton("Forget", async () => {
        try { await invoke("forget_research_finding", { id: f.id }); refreshKeptFindings(); await renderWeb(); }
        catch (err) { await renderWeb(String(err)); }
      }, "small"),
    );
    item.append(quote, el("p", `${pageHost(f.url)} · page saved ${new Date(f.captured_at).toLocaleDateString()}`, "meta"), asked, choices);
    webPane.append(item);
  }
  webPane.append(makeButton("Forget all findings", async () => {
    if (!await confirmItemRemoval("Forget all research findings?", "Later research will search again instead of citing them. Your tasks, their chats and saved sources stay.", "Forget all")) return;
    try { await invoke("forget_research_findings", { task: null }); refreshKeptFindings(); await renderWeb(); }
    catch (err) { await renderWeb(String(err)); }
  }, "danger small"));
}

// Under the newest report of a task: what its research kept for later questions. One
// line per task; the conversation and a task's page each show their own.
const keptFindingsLines = new Map<number, HTMLElement>();
function keptFindings(into: HTMLElement, raw: string, taskId: number | null): void {
  if (taskId === null || !researchCitationIds(raw).some(id => id.startsWith("research:"))) return;
  const earlier = keptFindingsLines.get(taskId);
  if (earlier && earlier.closest("#log, #tasks") === into.closest("#log, #tasks")) earlier.remove();
  const line = el("p", undefined, "meta research-kept");
  line.dataset.task = String(taskId);
  keptFindingsLines.set(taskId, line);
  into.append(line);
  void showKeptFindings(line, taskId);
}
async function showKeptFindings(line: HTMLElement, taskId: number): Promise<void> {
  let found: FindingView[];
  try { found = await invoke<FindingView[]>("research_findings", { task: taskId }); }
  catch { line.remove(); return; }
  if (found.length === 0) { line.remove(); return; }
  line.replaceChildren(
    document.createTextNode(`Kept for later questions: ${found.length === 1 ? "1 finding" : `${found.length} findings`} · `),
    makeButton("Forget", async () => {
      try { await invoke("forget_research_findings", { task: taskId }); line.remove(); }
      catch (err) { line.replaceChildren(el("span", String(err), "error-text")); }
    }, "link"),
  );
}
/** Findings withdrawn or forgotten elsewhere (Settings, what the user told PR3) leave
 *  the lines that counted them. */
function refreshKeptFindings(): void {
  for (const line of document.querySelectorAll<HTMLElement>(".research-kept[data-task]")) {
    void showKeptFindings(line, Number(line.dataset.task));
  }
}

const documentsPane = find("#documents", HTMLElement);
interface LocalDocument { id: number; name: string; bytes: number; archived: boolean; has_fingerprint: boolean }
// A file just added, and what is missing from it, if anything.
interface ImportedDocument extends LocalDocument { notice: string | null }
interface DocumentPassage { page?: number | null; source: string; document: number; name: string; first_line: number; last_line: number; text: string }
function passageNode(hit: DocumentPassage): HTMLElement {
  const card = el("article", undefined, "document-passage");
  card.append(el("h3", `${hit.name} · ${hit.page ? `page ${hit.page}, ` : ""}lines ${hit.first_line}–${hit.last_line}`), el("pre", hit.text));
  return card;
}
function researchCitationIds(text: string): string[] {
  const quotes = documentQuotes(text);
  if (quotes) return [...new Set(quotes.map(q => q.source))];
  if (!/^(Research findings|All \d+ documents open with|Documents and their opening lines|These (are byte-for-byte duplicates|files differ)|The complete extracted text|From your documents)/.test(text)) return [];
  return [...new Set(text.match(/(?:document:[1-9][0-9]*:[1-9][0-9]*|research:[1-9][0-9]*:[0-9a-f]{32}:[1-9][0-9]*):[0-9a-f]{32}/g) ?? [])];
}
function sourceDisplay(text: string): string {
  // Keep immutable identifiers in storage and inspection; readable references in chat.
  for (const [i, source] of researchCitationIds(text).entries()) text = text.split(`[${source}]`).join(`[${i + 1}]`);
  return text;
}
// Present the same answer in the chat, in history and through speech.
function presentReply(into: HTMLElement, question: string, raw: string, steps: HTMLElement[]): string {
  const quotes = documentQuotes(raw);
  if (quotes) {
    into.replaceChildren();
    const sources = researchCitationIds(raw);
    for (const quote of quotes) {
      const body = el("p", quote.text);
      body.dir = "auto";
      into.append(body, el("div", `${quote.location} [${sources.indexOf(quote.source) + 1}]`, "meta"));
    }
    documentSources(into, raw);
    return quotes.map(q => q.text).join("\n");
  }
  const report = researchReplyText(raw);
  const short = researchAnswer(question, report);
  const full = sourceDisplay(report);
  if (!short) {
    into.replaceChildren(markdown(full));
    documentSources(into, raw);
    return plain(full);
  }
  into.replaceChildren();
  const ids = researchCitationIds(raw);
  for (const paragraph of short.paragraphs) {
    const refs = paragraph.sources.map(source => `[${ids.indexOf(source) + 1}]`).join(" ");
    const line = el("p", `${shownNumerals(paragraph.text)} ${refs}`);
    line.dir = "auto";
    into.append(line);
  }
  for (const line of short.caveats) into.append(el("p", line));
  const details = el("details", undefined, "chat-source");
  details.append(el("summary", "Research details"), ...steps, markdown(full));
  documentSources(details, raw);
  into.append(details);
  return [...short.paragraphs.map(p => p.text), ...short.caveats].join("\n");
}

function sourcePreview(label: string, load: () => Promise<Node[]>): HTMLDetailsElement {
  const details = el("details", undefined, "chat-source");
  const summary = el("summary", `View source ${label}`);
  details.append(summary);
  details.addEventListener("toggle", async () => {
    // Reopening checks that the source is still available.
    details.querySelector(".source-body")?.remove();
    if (!details.open) return;
    const body = el("div", "Loading source…", "source-body");
    details.append(body);
    try { body.replaceChildren(...await load()); }
    catch (err) { body.replaceChildren(el("p", String(err), "error-text")); }
  });
  return details;
}

// Only a source cited in brackets gets View source: the host withholds a reply that cites
// one it did not check, but a reply may still name one in passing.
function cited(text: string, pattern: string): string[] {
  return [...new Set([...text.matchAll(new RegExp(`\\[(${pattern})\\]`, "g"))].map((m) => m[1] ?? ""))];
}
function documentSources(into: HTMLElement, text: string): void {
  const references = researchCitationIds(text);
  const label = (source: string, fallback: string) => {
    const index = references.indexOf(source);
    return index < 0 ? fallback : String(index + 1);
  };
  const quoted = documentQuotes(text);
  const ids = quoted ? references : cited(text, "document:[1-9][0-9]*:[1-9][0-9]*:[0-9a-f]{32}").slice(0, 12);
  for (const source of ids) {
    into.append(sourcePreview(label(source, source.split(":").slice(0, 3).join(":")), async () => [
      passageNode(await invoke<DocumentPassage>("document_source", { source })),
    ]));
  }
  if (quoted) return;
  const researchIds = cited(text, "research:[1-9][0-9]*:[0-9a-f]{32}:[1-9][0-9]*:[0-9a-f]{32}").slice(0, 8);
  for (const [i, source] of researchIds.entries()) {
    into.append(sourcePreview(label(source, String(i + 1)), async () => {
      const evidence = await invoke<{ title: string; location: string; text: string; captured_at: number }>("research_source", { source });
      return [el("h3", evidence.title), el("p", evidence.location), el("p", `Saved ${new Date(evidence.captured_at).toLocaleString()}`, "meta"), el("pre", evidence.text)];
    }));
  }
}

const messageSources = find("#message-sources", HTMLDetailsElement);
const researchOnline = find("#research-online", HTMLInputElement);
const researchWebsites = find("#research-websites", HTMLInputElement);
let researchScopeVersion = 0;
let savedChatScope: string[] = [];
async function renderResearchScope(): Promise<void> {
  const version = ++researchScopeVersion;
  const scope = find("#research-scope", HTMLElement);
  find("#chat-sources", HTMLDetailsElement).hidden = !researchOnline.checked;
  const ability = abilitySelect.value && abilitySelect.selectedOptions[0]?.textContent;
  scope.textContent = searchFolder ? "Selected folder only" : ability ? `${ability} · without Web or documents` : workbooks.pending ? "Workbook · on device" : photoFiles.pending ? "Photos · on device" : attachments.size ? "Attached files · local search" : researchOnline.checked ? "Checking web access…" : savedChatScope.length ? "Saved sources only" : "Local documents";
  messageSources.classList.toggle("online", researchOnline.checked);
  scope.title = "Ask naturally in this chat. Saved sources stay with the current task.";
  if (!researchOnline.checked) return;
  try {
    const info = await invoke<ResearchSettings>("research_settings");
    if (version !== researchScopeVersion) return;
    scope.textContent = !info.web_enabled ? "Web is off in Settings"
      : info.configured ? searchProviderNames[info.provider] : `No ${searchProviderNames[info.provider]} key — links only`;
    scope.title = !info.web_enabled ? "Enable web access in Settings → Web. Saved sources remain available."
      : "Research may send this message and your selected websites to the search provider. Local document text is not added to the search query.";
  } catch {
    if (version === researchScopeVersion) scope.textContent = "Check Settings → Web";
  }
}
researchOnline.addEventListener("change", () => { void renderResearchScope(); });
async function synchronizeChatScope(reset = false): Promise<void> {
  if (reset) {
    removeSearchFolder();
    researchOnline.checked = false;
    researchWebsites.value = "";
    savedChatScope = [];
    find("#chat-sources", HTMLDetailsElement).open = false;
    setAbility("");
    void renderResearchScope();
    folder = null;
    renderFolder();
  }
  void refreshFolder();
  const task = currentTask, value = researchWebsites.value;
  if (reset && task !== null) {
    void invoke<string | null>("chat_ability").catch(() => null).then((used) => {
      if (used && !searchFolder && currentTask === task && !chatAbility) setAbility(used);
    });
  }
  try {
    const websites = await invoke<string[]>("chat_scope");
    if (currentTask === task) {
      savedChatScope = websites;
      if (websites.length && researchWebsites.value === value) researchWebsites.value = websites.join(", ");
      void renderResearchScope();
    }
  } catch { /* Locked storage does not grant web access or reset saved scope. */ }
}

// The native importer accepts one chunk stream at a time, across both pickers.
let importQueue: Promise<unknown> = Promise.resolve();
function importSelectedFile(file: File, status: HTMLElement, signal: AbortSignal): Promise<ImportedDocument> {
  const progress = preparingData(status);
  const next = importQueue.then(() => sendChunks<ImportedDocument>(file, "import_document_chunk",
    {name: file.name}, signal, progress));
  importQueue = next.catch(() => {});
  return next;
}

async function sendChunks<T>(file: Blob, command: string, args: Record<string, unknown>, signal?: AbortSignal, progress?: (page: number, total: number) => void): Promise<T> {
  if (file.size > 64 * 1024 * 1024) throw new Error("Maximum file size is 64 MiB");
  const key = Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-");
  const step = 192 * 1024;
  let reader: FileReader | undefined;
  const cancel = () => {
    reader?.abort();
    void invoke("cancel_document_import", {key}).catch(() => {});
  };
  signal?.throwIfAborted();
  signal?.addEventListener("abort", cancel, {once:true});
  let unlisten: (() => void) | undefined;
  try {
    if (progress && /\.pdf$/i.test(String(args.name))) {
      unlisten = await window.__TAURI__.event.listen<[string, number, number]>("pdf-progress", ({payload: [id, page, total]}) => {
        if (id === key && !signal?.aborted) progress(page, total);
      });
    }
    for (let offset = 0; offset < file.size || offset === 0; offset += step) {
      signal?.throwIfAborted();
      const chunk = await new Promise<string>((resolve, reject) => {
        const part = reader = new FileReader();
        part.onload = () => resolve(String(part.result).split(",")[1] ?? "");
        part.onerror = () => reject(part.error);
        part.onabort = () => reject(new Error("Import stopped"));
        part.readAsDataURL(file.slice(offset, offset + step));
      });
      signal?.throwIfAborted();
      const doc = await invoke<T | null>(command, {...args, key, offset, total: file.size, chunk});
      if (doc) return doc;
    }
    throw new Error("Import did not finish.");
  } catch (err) {
    await invoke("cancel_document_import", {key}).catch(() => {});
    throw err;
  } finally {
    unlisten?.();
    signal?.removeEventListener("abort", cancel);
  }
}
const openPhotos = photosToExcel({
  scan: ({gray, width, height}, signal) => {
    const next = importQueue.then(() => sendChunks<Grid>(new Blob([gray.slice()]), "scan_photo_chunk", {width, height}, signal));
    importQueue = next.catch(() => {});
    return next;
  },
  save: (rows, numbers) => invoke<string | null>("export_photos", {rows, numbers}),
});
function attachmentChanged(): void {
  // A recording belongs to the files selected when the hold started.
  // This also discards a late transcript while stop_listening is pending.
  cancelHold();
  setBusy(answering);
  void renderResearchScope();
}
const photoFiles = photoQueue(openPhotos, attachmentChanged);
const workbooks = workbookQueue({
  modelsShortcut: () => modelsShortcut(openModels),
  message: show,
  analyze: (file, query, signal) => {
    const next = importQueue.then(() => sendChunks<WorkbookAnswer>(file, "analyze_workbook_chunk", {query}, signal));
    importQueue = next.catch(() => {});
    return next;
  },
  save: rows => invoke<string | null>("export_analysis", {rows}),
  revise: async (file, edits) => {
    const next = importQueue.then(() => sendChunks<{saved: string | null}>(file, "revise_workbook_chunk", {edits}));
    importQueue = next.catch(() => {});
    return (await next).saved;
  },
}, attachmentChanged);

const selectedDocuments = new Map<number, string>();
const attachments = new Map<number, string>();
const attachButton = find("#attach-file", HTMLButtonElement);
const attachPicker = find("#attachment-picker", HTMLInputElement);
const attachStatus = find("#attach-status", HTMLElement);
let attaching = false;
let importController: AbortController | null = null;

function drawChips(into: HTMLElement, files: Map<number, string>, changed: () => void): void {
  into.replaceChildren();
  for (const [id, name] of files) {
    const chip = makeButton(name + " ×", () => { files.delete(id); changed(); }, "file-chip");
    chip.setAttribute("aria-label", `Deselect ${name}`);
    into.append(chip);
  }
}
function drawAttachments(): void {
  const chips = find("#attachments", HTMLElement);
  drawChips(chips, attachments, drawAttachments);
  if (searchFolder) {
    const { label, preparing } = searchFolder;
    const chip = makeButton(preparing ? "Preparing data… ×" : `Folder · ${label} ×`, removeSearchFolder, "file-chip");
    chip.setAttribute("aria-label", preparing ? "Cancel folder search" : `Stop accessing ${label}`);
    chips.append(chip);
  }
  attachmentChanged();
}

const attachOptions = find("#attach-options", HTMLElement);
const selectFile = find("#select-file", HTMLButtonElement);
const selectFolder = find("#select-folder", HTMLButtonElement);
let searchFolder: {key: string; label: string; preparing: boolean} | null = null;

const pairedOption = find("#paired-embedding-option", HTMLLabelElement);
const pairedSearch = find("#paired-embedding", HTMLInputElement);
let optionVersion = 0;
function showAttachOptions(open: boolean): void {
  const version = ++optionVersion;
  if (open) {
    pairedOption.hidden = true;
    pairedSearch.checked = false;
    pairedSearch.value = "";
    void invoke<EmbeddingStatus>("folder_embeddings").then(({peer}) => {
      if (version !== optionVersion || !peer || selectFolder.disabled) return;
      pairedSearch.value = peer.id;
      pairedOption.replaceChildren(pairedSearch,
        "Send folder text, image previews, video frames and queries to " + peer.name + " for this search");
      pairedOption.hidden = false;
    }).catch(() => { /* Native search remains available. */ });
  }
  attachOptions.hidden = !open;
  attachButton.setAttribute("aria-expanded", String(open));
  if (open) {
    messageSources.open = false;
    selectFolder.disabled = !!attachments.size || workbooks.pending || photoFiles.pending;
    selectFile.focus();
  }
}
attachButton.addEventListener("click", () => showAttachOptions(!!attachOptions.hidden));
document.addEventListener("click", event => {
  if (!attachOptions.hidden && event.target instanceof Node && !attachButton.contains(event.target) && !attachOptions.contains(event.target)) showAttachOptions(false);
});
form.addEventListener("keydown", event => {
  if (event.key === "Escape" && !attachOptions.hidden) {
    showAttachOptions(false);
    attachButton.focus();
    event.preventDefault();
  }
});
selectFile.addEventListener("click", () => { showAttachOptions(false); attachPicker.click(); });
selectFolder.addEventListener("click", () => {
  const peer = !attachOptions.hidden && !pairedOption.hidden && pairedSearch.checked ? pairedSearch.value : null;
  void chooseSearchFolder(peer);
});

function removeSearchFolder(): void {
  if (!searchFolder) return;
  const {key} = searchFolder;
  searchFolder = null;
  attachStatus.textContent = "";
  drawAttachments();
  void invoke("forget_document_folder", {key}).catch(err => { attachStatus.textContent = String(err); });
}

interface FolderInfo {
  label: string;
  embeddings: number;
  fallback: boolean;
  progress: {indexed: number; skipped: number; errors: number; message: string};
}
async function chooseSearchFolder(embeddingPeer: string | null = null): Promise<void> {
  showAttachOptions(false);
  if (attachButton.disabled || attachments.size || workbooks.pending || photoFiles.pending) {
    attachStatus.textContent = "Remove the current attachment or ability before selecting a folder.";
    return;
  }
  if (savedChatScope.length) {
    attachStatus.textContent = "Start a new thread to search outside the saved websites.";
    return;
  }
  const selection = {key: crypto.getRandomValues(new Uint32Array(4)).join("-"), label: "", preparing: true};
  searchFolder = selection;
  attachStatus.textContent = "";
  drawAttachments();
  try {
    const info = await invoke<FolderInfo | null>("choose_document_folder", {key: selection.key, embeddingPeer});
    if (searchFolder !== selection) {
      if (info) await invoke("forget_document_folder", {key: selection.key});
      return;
    }
    if (!info) { searchFolder = null; return; }
    researchOnline.checked = false;
    researchWebsites.value = "";
    setDeepWork(false);
    selection.label = info.label.split(/[\\/]/).filter(Boolean).pop() ?? info.label;
    if (!info.fallback && info.embeddings) selection.label += embeddingPeer ? " · Paired Qwen" : " · Qwen";
    selection.preparing = false;
    const {indexed, skipped, errors, message} = info.progress;
    attachStatus.textContent = [
      `${indexed} file${indexed === 1 ? "" : "s"}`,
      info.fallback && "Qwen unavailable. Using native search.",
      skipped && `${skipped} skipped`,
      errors && `${errors} unreadable. ${message}`,
    ].filter(Boolean).join(" · ");
  } catch (err) {
    if (searchFolder !== selection) return;
    searchFolder = null;
    attachStatus.textContent = String(err);
  } finally {
    drawAttachments();
    if (!form.hidden && !searchFolder?.preparing && !note) input.focus();
  }
}
attachPicker.addEventListener("change", () => {
  const files = Array.from(attachPicker.files ?? []);
  attachPicker.value = "";
  void attachFiles(files);
});
async function attachFiles(files: File[]): Promise<void> {
  if (!files.length || attachButton.disabled || attaching || answering || voiceCall || endingVoiceCall) return;
  if (workbooks.pending || files.some(isWorkbook)) {
    researchOnline.checked = false;
    attachStatus.textContent = "";
    workbooks.attach(files, attachments.size > 0 || photoFiles.pending);
    return;
  }
  if (photoFiles.pending || files.some(isPhoto)) {
    if (attachments.size || !files.every(isPhoto)) {
      attachStatus.textContent = "Choose photos separately from documents for Photos to Excel.";
      return;
    }
    attachStatus.textContent = "";
    researchOnline.checked = false;
    photoFiles.attach(files);
    return;
  }
  if (files.length + attachments.size > 12) { attachStatus.textContent = "Attach up to 12 files."; return; }
  attaching = true;
  const controller = new AbortController();
  importController = controller;
  setBusy(answering);
  const messages: string[] = [];
  try {
    for (const file of files) {
      if (controller.signal.aborted) break;
      try {
        const doc = await importSelectedFile(file, attachStatus, controller.signal);
        attachments.set(doc.id, doc.name);
        if (doc.notice) messages.push(`${file.name}: ${doc.notice}`);
        researchOnline.checked = false;
      } catch (err) {
        if (!controller.signal.aborted) messages.push(`${file.name}: ${String(err)}`);
      }
    }
  } finally {
    importController = null;
    attaching = false;
    attachStatus.textContent = messages.join(" · ");
    drawAttachments();
  }
}

let libraryDrop: (() => FileDrop | undefined) | undefined;
fileDrops(() => {
  if (storageLocked) return;
  if (!tasksSection.hidden && !taskList.hidden && savedFiles.open) return libraryDrop?.();
  if (!settings.hidden || !tasksSection.hidden || attachButton.disabled) return;
  return {
    label: "Drop to attach",
    add: attachFiles,
    error: message => { attachStatus.textContent = message; },
  };
});

const savedFiles = find("#saved-files", HTMLDetailsElement);
savedFiles.addEventListener("toggle", () => {
  if (savedFiles.open && !documentsPane.childElementCount) void renderDocuments();
});
async function renderDocuments(): Promise<void> {
  documentsPane.replaceChildren(el("h2", "Files"));
  const status = el("p", "", "meta"); status.setAttribute("role", "status");
  const picker = el("input"); picker.type = "file"; picker.multiple = true;
  picker.setAttribute("aria-label", "Add documents");
  let importing: AbortController | undefined;
  const stopImport = makeButton("Stop", () => importing?.abort(), "secondary");
  stopImport.hidden = true;
  picker.addEventListener("change", () => void addDocuments(Array.from(picker.files ?? [])));
  libraryDrop = () => !picker.isConnected || picker.disabled ? undefined : {
    label: "Drop to add to Files",
    add: addDocuments,
    error: message => { status.textContent = message; },
  };
  async function addDocuments(files: File[]): Promise<void> {
    if (!files.length || picker.disabled) return;
    picker.disabled = true;
    const messages: string[] = [];
    importing = new AbortController();
    stopImport.hidden = false;
    for (const file of files) {
      if (importing.signal.aborted) break;
      try {
        const {notice} = await importSelectedFile(file, status, importing.signal);
        messages.push(`Added ${file.name}.${notice ? ` ${notice}` : ""}`);
      }
      catch (err) { messages.push(`${file.name}: ${String(err)}`); }
    }
    stopImport.hidden = true;
    status.textContent = importing.signal.aborted ? "Import stopped" : messages.join(" ");
    picker.disabled = false; picker.value = "";
    if (picker.isConnected && submitted) await refresh();
  }
  const search = el("form", undefined, "document-search");
  const query = el("input"); query.type = "search"; query.placeholder = "Search filenames or contents"; query.setAttribute("aria-label", "Search documents"); query.maxLength = 512;
  const submit = el("button", "Search"); submit.type = "submit";
  const answer = makeButton("Ask PR3", async () => {
    if (!query.value.trim() || answering || attaching) return;
    if (searchFolder) {
      status.textContent = "Remove the folder in chat before asking about saved files.";
      return;
    }
    showTasks(false);
    await send(`Search my documents: ${query.value.trim()}`, undefined, [...selectedDocuments.keys()]);
  }, "secondary");
  const results = el("div"); results.id = "file-results"; results.setAttribute("aria-live", "polite");
  const selection = el("div", undefined, "file-chips");
  function drawSelection(): void {
    drawChips(selection, selectedDocuments, drawSelection);
    for (const pick of results.querySelectorAll<HTMLInputElement>("input[data-id]")) pick.checked = selectedDocuments.has(Number(pick.dataset.id));
  }
  let version = 0;
  let submitted = "";
  async function refresh(): Promise<void> {
    const request = ++version;
    if (!submitted) { results.replaceChildren(); return; }
    try {
      const matches = await invoke<{files: LocalDocument[]; passages: DocumentPassage[]}>("find_files", {query: submitted});
      if (request !== version || !results.isConnected) return;
      results.replaceChildren();
      for (const doc of matches.files) {
        const group = el("section");
        const row = el("div", undefined, "document-row");
        const pick = el("input"); pick.type = "checkbox"; pick.disabled = doc.archived; pick.dataset.id = String(doc.id);
        pick.setAttribute("aria-label", `Select ${doc.name}`);
        pick.onchange = () => {
          if (pick.checked && selectedDocuments.size >= 12) {
            pick.checked = false; status.textContent = "Select up to 12 files."; return;
          }
          if (pick.checked) selectedDocuments.set(doc.id, doc.name); else selectedDocuments.delete(doc.id);
          drawSelection();
        };
        const remove = makeButton("Remove", async () => {
          if (answering || !(await confirmItemRemoval("Remove document?", `Remove ${doc.name} and PR3 conversations that used it, including follow-ups? Your original file stays on disk.`, "Remove"))) return;
          remove.disabled = true;
          try {
            await invoke("remove_document", {id: doc.id});
            selectedDocuments.delete(doc.id); attachments.delete(doc.id);
            drawAttachments(); drawSelection();
            workbooks.clear(); log.replaceChildren(); currentTask = null; await restoreConversation();
            refreshTaskAfterTurn();
            await refresh();
          } catch (err) { status.textContent = String(err); remove.disabled = false; }
        }, "danger small");
        remove.disabled = answering;
        row.append(pick, el("span", `${doc.name} · ${Math.ceil(doc.bytes/1024)} KiB${doc.archived ? " · archived" : ""}${doc.has_fingerprint ? "" : " · older import, no fingerprint"}`), remove);
        group.append(row, ...matches.passages.filter(hit => hit.document === doc.id).map(passageNode));
        results.append(group);
      }
      if (!matches.files.length) results.append(el("p", "No matching files.", "meta"));
      drawSelection();
    } catch (err) { if (request === version) results.replaceChildren(el("p", String(err), "error-text")); }
  }
  query.addEventListener("input", () => { submitted = ""; version++; results.replaceChildren(); });
  search.addEventListener("submit", event => { event.preventDefault(); submitted = query.value.trim(); void refresh(); });
  search.append(query, submit, answer);
  drawSelection();
  documentsPane.append(search, selection, results, picker, stopImport, status);
}

const settings = find("#settings", HTMLElement);
const settingsButton = find("#settings-button", HTMLButtonElement);
const settingsHome = find("#settings-home", HTMLElement);
const settingsBack = find("#settings-back", HTMLButtonElement);
const tabs = [...settingsHome.querySelectorAll<HTMLButtonElement>("[data-tab]")];
const themes = [...settings.querySelectorAll<HTMLInputElement>("[name=theme]")];
const appearance = matchMedia("(prefers-color-scheme: dark)");
function applyTheme(): void {
  const choice = themes.find(option => option.checked)?.value;
  const dark = choice === "dark" || (choice === "system" && appearance.matches);
  document.documentElement.dataset.palette = dark ? "dark" : "white";
  window.PR3SystemBars?.postMessage(dark ? "dark" : "white");
}
function syncNativeTheme(): void {
  if (!["macos", "windows", "linux"].some(os => document.body.classList.contains(os))) return;
  const theme = themes.find(option => option.checked)?.value;
  void window.__TAURI__.app.setTheme(theme === "dark" ? "dark" : theme === "white" ? "light" : null)
    .catch(() => { /* The webview palette also works on desktops without theme support. */ });
}
// Use the webview cache for the first paint and upgrades from earlier versions.
let themeChanged = false;
let themeWrite = Promise.resolve();
const savedTheme = themes.find(option => option.value === recall("pr3.theme"));
if (savedTheme) savedTheme.checked = true;
applyTheme();
appearance.addEventListener("change", applyTheme);
for (const option of themes) option.addEventListener("change", () => {
  themeChanged = true;
  remember("pr3.theme", option.value);
  themeWrite = themeWrite.then(() => invoke<void>("save_theme", { theme: option.value }))
    .catch(() => { show("error", "Could not save the theme to the app data folder."); });
  applyTheme();
  syncNativeTheme();
});
const TABS = ["theme", "models", "abilities", "voice", "memory", "devices", "web", "storage", "licences"] as const;
type Tab = (typeof TABS)[number];
const isTab = (name: string | null | undefined): name is Tab => TABS.some((t) => t === name);
const panes: Record<Tab, HTMLElement> = {
  theme: find("#theme", HTMLElement),
  models: modelsPane,
  abilities: find("#abilities", HTMLElement),
  voice: find("#voice", HTMLElement),
  memory: memoryPanel,
  devices: panel,
  web: webPane,
  storage: find("#storage", HTMLElement),
  licences: find("#licences", HTMLElement),
};
renderLicences(panes.licences, "native");
let tab: Tab | null = null;

function showing(name: Tab): boolean {
  return !settings.hidden && tab === name;
}

function openTab(name: Tab | null): void {
  tab = name;
  settingsHome.hidden = name !== null;
  settingsBack.hidden = name === null;
  find("#settings-heading", HTMLElement).hidden = name !== null;
  settings.classList.toggle("detail", name !== null);
  for (const t of TABS) panes[t].hidden = t !== name;
  clearInterval(pairingTimer);
  if (name === "models") renderModels();
  else if (name === "abilities") { renderAbilities(); void refreshAbilities(); }
  else if (name === "memory") renderMemory();
  else if (name === "devices") renderDevices();
  else if (name === "web") renderWeb();
  else if (name === "storage") void renderStorage();
}

interface StorageInfo { encrypted: boolean; can_show_recovery_code: boolean; locked: boolean; problem: string | null }
const recoveryDialog = find("#recovery-code-dialog", HTMLDialogElement);
const recoveryText = find("#recovery-code", HTMLTextAreaElement);
recoveryDialog.addEventListener("close", () => { recoveryText.value = ""; });
recoveryDialog.addEventListener("click", ({ target }) => { if (target === recoveryDialog) recoveryDialog.close(); });
document.addEventListener("visibilitychange", () => {
  if (document.hidden) { recoveryText.value = ""; recoveryDialog.close(); }
});
find("#storage-open", HTMLButtonElement).addEventListener("click", () => {
  showSettings(true); openTab("storage"); focusSettings(settingsBack);
});

async function refreshStorage(): Promise<StorageInfo> {
  let info: StorageInfo;
  try { info = await invoke<StorageInfo>("storage_info"); }
  catch { info = { encrypted: false, can_show_recovery_code: false, locked: true, problem: "Storage status is unavailable. Close and reopen PR3 to retry." }; }
  storageLocked = info.locked;
  if (storageLocked && workbooks.pending) workbooks.clear();
  find("#storage-warning", HTMLElement).hidden = !info.locked;
  setBusy(answering);
  return info;
}

// What PR3 did on this device, in its own words and numbers (event_log.rs).
function logSection(): HTMLElement {
  const section = el("section", undefined, "item");
  const title = el("h3", "PR3’s log", "name");
  title.id = "log-title";
  section.setAttribute("aria-labelledby", title.id);
  const status = el("p", undefined, "meta");
  status.setAttribute("role", "status");
  const shown = el("details");
  const text = el("pre", undefined, "event-log");
  text.tabIndex = 0;
  shown.append(el("summary", "Show the latest"), text);
  const load = async () => {
    text.textContent = await invoke<string>("read_log").then((log) => log || "Nothing yet.", String);
    text.scrollTop = text.scrollHeight;
  };
  shown.addEventListener("toggle", () => { if (shown.open) void load(); });
  const choices = el("div", undefined, "choices");
  choices.append(
    makeButton("Share log", () => {
      void invoke<string | null>("share_log").then((said) => { status.textContent = said ?? ""; }, (err) => { status.textContent = String(err); });
    }, "secondary small"),
    makeButton("Delete log", () => {
      void invoke("delete_log").then(() => { status.textContent = "Deleted."; if (shown.open) void load(); }, (err) => { status.textContent = String(err); });
    }, "secondary small"),
  );
  section.append(title,
    el("p", "Times, memory and faults, to find out why PR3 stopped. Never what you say, write or keep. It stays on this device unless you share it, and takes at most 3 MB.", "meta"),
    shown, choices, status);
  return section;
}

let storageRender = 0;
async function renderStorage(): Promise<void> {
  const generation = ++storageRender;
  const pane = panes.storage;
  pane.replaceChildren(el("h2", "Storage"));
  const info = await refreshStorage();
  if (generation !== storageRender || !showing("storage")) return;
  pane.append(el("p", info.encrypted ? "Memories and chats are encrypted on this device." :
    info.locked ? "Saved data is locked and unchanged." : "This test session uses synthetic data.", "meta"));
  if (info.problem) pane.append(el("p", info.problem, "error-text"));
  if (info.encrypted && !info.can_show_recovery_code) {
    pane.append(el("p", "Keep your desktop keyring. Device authentication is unavailable, so the recovery code can’t be shown.", "meta"));
  } else if (info.encrypted) {
    const status = el("p", undefined, "meta");
    const showCode = makeButton("Show recovery code", () => {
      showCode.disabled = true;
      void invoke<string>("storage_recovery_code").then((code) => {
        if (document.hidden || !showing("storage")) return;
        recoveryText.value = code;
        recoveryDialog.showModal();
      }).catch((err) => { status.textContent = String(err); })
        .finally(() => { showCode.disabled = false; });
    }, "secondary");
    pane.append(showCode, status);
  } else if (info.locked) {
    pane.append(el("p", "Unlock your device and reopen PR3. If the key is missing, enter your recovery code.", "meta"));
    const form = el("form");
    const label = el("label", "Recovery code", "field");
    const code = el("input"); code.type = "password"; code.autocomplete = "off"; code.spellcheck = false;
    code.required = true; code.maxLength = 128; code.setAttribute("aria-label", "Recovery code");
    label.append(code);
    const submit = el("button", "Recover access"); submit.type = "submit";
    const status = el("p", undefined, "meta"); status.setAttribute("role", "status");
    form.append(label, submit, status);
    form.addEventListener("submit", (event) => {
      event.preventDefault(); submit.disabled = true;
      const value = code.value; code.value = "";
      void invoke<void>("recover_storage", { code: value }).then(() => {
        status.textContent = "Your recovery key was saved. Close and reopen PR3 to unlock your data.";
        code.disabled = true;
      }).catch((err) => { status.textContent = String(err); submit.disabled = false; });
    });
    pane.append(form);
  }
  pane.append(logSection());
}

// Focuses `target` now and again once the opening click is over: a scripted
// click (WebDriver, some assistive tools) focuses the clicked button last.
let settingsFocus: HTMLElement | undefined;
function focusSettings(target: HTMLElement | undefined): void {
  settingsFocus = target;
  target?.focus();
  setTimeout(() => {
    if (settingsFocus === target && !settings.hidden && !settings.contains(document.activeElement)) target?.focus();
  });
}
function showSettings(open: boolean): void {
  settings.hidden = !open;
  settingsButton.setAttribute("aria-expanded", String(open));
  if (open) {
    messageSources.open = false;
    openTab(null);
    focusSettings(tabs[0]);
  } else {
    clearInterval(pairingTimer);
  }
}
function closeSettings(): void {
  showSettings(false);
  settingsButton.focus();
}
settingsButton.addEventListener("click", () => settings.hidden ? showSettings(true) : closeSettings());
find("#settings-close", HTMLButtonElement).addEventListener("click", closeSettings);
settingsBack.addEventListener("click", () => {
  const previous = tab;
  openTab(null);
  tabs.find(button => button.dataset.tab === previous)?.focus();
});
for (const button of tabs) button.addEventListener("click", () => {
  if (isTab(button.dataset.tab)) {
    openTab(button.dataset.tab);
    settingsBack.focus();
  }
});
document.addEventListener("pointerdown", ({ target }) => {
  if (!(target instanceof Element) || target.closest("dialog")) return;
  if (!settings.hidden && !settings.contains(target) && !settingsButton.contains(target)) showSettings(false);
  if (messageSources.open && !messageSources.contains(target)) messageSources.open = false;
});

const tasksSection = find("#tasks", HTMLElement);
const tasksButton = find("#tasks-button", HTMLButtonElement);
const taskList = find("#task-list", HTMLElement);
const taskDetail = find("#task-detail", HTMLElement);
const historyList = find("#history-list", HTMLElement);
const newThread = find("#new-thread", HTMLButtonElement);
let historyVersion = 0;
let detailVersion = 0;
// Back, in a task, is an arrow (Material's arrow_back); More is three dots (more_vert).
const BACK_ARROW = "M20 11H7.83l5.59-5.59L12 4l-8 8 8 8 1.41-1.41L7.83 13H20v-2z";
const MORE_DOTS =
  "M12 8c1.1 0 2-.9 2-2s-.9-2-2-2-2 .9-2 2 .9 2 2 2zm0 2c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2zm0 6c-1.1 0-2 .9-2 2s.9 2 2 2 2-.9 2-2-.9-2-2-2z";
const deleteDialog = find("#delete-dialog", HTMLDialogElement);
// The task the conversation on screen belongs to.
let currentTask: number | null = null;

function ago(ms: number): string {
  const minutes = Math.round((Date.now() - ms) / 60000);
  if (minutes < 1) return "just now";
  if (minutes < 60) return `${minutes} min ago`;
  const hours = Math.round(minutes / 60);
  return hours < 24 ? `${hours} h ago` : new Date(ms).toLocaleDateString();
}

// A button that shows only an icon; its label is for screen readers and a long press.
function iconButton(label: string, path: string, onClick: () => void): HTMLButtonElement {
  const b = makeButton("", onClick, "icon");
  b.setAttribute("aria-label", label);
  b.title = label;
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  svg.setAttribute("viewBox", "0 0 24 24");
  svg.setAttribute("aria-hidden", "true");
  const shape = document.createElementNS("http://www.w3.org/2000/svg", "path");
  shape.setAttribute("d", path);
  svg.append(shape);
  b.append(svg);
  return b;
}

function showTasks(open: boolean): void {
  detailVersion++;
  messageSources.open = false;
  if (open) showSettings(false);
  tasksSection.hidden = !open;
  log.hidden = open;
  form.hidden = open;
  tasksButton.setAttribute("aria-expanded", String(open));
  if (open) {
    cancelHold();
    showList();
  } else {
    toEnd();
  }
}

function showList(): void {
  detailVersion++;
  taskDetail.hidden = true;
  taskList.hidden = false;
  renderTasks();
  markEnd();
}

tasksButton.addEventListener("click", () => showTasks(tasksButton.getAttribute("aria-expanded") !== "true"));

newThread.addEventListener("click", () => { void startNewTopic(); });

async function renderTasks(): Promise<void> {
  const version = ++historyVersion;
  try {
    const cards = await invoke<TaskCard[]>("list_tasks");
    if (version !== historyVersion) return;
    cards.sort((a, b) => b.updated_at - a.updated_at || b.id - a.id);
    const rows = document.createDocumentFragment();
    const yesterday = new Date();
    yesterday.setDate(yesterday.getDate() - 1);
    let previous = "";
    for (const card of cards) {
      const group = sameDay(card.updated_at, yesterday.getTime()) ? "Yesterday" : dayName(card.updated_at);
      if (group !== previous) rows.append(el("h3", group));
      previous = group;
      const row = makeButton(card.title, () => {
        if (answering && currentTask === card.id) showTasks(false);
        else void openTask(card.id);
      }, "history-row");
      row.dataset.task = String(card.id);
      rows.append(row);
    }
    if (!cards.length) rows.append(el("p", "Your conversations will appear here.", "empty"));
    historyList.replaceChildren(rows);
  } catch (err) {
    if (version === historyVersion) historyList.replaceChildren(el("p", String(err), "empty"));
  }
}

function historyNodes(entries: Entry[], taskId: number | null = currentTask): HTMLElement[] {
  let question = "";
  let steps: HTMLElement[] = [];
  const rows = entries.map(entry => {
    if (entry.type === "user") { question = entry.text; steps = []; }
    const row = entryNode(entry, taskId, question, steps);
    if (row.dataset.researchStep) steps.push(row);
    if (entry.type === "reply" || entry.type === "failed") steps = [];
    return row;
  });
  return rows.filter(row => !row.parentElement);
}

function entryNode(entry: Entry, taskId: number | null, question: string, steps: HTMLElement[]): HTMLElement {
  switch (entry.type) {
    case "user":
      return timed(userWords(entry.text), entry.at);
    case "reply": {
      const reply = el("div", undefined, "msg assistant");
      const spoken = withoutResultLines(presentReply(reply, question, entry.text, steps));
      keptFindings(reply, entry.text, taskId);
      if (entry.result && showRecordedResult(question, entry.result)) reply.append(resultNode(entry.result));
      return timed(reply, entry.at, entry.response_ms, spoken);
    }
    case "tool":
      return toolNode(entry, taskId);
    case "failed": {
      const failed = failureMessage(entry, entry.at);
      if (entry.result && showRecordedResult(question, entry.result)) failed.append(resultNode(entry.result));
      return failed;
    }
  }
}

function addReplyResult(bubble: HTMLElement, result: Extract<TurnEvent, { type: "result" }>, question = ""): void {
  const footer = bubble.querySelector(":scope > .message-meta");
  if (result.cut) bubble.insertBefore(el("div", "This answer reached the length limit. Say “continue” for the rest.", "cut-note"), footer);
  if (showRecordedResult(question, result.text)) bubble.insertBefore(resultNode(result.text), footer);
  if (result.response_ms !== undefined) footer?.prepend(responseTime(result.response_ms));
}

// What the task record says came of a turn, drawn as nothing a reply's Markdown can
// draw: a reply may write "Recorded result:" itself, under a rule.
function resultNode(text: string): HTMLElement {
  const result = el("div", undefined, unchecked(text) ? "runtime-result unchecked" : "runtime-result");
  result.setAttribute("role", "note");
  result.append(el("span", "Recorded by PR3", "runtime-result-label"), el("span", recordWords(text)));
  return result;
}

// Opens Tasks at one task, as a folded line does.
function openTasks(id: number): void {
  showTasks(true);
  openTask(id);
}

async function openTask(id: number): Promise<void> {
  const version = ++detailVersion;
  let task: TaskView;
  try {
    task = await invoke<TaskView>("open_task", { id });
  } catch {
    if (version === detailVersion) showList();
    return;
  }
  await refreshContinuity();
  if (version !== detailVersion) return;
  // The same task drawn again, after a turn or a change elsewhere, keeps the reader's
  // place, where it is now after the load, unless they were at its end.
  const before = !taskDetail.hidden && taskDetail.dataset.task === String(id)
    ? taskDetail.querySelector<HTMLElement>(":scope > .body") : null;
  const keep = before && before.scrollHeight - before.scrollTop - before.clientHeight >= 8 ? before.scrollTop : null;
  taskList.hidden = true;
  taskDetail.hidden = false;
  taskDetail.dataset.task = String(id);
  // What to do with the task is in More, at the top with Back and the title, so a long
  // chat need not be scrolled to its end first; the chat opens at its end anyway. What
  // came of a choice shows under the chat.
  const status = el("p", undefined, "meta note");
  const waitForAnswer = (b: HTMLButtonElement) => {
    b.disabled = answering || task.running;
    return b;
  };
  const choices: HTMLButtonElement[] = [];
  let resume: HTMLButtonElement | undefined;
  // The conversation on screen is this task's, approval cards and all, and the next
  // message goes on with it.
  if (!task.owned) {
    status.textContent = "This task is owned by your paired device. Move it back from there to continue here.";
  } else if (task.id === currentTask && (task.running || task.page === "doing")) {
    resume = makeButton("Return to conversation", () => showTasks(false));
  } else if (task.page === "done") {
    resume = waitForAnswer(makeButton("Follow up", () => followUp(task.id, status)));
  } else {
    resume = waitForAnswer(makeButton("Continue thread", () => continueTask(task.id, status)));
  }
  if (task.owned && !task.finished) choices.push(waitForAnswer(makeButton("Finish thread", () => finishTask(task.id, status))));
  if (task.running) choices.push(makeButton("Stop", () => stopTask(task.id)));
  if (task.owned && task.retryable) choices.push(waitForAnswer(makeButton("Retry last request", () => retryTask(task.id, status))));
  if (!task.running) choices.push(...continuityChoices("task", id, () => { void openTask(id); }));
  choices.push(makeButton("Export", () => exportTask(task.id, status)));
  choices.push(waitForAnswer(makeButton("Delete", () => deleteTask(task.id, status), "danger")));
  const top = el("div", undefined, "top");
  top.append(iconButton("Back", BACK_ARROW, showList), el("h2", task.title), ...moreMenu(choices));

  const body = el("div", undefined, "body");
  body.append(el("p", task.line, "meta task-state"));
  if (task.save_error) {
    body.append(el("p", task.save_error, "error-text"));
    body.append(waitForAnswer(makeButton("Retry saving", async () => {
      try { await invoke("retry_task_save"); await openTask(task.id); }
      catch (err) { status.textContent = String(err); }
    }, "secondary")));
  }
  if (task.owned && task.retryable) {
    body.append(waitForAnswer(makeButton("Retry last request", () => retryTask(task.id, status), "secondary")));
  }
  const parent = task.parent;
  if (parent) body.append(makeButton(`Follows up: ${parent.title}`, () => openTask(parent.id), "secondary small"));
  const chat = el("div", undefined, "chat");
  chat.append(...historyNodes(task.chat, task.id));
  markDays(chat);
  body.append(chat, status);
  taskDetail.replaceChildren(top, body);
  if (resume) { resume.className = "resume-thread"; taskDetail.append(resume); }
  // At its end as it opens, the chat stays there while it settles - as text reflows once
  // a font arrives - until the user scrolls it.
  let atChatEnd = keep === null;
  body.addEventListener("scroll", () => {
    atChatEnd = body.scrollHeight - body.scrollTop - body.clientHeight < 8;
    markEnd();
  });
  const settle = new ResizeObserver(() => {
    if (atChatEnd) body.scrollTop = body.scrollHeight;
    markEnd();
  });
  settle.observe(chat);
  settle.observe(body);
  body.scrollTop = keep ?? body.scrollHeight;
  markEnd();
}

function refreshTaskAfterTurn(): void {
  void synchronizeChatScope();
  if (tasksSection.hidden) return;
  if (!taskList.hidden) renderTasks();
  else if (taskDetail.dataset.task) openTask(Number(taskDetail.dataset.task));
}

// What came of a choice in a task's More - where its export went, or why a choice
// failed - under the task's chat.
function say(status: HTMLElement, text: string): void {
  // A reply in the conversation keeps its time.
  const time = status.querySelector(":scope > .message-meta");
  status.textContent = text;
  if (time) status.append(time);
  const body = status.parentElement;
  if (body) body.scrollTop = body.scrollHeight;
}

// Closes the menu that is open, if one is.
let closeMenu: (() => void) | null = null;

// More (⋮) and the menu it opens under it. Choosing, tapping anywhere else or Escape
// closes the menu.
function moreMenu(items: HTMLButtonElement[]): HTMLElement[] {
  const menu = el("div", undefined, "menu");
  menu.setAttribute("role", "menu");
  menu.hidden = true;
  const more = iconButton("More", MORE_DOTS, () => {
    if (menu.hidden) open();
    else closeMenu?.();
  });
  more.setAttribute("aria-haspopup", "menu");
  more.setAttribute("aria-expanded", "false");
  const open = () => {
    closeMenu?.();
    menu.hidden = false;
    more.setAttribute("aria-expanded", "true");
    closeMenu = () => {
      menu.hidden = true;
      more.setAttribute("aria-expanded", "false");
      closeMenu = null;
    };
  };
  for (const item of items) {
    item.setAttribute("role", "menuitem");
    item.addEventListener("click", () => closeMenu?.());
  }
  menu.append(...items);
  return [more, menu];
}

document.addEventListener(
  "pointerdown",
  ({ target }) => {
    const inMenu = target instanceof Element && target.closest(".menu, [aria-haspopup=menu]");
    if (!inMenu) closeMenu?.();
  },
  true,
);

// Finishing preserves the chat and records the user's closure, without executing work.
async function finishTask(id: number, status: HTMLElement): Promise<void> {
  try {
    const card = await invoke<TaskCard>("finish_task", { id });
    finishedTask(card);
    if (!tasksSection.hidden && !taskDetail.hidden && taskDetail.dataset.task === String(id)) {
      await openTask(id);
    } else {
      const line = `Finished “${card.title}”. Closing the task did not send anything.`;
      if (status.isConnected) say(status, line);
      else addToLog(taskAnswer(line, [card], openTasks));
    }
  } catch (err) {
    say(status, String(err));
  }
}

function finishedTask(card: TaskCard): void {
  if (currentTask === card.id) {
    currentTask = null;
    clearConversation();
  }
  const fold = log.querySelector<HTMLElement>(`button.fold[data-task="${card.id}"]`);
  if (fold) fold.textContent = card.title;
  renderTasks();
}

// Deleting cannot be undone, so the user is asked first.
async function deleteTask(id: number, status: HTMLElement): Promise<void> {
  deleteDialog.returnValue = "";
  deleteDialog.showModal();
  await new Promise((closed) => deleteDialog.addEventListener("close", closed, { once: true }));
  if (deleteDialog.returnValue !== "delete") return;
  try {
    await invoke("delete_task", { id });
  } catch (err) {
    say(status, String(err));
    return;
  }
  log.querySelector(`button.fold[data-task="${id}"]`)?.remove();
  if (currentTask === id) {
    currentTask = null;
    clearConversation();
  }
  showList();
}

// A tap on the dim around the dialog cancels it, as Escape does.
deleteDialog.addEventListener("click", ({ target }) => {
  if (target === deleteDialog) deleteDialog.close();
});

// The task's chat as Markdown and its record and events as JSON, handed to the share
// sheet; on a computer, saved where the user picks. `status` says where they went.
async function exportTask(id: number, status: HTMLElement): Promise<void> {
  const utcOffsetMinutes = -new Date().getTimezoneOffset();
  try {
    const saved = await invoke<string | null>("export_task", { id, utcOffsetMinutes });
    if (saved) say(status, saved);
  } catch (err) {
    say(status, String(err));
  }
}

async function continueTask(id: number, status: HTMLElement): Promise<void> {
  let next: Continued;
  try {
    next = await invoke<Continued>("continue_task", { id });
  } catch (err) {
    say(status, String(err));
    return;
  }
  backTo(id, next);
}

// The conversation goes back to a task: what was on screen folds away and its chat
// comes back, then `after` (the words that asked for it), then its confirmation card if
// it was waiting on one.
function backTo(id: number, next: Continued, after: Node[] = []): void {
  log.querySelector(`button.fold[data-task="${id}"]`)?.remove();
  log.querySelector("button.fold.following")?.remove();
  clearConversation();
  for (const node of historyNodes(next.task.chat, id)) addToLog(node);
  for (const node of after) addToLog(node);
  currentTask = id;
  void synchronizeChatScope(true);
  showTasks(false);
  if (next.task.waiting) askAgain(id);
  else offerInterruptedRequest(next.task);
}

async function followUp(id: number, status: HTMLElement): Promise<void> {
  let next: FollowingUp;
  try {
    next = await invoke<FollowingUp>("follow_up_task", { id });
  } catch (err) {
    say(status, String(err));
    return;
  }
  followingUp(id, next);
}

// The next message follows up a finished task: what was on screen folds away under a
// "Following up" line that opens it, then `after` shows.
function followingUp(id: number, next: FollowingUp, after: Node[] = []): void {
  workbooks.clear();
  log.replaceChildren();
  currentTask = null;
  void synchronizeChatScope(true);
  const line = addFold(id, `Following up: ${next.parent.title}`);
  line.classList.add("following");
  for (const node of after) addToLog(node);
  showTasks(false);
  input.focus();
}

async function startNewTopic(): Promise<void> {
  if (newThread.disabled) return;
  newThread.disabled = true;
  try {
    await invoke("new_topic");
    currentTask = null;
    void synchronizeChatScope(true);
    log.replaceChildren();
    attachments.clear(); workbooks.clear(); photoFiles.clear(); drawAttachments(); attachStatus.textContent = "";
    setDraft("");
    showTasks(false);
    input.focus();
  } catch (err) {
    if (tasksSection.hidden) show("error", String(err));
    else historyList.prepend(el("p", String(err), "error-text"));
  } finally {
    newThread.disabled = answering || storageLocked || voiceCall !== null || endingVoiceCall;
  }
}

// History holds previous threads. A follow-up keeps a link to its parent.
function clearConversation(from?: Element): void {
  replies.stop();
  if (workbooks.pending) workbooks.clear();
  // The chat that was here is closed, deleted or on the other device now.
  if (!from) {
    removeSearchFolder();
    setAbility("");
    folder = null;
    void refreshFolder();
  }
  for (const node of [...log.children]) {
    if (node === from) break;
    if (!from || !node.classList.contains("following")) node.remove();
  }
  markDays(log);
}

function addFold(id: number, text: string): HTMLButtonElement {
  log.querySelector(`button.fold[data-task="${id}"]`)?.remove();
  const line = makeButton(text, () => openTasks(id), "fold");
  line.dataset.task = String(id);
  log.prepend(line);
  return line;
}

// After a process loss an action may already have run. Recover only the words,
// leaving both review and submission to the user.
function offerInterruptedRequest(task: TaskView): void {
  if (!task.interrupted || !task.owned || task.save_error) return;
  const last = [...task.chat].reverse().find(entry => entry.type === "user");
  if (last?.type !== "user") return;
  const offer = el("div", undefined, "msg assistant offer");
  const explanation = el("span", "Check any recorded results before sending again.");
  const edit = makeButton("Edit last request", () => {
    if (currentTask !== task.id || answering || storageLocked || voiceCall || note) return;
    if (input.value) {
      explanation.textContent = "Clear your draft first to recover the last request.";
      announce(explanation.textContent);
      return;
    }
    setDraft(last.text);
    offer.remove();
    input.focus();
  }, "secondary small");
  offer.append(explanation, edit);
  addToLog(offer);
}

// Only a recreated webview loses its streaming channel. Keep Stop wired to
// the original native turn and read its saved reply without submitting again.
async function followRunningAnswer(id: number): Promise<void> {
  const cancellation = beginStop();
  cancellation.started(id);
  setBusy(true);
  const bubble = show("assistant pending", "");
  showWorking(bubble);
  try {
    while (currentTask === id) {
      if (document.hidden) {
        await new Promise<void>(resolve => document.addEventListener("visibilitychange", () => resolve(), { once: true }));
        continue;
      }
      const task = await invoke<TaskView | null>("open_task", { id, ifIdle: true });
      if (currentTask !== id) return;
      if (task && !task.running) {
        log.replaceChildren();
        for (const node of historyNodes(task.chat, id)) addToLog(node);
        return;
      }
      await new Promise(resolve => setTimeout(resolve, 800));
    }
  } catch (err) {
    show("error", String(err));
  } finally {
    bubble.remove();
    cancellation.finish();
    setBusy(false);
    refreshTaskAfterTurn();
  }
}

async function restoreConversation(): Promise<void> {
  const task = await invoke<TaskView | null>("current_task").catch(() => null);
  if (!task || answering || voiceCall || currentTask !== null || storageLocked) return;
  currentTask = task.id;
  void synchronizeChatScope(true);
  for (const node of historyNodes(task.chat)) addToLog(node);
  if (task.running) await followRunningAnswer(task.id);
  else if (task.waiting) askAgain(task.id);
  else offerInterruptedRequest(task);
}

// The model loads in the background; refresh the Models tab when it changes.
window.__TAURI__.event.listen("model-changed", () => {
  if (showing("models")) renderModels();
  void offerDeepWork();
});
// Start the UI once the native host and speech states are registered. A slow
// vault open is neither a storage failure nor a missing microphone.
async function startApp(): Promise<void> {
  document.body.inert = true;
  try {
    await markPlatform();
    // A replacement WebView has no channel or controls for the previous
    // page's microphone. Release it before accepting another voice session.
    // This leaves an ordinary native chat answer running.
    await invoke("end_voice_call");
    await invoke("cancel_listening").catch(() => {}); // No recognizer on some hosts.
    void renderResearchScope();
    void offerDeepWork();
    void refreshAbilities();
    void setUpSpeech();
    await refreshStorage();
    if (!storageLocked) void restoreConversation();
  } catch (err) {
    show("error", String(err));
  } finally {
    document.body.inert = false;
  }
}
void startApp();
