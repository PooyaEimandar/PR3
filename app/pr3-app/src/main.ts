// The webview only renders. All decisions live in the Rust runtime, and the types below
// mirror what its commands send (src-tauri/src).
import { identityAnswer, researchReplyText, showRecordedResult } from "./identity-answer.ts";
import { markdown, plain } from "./markdown.ts";
import { turnStop } from "./turn-stop.ts";

const { invoke, Channel } = window.__TAURI__.core;

// An element of index.html, of the kind the script expects.
function find<T extends Element>(selector: string, type: { new (): T; prototype: T }, root: ParentNode = document): T {
  const found = root.querySelector(selector);
  if (!(found instanceof type)) throw new Error(`index.html has no ${selector} of the expected kind`);
  return found;
}

const log = find("#log", HTMLElement);
const form = find("#composer", HTMLFormElement);
const input = find("#text", HTMLInputElement);
const button = find("button[type=submit]", HTMLButtonElement, form);
const stopButton = find("#stop-task", HTMLButtonElement, form);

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
  | { type: "result"; text: string; response_ms?: number }
  | { type: "token"; text: string }
  | { type: "progress"; text: string }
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
  | { type: "failed"; reason: string }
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
  | { type: "failed"; reason: string }
  | { type: "infer" | "call_tool" | "propose" | "trace" };

// Model output is untrusted: always textContent, or markdown(), never innerHTML. A reply
// still coming gets its time once it is in.
function show(kind: string, text: string): HTMLDivElement {
  const el = document.createElement("div");
  el.className = `msg ${kind}`;
  el.textContent = text;
  if (!kind.includes("pending")) timed(el);
  addToLog(el);
  return el;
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
  const row = el("div", undefined, "working");
  row.append(rain, el("span", text, "working-label"));
  bubble.replaceChildren(row);
}

function addToLog(node: Node): void {
  log.append(node);
  markDays(log);
  follow();
}

// A message's time, at its bottom right: "1:57 PM", as the device writes times.
function timed<T extends HTMLElement>(node: T, at = Date.now(), responseMs?: number): T {
  node.dataset.at = String(at);
  const time = el("time", new Date(at).toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }), "at");
  time.dateTime = new Date(at).toISOString();
  const footer = el("div", undefined, "message-meta");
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
  for (const line of chat.querySelectorAll(":scope > .day")) line.remove();
  let last: number | null = null;
  for (const node of chat.querySelectorAll<HTMLElement>(":scope > [data-at]")) {
    const at = Number(node.dataset.at);
    if (last === null || !sameDay(last, at)) node.before(el("div", dayName(at), "day"));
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

const memoryChoices = new Set<HTMLButtonElement>();
function toolNode(t: { name: string; arguments: string; output: string; success: boolean }, taskId: number | null = currentTask): HTMLElement {
  if (t.name === "search_documents" || t.name === "answer_documents") {
    const status = t.name === "search_documents" ? "Checked your document library." : "Checked the quoted passages.";
    return el("div", t.success ? status : t.output, t.success ? "msg tool" : "msg tool failed");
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
    let text = t.success ? researchStep : `Research step failed: ${t.output}`;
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
const pendingApprovals = new Set<(text: string) => void>();
function showApproval(_request: ApprovalRequest, before: Node, _sources: string[] = []): void {
  log.insertBefore(el("div", "This action connector has been removed. Nothing was executed.", "msg error"), before);
}

let answering = false;
let storageLocked = true;

function setBusy(busy: boolean): void {
  answering = busy;
  for (const b of memoryChoices) {
    if (!b.isConnected) memoryChoices.delete(b);
    else b.disabled = busy;
  }
  button.disabled = busy || storageLocked || attaching;
  attachButton.disabled = button.disabled;
  button.hidden = busy;
  stopButton.hidden = !busy;
  stopButton.disabled = busy && activeStop?.requested === true;
  stopButton.textContent = stopButton.disabled ? "Stopping…" : "Stop";
  if (!busy) {
    for (const close of pendingApprovals) close("Request closed. Review the recorded result below.");
  }
  talk.disabled = busy || storageLocked || attaching;
  input.disabled = storageLocked;
  languageSelect.disabled = busy || voice !== null;
  newThread.disabled = busy || storageLocked || attaching;
  input.placeholder = storageLocked ? "Unlock storage in Settings" : busy ? "PR3 is answering…" : "Ask PR3…";
  find("#research-online", HTMLInputElement).disabled = busy || storageLocked || attaching || attachments.size > 0;
  find("#research-websites", HTMLInputElement).disabled = busy || storageLocked;
}

async function stopTask(id: number, status: HTMLElement = show("assistant", "Requesting stop…"), active = () => true, retry = () => {}): Promise<void> {
  stopButton.disabled = true;
  stopButton.textContent = "Stopping…";
  try {
    await invoke("stop_task", { id });
    say(status, answering
      ? "Stop requested. Waiting for any in-flight operation to report its result."
      : "Stop request processed. Review the recorded result.");
  } catch (err) {
    if (active()) {
      retry();
      stopButton.disabled = false;
      stopButton.textContent = "Stop";
    }
    say(status, String(err));
  }
}
let activeStop: ReturnType<typeof turnStop> | null = null;
function beginStop(): ReturnType<typeof turnStop> {
  let status: HTMLElement;
  const control = turnStop(() => {
    stopButton.disabled = true;
    stopButton.textContent = "Stopping…";
    status = show("assistant", "Stop requested. Waiting for the task to start.");
  }, id => { void stopTask(id, status, () => control.active && activeStop === control, () => control.failed()); });
  activeStop = control;
  return control;
}
stopButton.addEventListener("click", () => activeStop?.request());

async function retryTask(id: number, status: HTMLElement): Promise<void> {
  if (answering) return;
  try {
    const task = await invoke<TaskView>("open_task", { id });
    if (answering) return;
    if (!task.retryable) throw new Error("Review the recorded results and continue with a new message.");
    const last = [...task.chat].reverse().find((entry) => entry.type === "user");
    if (last?.type === "user") await send(last.text, id);
  } catch (err) { say(status, String(err)); }
}

async function send(text: string, retryId?: number, documentIds?: number[], accepted?: () => void): Promise<void> {
  if (answering || storageLocked || attaching) return;
  // An offer to start a new task is for the message before this one.
  for (const offer of log.querySelectorAll(".msg.offer")) offer.remove();
  // "New topic", "new task" or "new job", typed or said, sets the conversation's task
  // aside instead.
  if (!documentIds?.length && /^\s*new (thread|topic|task|job)[\s.!]*$/i.test(text)) {
    startNewTopic();
    return;
  }
  if (retryId === undefined && !documentIds?.length && await answerTaskWords(text)) return;
  if (answering) return;
  // The answer shows in the conversation, so a message sent from Tasks goes back to it.
  if (!tasksSection.hidden) showTasks(false);
  toEnd();
  const said = show("user", text);
  const bubble = show("assistant pending", "");
  showWorking(bubble);
  let streamed = "";
  // Whether to offer a new task, and whether the answer is in to put the offer under.
  let offer = false;
  let answered = false;
  let result: Extract<TurnEvent, { type: "result" }> | undefined;
  let resultShown = false;
  const researchSteps: HTMLElement[] = [];
  let replyToSpeak: string | undefined;
  let failed = false;
  const showResult = () => {
    // IPC events may arrive after the command's promise resolves.
    if (!answered || !result || resultShown) return;
    resultShown = true;
    if (bubble.isConnected) addReplyResult(bubble, result, text);
    else if (failed) addToLog(resultNode(result.text));
    if (replyToSpeak) speak(showRecordedResult(text, result.text) ? `${replyToSpeak}\nRecorded result: ${result.text}.` : replyToSpeak);
    follow();
  };

  const cancellation = beginStop();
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
      showWorking(bubble, event.text);
    } else if (event.type === "token" && !answered) {
      streamed += event.text;
      bubble.replaceChildren(markdown(streamed));
    } else if (event.type === "tool") {
      // Show what PR3 ran on the user's behalf, above the answer it leads to.
      const row = toolNode(event);
      if (row.dataset.researchStep) researchSteps.push(row);
      if (bubble.isConnected) log.insertBefore(row, bubble);
      else addToLog(row);
      if (!answered) {
        streamed = "";
        showWorking(bubble);
      }
    } else if (event.type === "approval" && !answered) {
      showApproval(event.request, bubble, event.sources);
    } else if (event.type === "new_task") {
      if (answered) offerNewTask(said);
      else offer = true;
    }
    follow();
  };

  setBusy(true);
  try {
    const utcOffsetMinutes = -new Date().getTimezoneOffset();
    const localControls = documentIds ? { web: false, websites: "", document_ids: documentIds } : { web: researchOnline.checked, websites: researchOnline.checked ? researchWebsites.value.trim() : "" };
    const actions = retryId === undefined
      ? await invoke<Action[]>("send_message", { text, utcOffsetMinutes, onEvent, researchControls: localControls })
      : await invoke<Action[]>("retry_task", { id: retryId, utcOffsetMinutes, onEvent, researchControls: localControls });
    bubble.classList.remove("pending");
    for (const action of actions) {
      // The final reply is canonical; it replaces whatever was streamed.
      if (action.type === "reply") {
        replyToSpeak = presentReply(bubble, text, action.content, researchSteps);
        timed(bubble);
        follow();
      } else if (action.type === "failed") {
        failed = true;
        bubble.remove();
        show("error", action.reason);
      }
    }
  } catch (err) {
    failed = true;
    bubble.remove();
    show("error", String(err));
  } finally {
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
        clearConversation(said);
      } catch (err) {
        card.replaceChildren(el("span", String(err)));
      }
    },
    "small",
  );
  const keep = makeButton("Keep here", () => card.remove(), "secondary small");
  choices.append(start, keep);
  card.append(el("span", "Start a separate thread for this question?"), choices);
  addToLog(card);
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
  const said = timed(el("div", text, "msg user"));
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

function speak(text: string): void {
  if (!speech.speak || !speakReplies) return;
  invoke("speak", { text }).catch(err => show("error", String(err)));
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
      else addToLog(resultNode(result.text));
      resultShown = true;
    }
  };
  const cancellation = beginStop();
  const onEvent = new Channel<TurnEvent>();
  onEvent.onmessage = (event) => {
    if (event.type === "started") cancellation.started(event.task);
    else if (event.type === "approval" && !answerShown) showApproval(event.request, bubble, event.sources);
    else if (event.type === "tool") {
      if (bubble.isConnected) log.insertBefore(toolNode(event), bubble);
      else addToLog(toolNode(event));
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

async function sendFromComposer(text: string): Promise<void> {
  if (!attachments.size) { await send(text); return; }
  const ids = [...attachments.keys()];
  await send(text, undefined, ids, () => {
    for (const id of ids) attachments.delete(id);
    drawAttachments();
  });
}

form.addEventListener("submit", (event) => {
  event.preventDefault();
  // Send during a voice note ends it and sends what was heard.
  if (voice) {
    finishVoiceNote();
    return;
  }
  const text = input.value.trim();
  if (!text || button.disabled) return;
  input.value = "";
  messageSources.open = false;
  void sendFromComposer(text);
});

// Voice notes: hold the talk button and speak, then let go; or tap it and speak, and
// stop talking (or tap again). The words are recognized on the device and sent like
// typed text. Replies are spoken too when the user turns that on.
const talk = find("#talk", HTMLButtonElement);
const speakToggle = find("#voice-switch", HTMLButtonElement);
const voiceUnavailable = find("#voice-unavailable", HTMLParagraphElement);
// A press shorter than this is a tap: listening continues until the next tap.
const HOLD_MS = 300;
// A tapped voice note is sent once the user stops talking this long.
const PAUSE_MS = 2000;
// A voice note that hears nothing new for this long ends by itself, so the
// microphone never stays open unattended.
const SILENCE_MS = 30000;

// What voice notes can do here (speech.rs's SpeechStatus).
interface SpeechStatus {
  /** Voice notes work here; otherwise `why_not` says why. */
  listen: boolean;
  why_not: string | null;
  /** Replies can be spoken. */
  speak: boolean;
  /** The language being recognized, which may be another region of the one picked. */
  locale: string | null;
  /** What the user picked; null follows the system. */
  chosen: string | null;
}

// What a voice note hears (speech.rs's Hearing).
type Hearing = { type: "partial"; text: string } | { type: "failed"; error: string };

interface VoiceNote {
  /** When the press began. */
  since: number;
  /** When words last came. */
  heard: number;
  spoke: boolean;
  held: boolean;
  ending: boolean;
  /** What the field held before, to restore if nothing is sent. */
  typed: string;
  /** Ends the note after a pause, or after long silence. */
  watch: number;
  /** Listening began, or failed to. */
  started: Promise<void>;
}

let speech: SpeechStatus = { listen: false, why_not: null, speak: false, locale: null, chosen: null };
let voice: VoiceNote | null = null;
// A press began with a pointer, so the click that follows is not a key press.
let pointerPress = false;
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
  setUpLanguages();
  talk.hidden = !speech.listen && !speech.speak;
  renderVoiceStatus();
}

// Why voice notes cannot be used here, if they cannot.
function renderVoiceStatus(): void {
  speakToggle.disabled = !speech.speak;
  speakToggle.setAttribute("aria-pressed", String(speech.speak && speakReplies));
  speakToggle.title = !speech.speak ? "Spoken replies unavailable" : speakReplies ? "Disable voice" : "Enable voice";
  voiceUnavailable.textContent = speech.listen ? "" : speech.why_not || "Voice notes are unavailable here.";
  voiceUnavailable.hidden = speech.listen;
}

speakToggle.addEventListener("click", () => {
  speakReplies = !speakReplies;
  renderVoiceStatus();
  remember("pr3.speakReplies", speakReplies ? "on" : "off");
  if (!speakReplies) {
    invoke("stop_speaking").catch(() => {});
  }
});

// The language of voice notes and spoken replies: the system's, unless the user picks
// one of the languages this device recognizes on the device.
const languageField = find("#voice-language", HTMLLabelElement);
const languageSelect = find("select", HTMLSelectElement, languageField);

// The languages voice notes can use here (speech.rs's SpeechLanguages).
interface SpeechLanguages {
  /** What the user picked; null follows the system. */
  chosen: string | null;
  /** Recognized on the device now, as BCP 47 tags. */
  installed: string[];
  /** Recognized on the device after a download on first use (Android). */
  available: string[];
}

const languageName = ((): ((tag: string) => string) => {
  try {
    const names = new Intl.DisplayNames([navigator.language], { type: "language" });
    return (tag) => names.of(tag) || tag;
  } catch {
    return (tag) => tag;
  }
})();

async function setUpLanguages(): Promise<void> {
  let languages: SpeechLanguages;
  try {
    languages = await invoke<SpeechLanguages>("speech_languages");
  } catch {
    return;
  }
  const tags = [...new Set([...languages.installed, ...languages.available])];
  // Nothing to choose from: older Android, or no on-device recognition here.
  if (tags.length === 0) return;
  const options = tags
    .map((tag) => {
      const later = languages.installed.includes(tag) ? "" : " (downloads on first use)";
      return new Option(`${languageName(tag)}${later}`, tag);
    })
    .sort((a, b) => a.text.localeCompare(b.text));
  languageSelect.replaceChildren(new Option("System language", ""), ...options);
  languageSelect.value = languages.chosen ?? "";
  languageField.hidden = false;
}

languageSelect.addEventListener("change", async () => {
  const tag = languageSelect.value || null;
  remember("pr3.voiceLanguage", tag ?? "");
  try {
    speech = await invoke<SpeechStatus>("set_speech_language", { language: tag });
  } catch (err) {
    show("error", String(err));
  }
  renderVoiceStatus();
});

// `held`: started by a press that may become a hold; a tap or a key leaves the note
// to end itself at the next pause.
function startVoiceNote(held: boolean): void {
  if (!speech.listen) {
    show("error", speech.why_not || "Voice notes are unavailable here.");
    return;
  }
  const typed = input.value;
  languageSelect.disabled = true;
  talk.classList.add("listening");
  talk.setAttribute("aria-label", "Listening; release or tap to send");
  input.value = "";
  input.placeholder = "Listening…";
  const onEvent = new Channel<Hearing>();
  onEvent.onmessage = (event) => {
    if (voice !== note || note.ending) return;
    if (event.type === "partial") {
      note.heard = Date.now();
      note.spoke = true;
      input.value = event.text;
    } else if (event.type === "failed") {
      // The recognizer stopped on its own; say so now rather than at release.
      note.ending = true;
      show("error", event.error);
      invoke("cancel_listening")
        .catch(() => {})
        .finally(() => endVoiceNote(note, true));
    }
  };
  const now = Date.now();
  const note: VoiceNote = {
    since: now,
    heard: now,
    spoke: false,
    held,
    ending: false,
    typed,
    watch: setInterval(() => {
      const quiet = Date.now() - note.heard;
      const paused = note.spoke && !note.held && quiet > PAUSE_MS;
      if (paused || quiet > SILENCE_MS) finishVoiceNote();
    }, 250),
    // The first time, the system asks for the microphone and speech recognition.
    started: invoke<void>("start_listening", { onEvent }).catch((err) => {
      endVoiceNote(note, true);
      show("error", String(err));
      throw err;
    }),
  };
  voice = note;
}

async function finishVoiceNote(): Promise<void> {
  const note = voice;
  if (!note || note.ending) return;
  note.ending = true;
  // What the field shows now: the last partial transcript, or words typed meanwhile.
  const shown = input.value.trim();
  try {
    await note.started;
  } catch {
    return;
  }
  input.placeholder = "…";
  let text = "";
  try {
    text = (await invoke<string>("stop_listening")).trim() || shown;
  } catch (err) {
    show("error", String(err));
  }
  endVoiceNote(note, !text);
  if (text) void sendFromComposer(text);
}

function cancelVoiceNote(): void {
  const note = voice;
  if (!note || note.ending) return;
  note.ending = true;
  note.started
    .then(() => invoke("cancel_listening"))
    .catch(() => {})
    .finally(() => endVoiceNote(note, true));
}

// `restore`: nothing is sent, so whatever was typed before comes back.
function endVoiceNote(note: VoiceNote, restore: boolean): void {
  clearInterval(note.watch);
  if (voice !== note) return;
  voice = null;
  talk.classList.remove("listening");
  talk.setAttribute("aria-label", "Hold to talk");
  input.value = restore ? note.typed : "";
  setBusy(button.disabled);
}

talk.addEventListener("pointerdown", (event) => {
  if (event.button !== 0 || talk.disabled) return;
  pointerPress = true;
  event.preventDefault();
  talk.setPointerCapture(event.pointerId);
  if (voice) finishVoiceNote();
  else startVoiceNote(true);
});
talk.addEventListener("pointerup", () => {
  if (!voice || !voice.held) return;
  // Held: letting go sends. Tapped: a pause sends, or a second tap.
  if (Date.now() - voice.since >= HOLD_MS) finishVoiceNote();
  else voice.held = false;
});
// A system sheet (a permission prompt, a model download) took the touch away.
talk.addEventListener("pointercancel", () => {
  pointerPress = false;
  cancelVoiceNote();
});
talk.addEventListener("contextmenu", (event) => event.preventDefault());
// Keyboard: Enter or Space on the button starts a voice note and ends it. Android's
// webview reports a tap's click like a key's, so pointer presses are tracked instead.
talk.addEventListener("click", () => {
  if (pointerPress) {
    pointerPress = false;
    return;
  }
  if (voice) finishVoiceNote();
  else startVoiceNote(false);
});
document.addEventListener("keydown", (event) => {
  // Let the open confirmation handle Escape without closing the settings beneath it.
  if (event.key === "Escape" && document.querySelector("dialog[open]")) return;
  if (event.key === "Escape" && voice) cancelVoiceNote();
  else if (event.key === "Escape" && closeMenu) closeMenu();
  else if (event.key === "Escape" && !settings.hidden) closeSettings();
  else if (event.key === "Escape" && messageSources.open) {
    messageSources.open = false; find("summary", HTMLElement, messageSources).focus();
  }
});

// This build and the model answering (lib.rs's PlatformInfo).
interface PlatformInfo {
  os: string;
  arch: string;
  /** A CI build's version, such as 2026.10.27.30184-dev+fd9a2875dc06; null for a local build. */
  version: string | null;
  model: string;
}

// Marks the page with its OS, for the insets and defaults that differ.
function markPlatform(): void {
  invoke<PlatformInfo>("platform_info")
    .then((p) => { document.body.classList.add(p.os); syncNativeTheme(); })
    .catch((err) => show("error", String(err)));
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

// What the devices panel shows (hybrid.rs's DevicesInfo).
type DevicesInfo =
  | { role: "node"; name: string; listen: string; phones: Peer[] }
  | { role: "phone"; node: Peer | null }
  | { role: "off" };

// A fresh pairing code to type on the phone (lib.rs's PairingInfo).
interface Pairing {
  code: string;
  expires_in_s: number;
  listen: string;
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

async function renderDevices(): Promise<void> {
  clearInterval(pairingTimer);
  panel.replaceChildren();
  let info: DevicesInfo;
  try {
    info = await invoke<DevicesInfo>("devices_info");
  } catch (err) {
    panel.append(el("p", String(err), "error-text"));
    return;
  }
  if (info.role === "node") {
    panel.append(el("h2", `This computer lends its model to paired phones`));
    panel.append(el("p", `${info.name} · listening on ${info.listen}`, "meta"));
    const pairArea = el("div");
    const pair = makeButton("Pair a phone", async () => {
      try {
        const p = await invoke<Pairing>("start_pairing");
        pairArea.replaceChildren(
          el("p", "On the phone, open Settings, then Devices, and enter:"),
          el("p", p.code.replace(/(\d{3})(\d{3})/, "$1 $2"), "code"),
          el("p", `Address: ${p.listen} (the Android emulator uses 10.0.2.2:${p.listen.split(":").pop()})`, "meta"),
        );
        const left = el("p", "", "meta");
        pairArea.append(left);
        const until = Date.now() + p.expires_in_s * 1000;
        const tick = () => {
          const s = Math.max(0, Math.round((until - Date.now()) / 1000));
          left.textContent = s ? `Valid for one try, ${s}s` : "Expired";
          if (!s) clearInterval(pairingTimer);
        };
        tick();
        clearInterval(pairingTimer);
        pairingTimer = setInterval(tick, 1000);
      } catch (err) {
        pairArea.replaceChildren(el("p", String(err), "error-text"));
      }
    }, "small");
    panel.append(pair, pairArea, el("h3", "Paired phones"));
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
    panel.append(el("p", `${info.node.address} · this phone answers on its own when it cannot reach it`, "meta"));
    panel.append(makeButton("Unpair", () => { void forgetDevice(node, "unpair"); }, "secondary small"));
  } else if (info.role === "phone") {
    panel.append(el("h2", "Pair with your computer"));
    panel.append(el("p", "On the computer, open Settings, then Devices, and tap Pair a phone. Then enter its address and code here.", "meta"));
    const form = el("form");
    const address = el("input");
    address.placeholder = document.body.classList.contains("android") ? "10.0.2.2:7313" : "127.0.0.1:7313";
    address.value = address.placeholder;
    address.setAttribute("aria-label", "Computer address");
    const code = el("input");
    code.inputMode = "numeric";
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
  await continuitySettings(info);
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
async function continuitySettings(info: DevicesInfo): Promise<void> {
  await refreshContinuity();
  if (!continuity) return;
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

async function renderMemory(problem?: string, review?: MemoryConfirmation): Promise<void> {
  await refreshContinuity();
  let memories: Memory[];
  try {
    memories = await invoke<Memory[]>("list_memories");
  } catch (err) {
    memoryPanel.replaceChildren(el("p", String(err), "error-text"));
    return;
  }
  memoryPanel.replaceChildren(
    el("h2", "What PR3 remembers"),
    el("p", "PR3 suggests memories from what you say; none is trusted until you confirm it. They stay local unless you explicitly share them.", "meta"),
  );
  if (problem) memoryPanel.append(el("p", problem, "error-text"));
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
  memoryPanel.append(el("h3", `To review (${proposed.length})`));
  if (proposed.length === 0) memoryPanel.append(el("p", "Nothing to review.", "meta"));
  for (const m of proposed) memoryPanel.append(memoryItem(m));
  memoryPanel.append(el("h3", `Confirmed (${confirmed.length})`));
  if (confirmed.length === 0) memoryPanel.append(el("p", "Nothing confirmed yet.", "meta"));
  for (const m of confirmed) memoryPanel.append(memoryItem(m));
}

function memoryItem(m: Memory): HTMLDivElement {
  const item = el("div", undefined, `item ${m.status}`);
  const when = new Date(m.created_at).toLocaleDateString();
  const origin = m.source
    ? `From what you said on ${when}: “${clip(m.source, 140)}”`
    : m.corrects
      ? `Corrected by you on ${when}`
      : `Added by you on ${when}`;
  const about = m.about === "user" ? "" : ` · about ${m.about}`;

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
        makeButton("Cancel", () => renderMemory(), "secondary small"),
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

async function act(command: MemoryCommand, args: Record<string, unknown>): Promise<void> {
  let problem: string | undefined;
  let review: MemoryConfirmation | undefined;
  const buttons = Array.from(memoryPanel.querySelectorAll("button"));
  for (const b of buttons) b.disabled = true;
  if (command === "confirm_memory") memoryPanel.append(el("p", "Checking related memories…", "meta"));
  try {
    if (command === "confirm_memory") {
      review = await invoke<MemoryConfirmation>(command, args);
    } else {
      await invoke(command, args);
    }
  } catch (err) {
    problem = String(err);
  }
  await renderMemory(problem, review);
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

async function renderModels(problem?: string): Promise<void> {
  let info: ModelsInfo;
  try {
    info = await invoke<ModelsInfo>("list_models");
  } catch (err) {
    modelsPane.replaceChildren(el("p", String(err), "error-text"));
    return;
  }
  progressBars.clear();
  modelsPane.replaceChildren(el("h2", "Models on this device"));
  if (problem) modelsPane.append(el("p", problem, "error-text"));
  if (info.problem) modelsPane.append(el("p", info.problem, "error-text"));
  if (info.forced) modelsPane.append(el("p", `PR3_MODEL chooses the model: ${info.forced}`, "meta"));
  if (info.mobile_data !== null) modelsPane.append(mobileDataToggle(info.mobile_data));
  for (const m of info.models) modelsPane.append(modelItem(m, info.forced !== null));
  if (info.folder) modelsPane.append(el("p", `Stored in ${info.folder}`, "meta"));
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
  const tags = [m.active ? "in use" : "", m.recommended ? "recommended here" : ""].filter(Boolean);
  item.append(el("p", m.file, "name"));
  if (tags.length) item.append(el("p", tags.join(" · "), "tags"));

  const usable = m.downloaded || m.in_repository;
  let state = amount(m.size);
  if (m.downloaded) state += " · downloaded";
  else if (m.in_repository) state += " · in the repository's model folder";
  else if (!m.fits) state += " · too large for this device's memory";
  else if (m.partial > 0 && !m.downloading) state += ` · ${Math.floor((100 * m.partial) / m.size)}% downloaded`;
  item.append(el("p", state, "meta"));

  if (m.downloading) {
    const bar = el("progress");
    bar.max = m.size;
    bar.value = m.partial;
    const text = el("p", progressText(m.partial, m.size), "meta");
    progressBars.set(m.id, { bar, text, waiting: m.waiting });
    item.append(bar, text);
    if (m.waiting) {
      text.textContent = `Waiting for Wi-Fi · ${amount(m.partial)} of ${amount(m.size)}`;
      item.append(el("p", "To go on now, check Download over mobile data above.", "meta"));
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
  webPane.append(
    toggle,
    el(
      "p",
      "Chat reads links you provide. Research can also read search results when you include the web. " +
        "Only public HTTPS pages are read. Sources never authorize actions.",
      "meta",
    ),
  );
  try {
    const info = await invoke<ResearchSettings>("research_settings");
    if (version !== webRenderVersion) return;
    const provider = info.provider;
    const name = searchProviderNames[provider];
    webPane.append(el("h3", "Research search"), el("p", "Only the topic you submit is sent to your selected search provider; model-generated queries stay local. No browser installation is needed.", "meta"));
    const providerLabel = el("label", "Search provider", "field");
    const select = el("select"); select.id = "research-provider";
    for (const [value, label] of Object.entries(searchProviderNames)) {
      const option = el("option", value === "tavily" ? `${label} — free plan available` : `${label} — optional`);
      option.value = value; select.append(option);
    }
    select.value = provider;
    providerLabel.append(select);
    webPane.append(providerLabel, el("p", provider === "tavily"
      ? "Uses basic search. A free Tavily account and API key are required. Your provider account controls quota and billing."
      : "Requires a Brave Search API key. Your provider account controls quota and billing.", "meta"));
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
    webPane.append(form, el("p", info.configured ? `${name} key saved on this device.` : "Without a key for this provider, research uses local documents and links you provide.", "meta"));
    if (info.configured) controls.append(makeButton("Remove key", async () => {
      if (!await confirmItemRemoval(`Remove ${name} key?`, "Automatic search with this provider will stop. Your documents and saved research remain.", "Remove")) return;
      controls.disabled = true; select.disabled = true;
      try { await invoke("set_research_key", { provider, key: "" }); await renderWeb(); }
      catch (err) { await renderWeb(String(err)); }
    }, "danger small"));
  } catch (err) {
    if (version === webRenderVersion) webPane.append(el("p", String(err), "error-text"));
  }
}

const documentsPane = find("#documents", HTMLElement);
interface LocalDocument { id: number; name: string; bytes: number; archived: boolean; has_fingerprint: boolean }
interface DocumentPassage { page?: number | null; source: string; document: number; name: string; first_line: number; last_line: number; text: string }
function passageNode(hit: DocumentPassage): HTMLElement {
  const card = el("article", undefined, "document-passage");
  card.append(el("h3", `${hit.name} · ${hit.page ? `page ${hit.page}, ` : ""}lines ${hit.first_line}–${hit.last_line}`), el("pre", hit.text));
  return card;
}
function researchCitationIds(text: string): string[] {
  if (!/^(Research findings|All \d+ documents open with|Documents and their opening lines|These (are byte-for-byte duplicates|files differ)|The complete extracted text|From your documents)/.test(text)) return [];
  return [...new Set(text.match(/(?:document:[1-9][0-9]*:[1-9][0-9]*|research:[1-9][0-9]*:[0-9a-f]{32}:[1-9][0-9]*):[0-9a-f]{32}/g) ?? [])];
}
function sourceDisplay(text: string): string {
  // Keep immutable identifiers in storage and inspection; readable references in chat.
  for (const [i, source] of researchCitationIds(text).entries()) text = text.split(`[${source}]`).join(`[${i + 1}]`);
  return text;
}
// The visible lead and the spoken reply come from the same verified quotation.
function presentReply(into: HTMLElement, question: string, raw: string, steps: HTMLElement[]): string {
  const report = researchReplyText(raw);
  const short = identityAnswer(question, report);
  const full = sourceDisplay(report);
  if (!short) {
    into.replaceChildren(markdown(full));
    documentSources(into, raw);
    return plain(full);
  }
  into.replaceChildren();
  const ids = researchCitationIds(raw);
  for (const fact of short.facts) into.append(el("p", `${fact.text} [${ids.indexOf(fact.source) + 1}]`));
  for (const line of short.caveats) into.append(el("p", line));
  const details = el("details", undefined, "chat-source");
  details.append(el("summary", "Research details"), ...steps, markdown(full));
  documentSources(details, raw);
  into.append(details);
  return [...short.facts.map(fact => fact.text), ...short.caveats].join("\n");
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

function documentSources(into: HTMLElement, text: string): void {
  const references = researchCitationIds(text);
  const label = (source: string, fallback: string) => {
    const index = references.indexOf(source);
    return index < 0 ? fallback : String(index + 1);
  };
  const ids = [...new Set(text.match(/document:[1-9][0-9]*:[1-9][0-9]*:[0-9a-f]{32}/g) ?? [])].slice(0, 12);
  for (const source of ids) {
    into.append(sourcePreview(label(source, source.split(":").slice(0, 3).join(":")), async () => [
      passageNode(await invoke<DocumentPassage>("document_source", { source })),
    ]));
  }
  const researchIds = [...new Set(text.match(/research:[1-9][0-9]*:[0-9a-f]{32}:[1-9][0-9]*:[0-9a-f]{32}/g) ?? [])].slice(0, 8);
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
  scope.textContent = attachments.size ? "Attached files · local search" : researchOnline.checked ? "Checking web access…" : savedChatScope.length ? "Saved sources only" : "Local documents";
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
    researchOnline.checked = false;
    researchWebsites.value = "";
    savedChatScope = [];
    find("#chat-sources", HTMLDetailsElement).open = false;
    void renderResearchScope();
  }
  const task = currentTask, value = researchWebsites.value;
  try {
    const websites = await invoke<string[]>("chat_scope");
    if (currentTask === task) {
      savedChatScope = websites;
      if (websites.length && researchWebsites.value === value) researchWebsites.value = websites.join(", ");
      void renderResearchScope();
    }
  } catch { /* Locked storage does not grant web access or reset saved scope. */ }
}
interface ScanProgress { running: boolean; indexed: number; skipped: number; errors: number; message: string }
interface FolderStatus { folders: { id: number; label: string }[]; progress: ScanProgress }
function scanSummary(p: ScanProgress): string {
  if (p.running) return "Scanning folders…";
  const summary = [`${p.indexed} new or updated`];
  if (p.skipped) summary.push(`${p.skipped} skipped`);
  if (p.errors) summary.push(`${p.errors} issues. ${p.message}`);
  return summary.join(" · ");
}
window.__TAURI__.event.listen<ScanProgress>("document-scan", ({payload}) => {
  const summary = documentsPane.querySelector("[data-scan-progress]");
  if (summary) summary.textContent = scanSummary(payload);
  if (!payload.running && showing("documents")) void refreshFileResults?.();
});

// The native importer accepts one chunk stream at a time, across both pickers.
let importQueue: Promise<unknown> = Promise.resolve();
function importSelectedFile(file: File): Promise<LocalDocument> {
  const next = importQueue.then(() => importChunks(file));
  importQueue = next.catch(() => {});
  return next;
}
async function importChunks(file: File): Promise<LocalDocument> {
  if (file.size > 64 * 1024 * 1024) throw new Error("Maximum file size is 64 MiB");
  const key = Array.from(crypto.getRandomValues(new Uint32Array(4))).join("-");
  const step = 192 * 1024;
  try {
    for (let offset = 0; offset < file.size || offset === 0; offset += step) {
      const chunk = await new Promise<string>((resolve, reject) => {
        const reader = new FileReader();
        reader.onload = () => resolve(String(reader.result).split(",")[1] ?? "");
        reader.onerror = () => reject(reader.error);
        reader.readAsDataURL(file.slice(offset, offset + step));
      });
      const doc = await invoke<LocalDocument | null>("import_document_chunk", {name: file.name, key, offset, total: file.size, chunk});
      if (doc) return doc;
    }
    throw new Error("Import did not finish.");
  } catch (err) {
    await invoke("cancel_document_import", {key}).catch(() => {});
    throw err;
  }
}
const selectedDocuments = new Map<number, string>();
const attachments = new Map<number, string>();
const attachButton = find("#attach-file", HTMLButtonElement);
const attachPicker = find("#attachment-picker", HTMLInputElement);
const attachStatus = find("#attach-status", HTMLElement);
let attaching = false;

function drawChips(into: HTMLElement, files: Map<number, string>, changed: () => void): void {
  into.replaceChildren();
  for (const [id, name] of files) {
    const chip = makeButton(name + " ×", () => { files.delete(id); changed(); }, "file-chip");
    chip.setAttribute("aria-label", `Deselect ${name}`);
    into.append(chip);
  }
}
function drawAttachments(): void {
  drawChips(find("#attachments", HTMLElement), attachments, drawAttachments);
  setBusy(answering);
  void renderResearchScope();
}

attachButton.addEventListener("click", () => attachPicker.click());
attachPicker.addEventListener("change", async () => {
  const files = Array.from(attachPicker.files ?? []);
  attachPicker.value = "";
  if (!files.length || attaching || answering) return;
  if (files.length + attachments.size > 12) { attachStatus.textContent = "Attach up to 12 files."; return; }
  attaching = true;
  setBusy(answering);
  const errors: string[] = [];
  for (const file of files) {
    attachStatus.textContent = `Adding ${file.name}…`;
    try {
      const doc = await importSelectedFile(file);
      attachments.set(doc.id, doc.name);
      researchOnline.checked = false;
      void renderResearchScope();
    } catch (err) { errors.push(`${file.name}: ${String(err)}`); }
  }
  attaching = false;
  attachStatus.textContent = errors.join(" · ");
  drawAttachments();
});

let refreshFileResults: (() => Promise<void>) | undefined;
async function renderDocuments(): Promise<void> {
  documentsPane.replaceChildren(el("h2", "Files"));
  const status = el("p", "", "meta"); status.setAttribute("role", "status");
  const picker = el("input"); picker.type = "file"; picker.multiple = true;
  picker.setAttribute("aria-label", "Add documents");
  picker.addEventListener("change", async () => {
    const files = Array.from(picker.files ?? []); picker.disabled = true;
    const messages: string[] = [];
    for (const file of files) {
      try { await importSelectedFile(file); messages.push(`Added ${file.name}.`); }
      catch (err) { messages.push(`${file.name}: ${String(err)}`); }
    }
    status.textContent = messages.join(" ");
    picker.disabled = false; picker.value = "";
    if (picker.isConnected && submitted) await refresh();
  });
  const search = el("form", undefined, "document-search");
  const query = el("input"); query.type = "search"; query.placeholder = "Search filenames or contents"; query.setAttribute("aria-label", "Search documents"); query.maxLength = 512;
  const submit = el("button", "Search"); submit.type = "submit";
  const answer = makeButton("Ask PR3", async () => {
    if (!query.value.trim() || answering || attaching) return;
    showSettings(false);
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
            log.replaceChildren(); currentTask = null; await restoreConversation();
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
  refreshFileResults = refresh;
  query.addEventListener("input", () => { submitted = ""; version++; results.replaceChildren(); });
  search.addEventListener("submit", event => { event.preventDefault(); submitted = query.value.trim(); void refresh(); });
  search.append(query, submit, answer);
  drawSelection();
  const folders = el("section");
  folders.append(el("h3", "Background folder access"), el("p", "Choose a folder to index it now, when PR3 opens, and every 15 minutes while it runs. Stopping access keeps the snapshots already indexed.", "meta"));
  const choose = makeButton("Allow a folder…", async () => {
    choose.disabled = true;
    try { await invoke("choose_document_folder"); await renderDocuments(); }
    catch (err) { status.textContent = String(err); }
    finally { choose.disabled = false; }
  }, "secondary small");
  folders.append(choose);
  documentsPane.append(search, selection, results, picker, status, folders);
  try {
    const info = await invoke<FolderStatus>("document_folder_status");
    if (info.folders.length) {
      const scan = makeButton("Scan now", async () => {
        try { await invoke("scan_document_folders"); } catch (err) { status.textContent = String(err); }
      }, "secondary small");
      folders.append(scan);
      for (const folder of info.folders) {
        const row = el("div", undefined, "document-row");
        const stop = makeButton("Stop access", async () => {
          stop.disabled = true;
          try { await invoke("forget_document_folder", {id:folder.id}); await renderDocuments(); }
          catch(err) { status.textContent = String(err); stop.disabled = false; }
        }, "secondary small");
        row.append(el("span", folder.label),stop); folders.append(row);
      }
      const progress=el("p",scanSummary(info.progress),"meta");
      progress.dataset.scanProgress=""; progress.setAttribute("role","status"); folders.append(progress);
    }
  } catch(err) { status.textContent=String(err); }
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
const savedTheme = themes.find(option => option.value === recall("pr3.theme"));
if (savedTheme) savedTheme.checked = true;
applyTheme();
appearance.addEventListener("change", applyTheme);
for (const option of themes) option.addEventListener("change", () => {
  remember("pr3.theme", option.value);
  applyTheme();
  syncNativeTheme();
});
const TABS = ["theme", "models", "voice", "memory", "devices", "documents", "web", "storage"] as const;
type Tab = (typeof TABS)[number];
const isTab = (name: string | null | undefined): name is Tab => TABS.some((t) => t === name);
const panes: Record<Tab, HTMLElement> = {
  theme: find("#theme", HTMLElement),
  models: modelsPane,
  voice: find("#voice", HTMLElement),
  memory: memoryPanel,
  devices: panel,
  web: webPane,
  documents: documentsPane,
  storage: find("#storage", HTMLElement),
};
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
  else if (name === "memory") renderMemory();
  else if (name === "devices") renderDevices();
  else if (name === "web") renderWeb();
  else if (name === "documents") renderDocuments();
  else if (name === "storage") void renderStorage();
}

interface StorageInfo { encrypted: boolean; locked: boolean; problem: string | null }
const recoveryDialog = find("#recovery-code-dialog", HTMLDialogElement);
const recoveryText = find("#recovery-code", HTMLTextAreaElement);
recoveryDialog.addEventListener("close", () => { recoveryText.value = ""; });
recoveryDialog.addEventListener("click", ({ target }) => { if (target === recoveryDialog) recoveryDialog.close(); });
document.addEventListener("visibilitychange", () => {
  if (document.hidden) { recoveryText.value = ""; recoveryDialog.close(); }
});
find("#storage-open", HTMLButtonElement).addEventListener("click", () => {
  showSettings(true); openTab("storage"); settingsBack.focus();
});

async function refreshStorage(): Promise<StorageInfo> {
  let info: StorageInfo;
  try { info = await invoke<StorageInfo>("storage_info"); }
  catch { info = { encrypted: false, locked: true, problem: "Storage status is unavailable. Close and reopen PR3 to retry." }; }
  storageLocked = info.locked;
  find("#storage-warning", HTMLElement).hidden = !info.locked;
  setBusy(answering);
  return info;
}

let storageRender = 0;
async function renderStorage(): Promise<void> {
  const generation = ++storageRender;
  const pane = panes.storage;
  pane.replaceChildren(el("h2", "Storage"));
  const info = await refreshStorage();
  if (generation !== storageRender || !showing("storage")) return;
  pane.append(el("p", info.encrypted ? "Your saved memories and tasks are encrypted on this device." :
    info.locked ? "Your saved data is locked. It has not been reset or replaced." : "This test session uses synthetic data.", "meta"));
  if (info.problem) pane.append(el("p", info.problem, "error-text"));
  if (info.encrypted) {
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
    pane.append(el("p", "Unlock your device, then close and reopen PR3 to retry. If the storage key is missing, enter the recovery code you saved earlier.", "meta"));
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
}

function showSettings(open: boolean): void {
  settings.hidden = !open;
  settingsButton.setAttribute("aria-expanded", String(open));
  if (open) {
    messageSources.open = false;
    openTab(null);
    tabs[0]?.focus();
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
    if (voice) cancelVoiceNote();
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
      return timed(el("div", entry.text, "msg user"), entry.at);
    case "reply": {
      const reply = el("div", undefined, "msg assistant");
      presentReply(reply, question, entry.text, steps);
      if (entry.result && showRecordedResult(question, entry.result)) reply.append(resultNode(entry.result));
      return timed(reply, entry.at, entry.response_ms);
    }
    case "tool":
      return toolNode(entry, taskId);
    case "failed": {
      const failed = timed(el("div", entry.reason, "msg error"), entry.at);
      if (entry.result) failed.append(resultNode(entry.result));
      return failed;
    }
  }
}

function addReplyResult(bubble: HTMLElement, result: Extract<TurnEvent, { type: "result" }>, question = ""): void {
  const footer = bubble.querySelector(":scope > .message-meta");
  if (showRecordedResult(question, result.text)) bubble.insertBefore(resultNode(result.text), footer);
  if (result.response_ms !== undefined) footer?.prepend(responseTime(result.response_ms));
}

function resultNode(text: string): HTMLElement {
  const result = el("p", `Recorded result: ${text}`, "runtime-result");
  result.setAttribute("aria-label", "Recorded result");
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
  let atChatEnd = true;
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
  body.scrollTop = body.scrollHeight;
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
  for (const node of historyNodes(next.task.chat)) addToLog(node);
  for (const node of after) addToLog(node);
  currentTask = id;
  void synchronizeChatScope(true);
  showTasks(false);
  if (next.task.waiting) askAgain(id);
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
    attachments.clear(); drawAttachments(); attachStatus.textContent = "";
    input.value = "";
    showTasks(false);
    input.focus();
  } catch (err) {
    if (tasksSection.hidden) show("error", String(err));
    else historyList.prepend(el("p", String(err), "error-text"));
  } finally {
    newThread.disabled = answering || storageLocked;
  }
}

// History holds previous threads. A follow-up keeps a link to its parent.
function clearConversation(from?: Element): void {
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

// The conversation the app closed on comes back while it is still going, and a
// confirmation card it was waiting on is asked again.
async function restoreConversation(): Promise<void> {
  const task = await invoke<TaskView | null>("current_task").catch(() => null);
  if (!task) return;
  currentTask = task.id;
  void synchronizeChatScope(true);
  for (const node of historyNodes(task.chat)) addToLog(node);
  if (task.waiting) askAgain(task.id);
}

// The model loads in the background; refresh the Models tab when it changes.
window.__TAURI__.event.listen("model-changed", () => {
  if (showing("models")) renderModels();
});
markPlatform();
void renderResearchScope();
setUpSpeech();
void refreshStorage().then(() => { if (!storageLocked) void restoreConversation(); });
