import { isWorkbook, workbookQueue } from "./workbook.js";
import { photosToExcel, photoQueue } from "./photos.js";
import { photoAdapter } from "./photo-adapter.js";
import { openSession, runTurn } from "./host.js";
import { markdown } from "./markdown.js";
import { closeHistory } from "./navigation.js";
import { modelLibrary } from "./model-library.js";
import { previousModel, rememberModel } from "./model-store.js";
import { resetWeb, searchForTurn } from "./search.js";

const byId = id => document.getElementById(id);
const chat = byId("log");
const photos = photoAdapter();
const openPhotos = photosToExcel(photos);
const photoFiles = photoQueue(openPhotos, controls);
const workbooks = workbookQueue({
    message: (kind, text) => entry(kind, kind === "user" ? "You" : "Workbook answer", text),
    async analyze(file, query, signal) {
        const answer = await photos.analyze(file, query, signal);
        if (answer.prompt) {
            if (!model) {
                if (answer.title === "Workbook question") answer.notes.push("Load a local model in Settings for open-ended questions.");
            } else {
                try {
                    answer.reply = await model.workbookReply(answer.prompt, signal);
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
const message = byId("text");
const picker = byId("model-file");
let core, model, turn;
let busy = true;
const libraryControls = modelLibrary(loadModel, () => !busy, () => model?.digest);

function controls() {
    libraryControls();
    message.disabled = busy;
    byId("attach-file").disabled = busy || workbooks.busy;
    message.placeholder = turn || workbooks.busy ? "PR3 is answering…" : workbooks.pending ? "Ask about this workbook…" : "Ask PR3…";
    byId("send").disabled = busy || workbooks.busy || !message.value.trim();
    byId("send").hidden = Boolean(turn);
    byId("clear").disabled = busy || (!chat.childElementCount && !photoFiles.pending && !workbooks.pending);
    picker.disabled = busy || Boolean(model);
    byId("choose-model").disabled = picker.disabled;
    byId("choose-model").hidden = Boolean(model);
    byId("unload").hidden = !model;
    byId("unload").disabled = busy;
    byId("stop").hidden = !turn;
    byId("research-online").disabled = busy || photoFiles.pending || workbooks.pending;
    byId("research-websites").disabled = busy;
}

function entry(kind, label, content) {
    const now = new Date();
    const day = now.toLocaleDateString();
    const lastDay = chat.querySelector(".day.today");
    if (lastDay?.dataset.day !== day) {
        if (lastDay) {
            lastDay.textContent = lastDay.dataset.day;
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
    else body.textContent = content;
    block.append(body);
    if (kind === "user") block.tabIndex = -1;
    const time = document.createElement("time");
    time.className = "message-meta";
    time.dateTime = now.toISOString();
    time.textContent = now.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
    block.append(time);
    chat.append(block);
    chat.scrollTop = chat.scrollHeight;
    return block;
}

function show(action) {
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
        case "failed":
            entry("error", "Turn ended", action.reason);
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

async function send(text) {
    if (!text || busy) return;
    const command = workbooks.consume(text) ?? photoFiles.consume(text);
    if (command) {
        byId("message-sources").open = false;
        if (command === "opened") message.value = "";
        controls();
        return;
    }
    let search;
    try { search = searchForTurn(text); }
    catch (error) {
        byId("message-sources").open = true;
        byId("chat-sources").open = true;
        byId("research-scope").textContent = String(error.message ?? error);
        byId("research-websites").focus();
        return;
    }
    busy = true;
    turn = new AbortController();
    controls();
    byId("message-sources").open = false;
    message.value = "";
    entry("user", "You", text);
    byId("status").textContent = "Running…";
    byId("status").classList.remove("ready");
    try {
        await runTurn(core, text, model, turn.signal, show, search);
    } catch (error) {
        entry("error", "Turn ended", String(error.message ?? error));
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

byId("clear").addEventListener("click", async () => {
    busy = true;
    controls();
    try {
        const fresh = await openSession();
        core.free();
        core = fresh;
        chat.replaceChildren();
        photoFiles.clear();
        workbooks.clear();
        resetWeb();
        closeHistory();
        message.value = "";
    } finally {
        busy = false;
        controls();
        message.focus();
    }
});

byId("attachment-picker").onchange = event => {
    const files = Array.from(event.target.files);
    event.target.value = "";
    if (busy || !files.length) return;
    if (files.length === 1 && /\.gguf$/i.test(files[0].name) && !photoFiles.pending && !workbooks.pending) {
        void loadModel(files[0]);
        return;
    }
    const online = byId("research-online");
    online.checked = false;
    online.dispatchEvent(new Event("change"));
    if (workbooks.pending || files.some(isWorkbook)) {
        workbooks.attach(files, photoFiles.pending);
    } else {
        photoFiles.attach(files);
    }
    message.focus();
};
byId("choose-model").onclick = () => picker.click();
picker.addEventListener("change", async () => {
    const file = picker.files[0];
    if (file) await loadModel(file);
});
async function loadModel(file, sha = null) {
    if (busy) return;
    busy = true;
    controls();
    byId("model-status").textContent = "Loading " + file.name + "…";
    try {
        const { openModel } = await import("./model.js");
        if (model) { await model.close(); model = null; }
        model = await openModel(file, sha);
        rememberModel(sha);
        byId("mode").textContent = model.name;
        byId("model-help").textContent = "This model generates replies on your device.";
        byId("model-status").textContent = "Model ready";
    } catch (error) {
        rememberModel(null);
        byId("mode").textContent = model?.name ?? "No model loaded";
        if (!model) byId("model-help").textContent = "Download a model or choose a GGUF file to chat on this device.";
        byId("model-status").textContent = "Model load failed. " + String(error.message ?? error);
    } finally {
        picker.value = "";
        busy = false;
        controls();
    }
}
byId("unload").addEventListener("click", async () => {
    busy = true;
    controls();
    try {
        await model.close();
        byId("model-status").textContent = "Model unloaded";
    } catch (error) {
        byId("model-status").textContent = String(error.message ?? error);
    } finally {
        model = null;
        rememberModel(null);
        byId("mode").textContent = "No model loaded";
        byId("model-help").textContent = "Download a model or choose a GGUF file to chat on this device.";
        busy = false;
        controls();
    }
});

try {
    core = await openSession();
    const previous = await previousModel().catch(() => null);
    busy = false;
    if (previous) await loadModel(previous.file, previous.sha);
    controls();
    byId("status").textContent = "Ready";
    byId("status").classList.add("ready");
} catch (error) {
    byId("status").textContent = "Could not start PR3. " + String(error.message ?? error);
}
