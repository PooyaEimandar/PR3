import { messageOf, type LocalModel, type View } from "./contracts.ts";
import { byId } from "./elements.ts";
import { isWorkbook, workbookQueue } from "./workbook.ts";
import { composerDraft, fileDrops, preparingData } from "./composer.ts";
import { photosToExcel, photoQueue } from "./photos.ts";
import { askPdf, preview, type Pdf } from "./pdf.ts";
import { photoAdapter } from "./photo-adapter.ts";
import { openSession, runTurn } from "./host.ts";
import { markdown } from "./markdown.ts";
import { showWords } from "./numerals.ts";
import { localSpeech, messageActions, modelsShortcut } from "./message-actions.ts";
import { closeHistory, openSettings, updateModelNotice } from "./navigation.ts";
import { modelLibrary, previousModel, rememberModel } from "./model-library.ts";
import { resetWeb, searchForTurn } from "./search.ts";
import type { BrowserCore } from "./core/pr3_web.js";

const chat = byId("log");
const replies = messageActions(localSpeech);
const photos = photoAdapter();
const openPhotos = photosToExcel(photos);
const photoFiles = photoQueue(openPhotos, controls);
const workbooks = workbookQueue({
    modelsShortcut: () => modelsShortcut(openSettings),
    message: (kind, text) => entry(kind, kind === "user" ? "You" : "Workbook answer", text),
    async analyze(file, query, signal) {
        const answer = await photos.analyze(file, query, signal);
        if (answer.prompt) {
            if (!model) {
                answer.model_required = answer.title === "Workbook question";
            } else {
                try {
                    answer.reply = await model.fileReply("Workbook", answer.prompt, signal);
                } catch {
                    signal.throwIfAborted();
                    answer.notes.push("No supported model answer was available. Try a more specific question.");
                }
            }
            delete answer.prompt;
        }
        return answer;
    },
    revise: photos.revise,
    save: rows => photos.save(rows, false, true),
}, controls);
const message = byId("text", HTMLTextAreaElement);
const setDraft = composerDraft(message);
const picker = byId("model-file", HTMLInputElement);
const sendButton = byId("send", HTMLButtonElement);
const chooseModel = byId("choose-model", HTMLButtonElement);
const unload = byId("unload", HTMLButtonElement);
const clearChat = byId("clear", HTMLButtonElement);
const attachFile = byId("attach-file", HTMLButtonElement);
let core: BrowserCore;
let model: LocalModel | null = null;
let pdf: Pdf | null = null;
const pdfChip = byId("pdf-attachment");
// The open model's file, to go back to when another will not load.
let modelSource: { file: File; sha: string | null } | null = null;
let turn: AbortController | null = null;
let busy = true;
const libraryControls = modelLibrary(loadModel, () => !busy, () => model?.digest);

function controls() {
    libraryControls();
    message.disabled = busy;
    attachFile.disabled = busy || workbooks.busy || !!pdf;
    const remove = pdfChip.querySelector("button");
    if (remove) remove.disabled = busy;
    message.placeholder = turn || workbooks.busy ? "PR3 is answering…" : workbooks.pending ? "Ask about this workbook…" : pdf ? "Ask about this PDF…" : "Ask PR3…";
    sendButton.disabled = busy || workbooks.busy || !message.value.trim();
    sendButton.hidden = Boolean(turn);
    clearChat.disabled = busy || (!chat.childElementCount && !photoFiles.pending && !workbooks.pending);
    picker.disabled = busy || Boolean(model);
    chooseModel.disabled = picker.disabled;
    chooseModel.hidden = Boolean(model);
    unload.hidden = !model;
    unload.disabled = busy;
    byId("stop").hidden = !turn;
    byId("research-online", HTMLInputElement).disabled = busy || photoFiles.pending || workbooks.pending || !!pdf;
    byId("research-websites", HTMLInputElement).disabled = busy;
}

function entry(kind: string, label: string, content: string) {
    const now = new Date();
    const day = now.toLocaleDateString();
    const lastDay = chat.querySelector<HTMLElement>(".day.today");
    if (lastDay?.dataset.day !== day) {
        if (lastDay) {
            lastDay.textContent = lastDay.dataset.day ?? "";
            lastDay.classList.remove("today");
        }
        const marker = document.createElement("span");
        marker.className = "day today";
        marker.dataset.day = day;
        marker.textContent = "Today";
        chat.append(marker);
    }
    const block = document.createElement("div");
    block.className = "msg " + (kind === "reply" ? "assistant reply" : kind === "held" ? "approval held" : kind);
    block.setAttribute("aria-label", label);
    const body = document.createElement("div");
    body.className = "content";
    if (kind === "held") {
        const title = document.createElement("h2");
        title.textContent = label;
        block.append(title);
        body.classList.add("body");
    }
    if (kind === "reply") body.append(markdown(content));
    else showWords(body, content);
    block.append(body);
    if (kind === "model-required") block.append(modelsShortcut(openSettings));
    if (kind === "user") block.tabIndex = -1;
    const time = document.createElement("time");
    time.dateTime = now.toISOString();
    time.textContent = now.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
    const footer = document.createElement("div");
    footer.className = "message-meta";
    if (kind === "reply" || kind === "assistant") replies.add(block, footer);
    footer.append(time);
    block.append(footer);
    chat.append(block);
    chat.scrollTop = chat.scrollHeight;
    return block;
}

function show(action: View) {
    switch (action.type) {
        case "searching":
            byId("status").textContent = "Searching the web…";
            break;
        case "sources": {
            const box = document.createElement("section");
            box.className = "msg tool";
            box.setAttribute("aria-label", "Web sources");
            for (const [i, hit] of action.hits.entries()) {
                const details = document.createElement("details");
                details.className = "chat-source";
                const summary = document.createElement("summary");
                summary.textContent = "[" + (i + 1) + "] " + hit.title;
                const excerpt = document.createElement("p");
                excerpt.textContent = hit.excerpt;
                const link = document.createElement("a");
                link.href = hit.url; link.target = "_blank"; link.rel = "noopener noreferrer";
                link.textContent = new URL(hit.url).hostname;
                details.append(summary, excerpt, link);
                box.append(details);
            }
            chat.append(box);
            byId("status").textContent = "Reading sources…";
            break;
        }
        case "held":
            entry("held", "Approval required · " + action.name, action.args.note ?? JSON.stringify(action.args));
            break;
        case "reply":
            entry("reply", "PR3", action.content);
            break;
        case "cut":
            entry("tool", "Length limit", "This answer reached the length limit. Say “continue” for the rest.");
            break;
        case "failed":
            if (action.model_required) entry("model-required", "PR3", action.reason);
            else entry("error", "Turn ended", action.reason);
            break;
        case "trace": {
            const details = document.createElement("details");
            details.className = "msg tool trace";
            const summary = document.createElement("summary");
            summary.textContent = "Turn trace · " + action.steps.length + " steps · " + action.total_tokens + " tokens";
            const data = document.createElement("pre");
            data.textContent = JSON.stringify(action, null, 2);
            details.append(summary, data);
            chat.append(details);
            break;
        }
    }
    chat.scrollTop = chat.scrollHeight;
}

async function send(text: string) {
    if (!text || busy) return;
    const command = workbooks.consume(text) ?? photoFiles.consume(text);
    if (command) {
        byId("message-sources", HTMLDetailsElement).open = false;
        if (command === "opened") setDraft("");
        controls();
        return;
    }
    let search;
    try { if (!pdf) search = searchForTurn(text); }
    catch (error) {
        byId("message-sources", HTMLDetailsElement).open = true;
        byId("chat-sources", HTMLDetailsElement).open = true;
        byId("research-scope").textContent = messageOf(error);
        byId("research-websites", HTMLInputElement).focus();
        return;
    }
    busy = true;
    turn = new AbortController();
    controls();
    byId("message-sources", HTMLDetailsElement).open = false;
    setDraft("");
    entry("user", "You", text);
    byId("status").textContent = "Running…";
    byId("status").classList.remove("ready");
    try {
        if (pdf) {
            const answer = await askPdf(pdf, text, model, turn.signal);
            turn.signal.throwIfAborted();
            // Only the model's prose is Markdown. Preserve literal text from the file.
            if (model) entry("reply", "PDF answer", answer);
            else {
                const block = entry("model-required", "PDF answer", "Load a model first to answer questions about this PDF.");
                const matches = document.createElement("details");
                matches.setAttribute("aria-label", "Matching passages");
                const label = document.createElement("summary");
                label.textContent = "Matching passages";
                const passages = document.createElement("div");
                showWords(passages, answer);
                matches.append(label, passages);
                block.querySelector(".message-meta")?.before(matches);
            }
        } else {
            await runTurn(core, text, model, turn.signal, show, search);
        }
    } catch (error) {
        entry("error", "Turn ended", messageOf(error));
    } finally {
        turn = null;
        busy = false;
        controls();
        byId("status").textContent = "Ready";
        byId("status").classList.add("ready");
        if (!chat.hidden && byId("settings").hidden) message.focus();
    }
}

byId("composer").addEventListener("submit", event => {
    event.preventDefault();
    void send(message.value.trim());
});
message.addEventListener("input", controls);
byId("stop").addEventListener("click", () => turn?.abort());

clearChat.addEventListener("click", async () => {
    busy = true;
    controls();
    try {
        const fresh = await openSession();
        core.free();
        core = fresh;
        replies.stop();
        chat.replaceChildren();
        photoFiles.clear();
        workbooks.clear();
        pdf = null;
        photos.clearPdf();
        pdfChip.replaceChildren();
        resetWeb();
        closeHistory();
        setDraft("");
    } finally {
        busy = false;
        controls();
        message.focus();
    }
});

async function openPdf(file: File) {
    busy = true;
    const controller = new AbortController();
    turn = controller;
    const status = byId("status");
    status.classList.remove("ready");
    const progress = preparingData(status);
    controls();
    try {
        const documentText = await photos.pdf(file, controller.signal, progress);
        controller.signal.throwIfAborted();
        const block = entry("pdf", "PDF", documentText.notice ? file.name + "\n" + documentText.notice : file.name);
        block.append(preview(documentText));
        const remove = document.createElement("button");
        remove.type = "button";
        remove.className = "file-chip";
        remove.textContent = file.name + " ×";
        remove.setAttribute("aria-label", "Deselect " + file.name);
        remove.onclick = () => { pdf = null; pdfChip.replaceChildren(); controls(); };
        pdf = documentText;
        pdfChip.replaceChildren(remove);
    } catch (error) {
        if (!controller.signal.aborted) entry("error", "PDF", messageOf(error));
    } finally {
        turn = null;
        busy = false;
        status.textContent = "Ready";
        status.classList.add("ready");
        controls();
        message.focus();
    }
}

const attachments = byId("attachment-picker", HTMLInputElement);
attachments.onchange = () => {
    const files = Array.from(attachments.files ?? []);
    attachments.value = "";
    attachFiles(files);
};
fileDrops(() => {
    if (attachFile.disabled || !byId("settings").hidden || !byId("tasks").hidden) return;
    return {
        label: "Drop to attach",
        add: attachFiles,
        error: message => { entry("error", "Files", message); },
    };
});
function attachFiles(files: File[]) {
    if (busy || pdf || attachFile.disabled || !files.length) return;
    if (files.length === 1 && files[0] && /\.gguf$/i.test(files[0].name) && !photoFiles.pending && !workbooks.pending) {
        void loadModel(files[0]);
        return;
    }
    const online = byId("research-online", HTMLInputElement);
    online.checked = false;
    online.dispatchEvent(new Event("change"));
    if (files.some(file => /\.pdf$/i.test(file.name) || file.type === "application/pdf")) {
        if (workbooks.pending || photoFiles.pending || files.length !== 1 || !files[0]) {
            entry("error", "PDF", "Choose one PDF separately from other files.");
        } else {
            void openPdf(files[0]);
        }
        return;
    }
    if (workbooks.pending || files.some(isWorkbook)) {
        workbooks.attach(files, photoFiles.pending);
    } else {
        photoFiles.attach(files);
    }
    message.focus();
}
chooseModel.onclick = () => picker.click();
picker.addEventListener("change", async () => {
    const file = picker.files?.[0];
    if (file) await loadModel(file);
});
async function loadModel(file: File, sha: string | null = null) {
    if (busy) return;
    busy = true;
    controls();
    updateModelNotice(file.name, true);
    byId("model-status").textContent = "Loading " + file.name + "…";
    try {
        const { openModel, requireModelFile } = await import("./model.ts");
        // A replacement must pass validation before closing the current model.
        // openModel also checks the header for an initial load or restore.
        if (model) await requireModelFile(file);
        // Two models rarely fit in a tab, so the open one makes room first.
        const previous = modelSource;
        if (model) { await model.close(); model = null; modelSource = null; }
        try {
            model = await openModel(file, sha);
            modelSource = { file, sha };
        } catch (error) {
            if (previous) {
                byId("model-status").textContent = "Going back to " + previous.file.name + "…";
                model = await openModel(previous.file, previous.sha).catch(() => null);
                modelSource = model && previous;
            }
            throw error;
        }
        rememberModel(sha);
        byId("mode").textContent = model.name;
        byId("model-help").textContent = "Runs on this device.";
        byId("model-status").textContent = "Model ready";
    } catch (error) {
        if (!model) rememberModel(null);
        byId("mode").textContent = model?.name ?? "No model loaded";
        if (!model) byId("model-help").textContent = "Download a model or open a GGUF file.";
        byId("model-status").textContent = "Model load failed. " + messageOf(error)
            + (model ? " Still using " + model.name + "." : "");
    } finally {
        updateModelNotice(model?.name ?? null);
        picker.value = "";
        busy = false;
        controls();
    }
}
unload.addEventListener("click", async () => {
    busy = true;
    controls();
    try {
        await model?.close();
        byId("model-status").textContent = "Model unloaded";
    } catch (error) {
        byId("model-status").textContent = messageOf(error);
    } finally {
        model = null;
        modelSource = null;
        rememberModel(null);
        updateModelNotice(null);
        byId("mode").textContent = "No model loaded";
        byId("model-help").textContent = "Download a model or open a GGUF file.";
        busy = false;
        controls();
    }
});

try {
    const [session, previous] = await Promise.all([openSession(), previousModel().catch(() => null)]);
    core = session;
    busy = false;
    if (previous) await loadModel(previous.file, previous.sha);
    else updateModelNotice(null);
    controls();
    byId("status").textContent = "Ready";
    byId("status").classList.add("ready");
} catch (error) {
    updateModelNotice(null);
    byId("status").textContent = "Could not start PR3. " + messageOf(error);
}
