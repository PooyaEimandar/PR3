import { messageOf } from "./contracts.ts";
import { byId } from "./elements.ts";
import { cachedModel, catalog, removeModel, type ModelEntry, type DownloadUpdate } from "./model-store.ts";

export function rememberModel(sha: string | null) {
    try {
        if (sha) localStorage.setItem("pr3.activeModel", sha);
        else localStorage.removeItem("pr3.activeModel");
    } catch { /* Model selection still works for this tab. */ }
}

export async function previousModel() {
    let sha;
    try { sha = localStorage.getItem("pr3.activeModel"); } catch { return null; }
    if (!sha) return null;
    const entry = (await catalog()).find(entry => entry.sha256 === sha);
    const file = entry && (await cachedModel(entry)).file;
    if (!file) { rememberModel(null); return null; }
    return { file, sha };
}

const size = (n: number) => n < 1e9 ? Math.round(n / 1e6) + " MB" : (n / 1e9).toFixed(2) + " GB";

export function modelLibrary(load: (file: File, sha: string) => Promise<void>, canLoad: () => boolean,
    activeDigest: () => string | null | undefined) {
    const select = byId("model-catalog", HTMLSelectElement);
    const state = byId("cache-state");
    const progress = byId("download-progress", HTMLProgressElement);
    const download = byId("download-model", HTMLButtonElement);
    const pause = byId("pause-download", HTMLButtonElement);
    const use = byId("use-model", HTMLButtonElement);
    const remove = byId("delete-model", HTMLButtonElement);
    let entries: ModelEntry[] | undefined;
    let selected: ModelEntry | undefined;
    let stored: Awaited<ReturnType<typeof cachedModel>> | null = null;
    let worker: Worker | null = null;
    let editing = false;
    function controls() {
        const active = activeDigest() === selected?.sha256;
        select.disabled = !entries || Boolean(worker) || editing;
        download.hidden = !stored || Boolean(worker || stored.file);
        download.disabled = editing;
        download.textContent = stored?.bytes ? "Resume" : "Download";
        pause.hidden = !worker;
        use.hidden = !stored?.file || Boolean(worker);
        use.disabled = !canLoad() || editing || active;
        remove.hidden = !stored?.bytes || Boolean(worker);
        remove.disabled = editing || active;
        remove.textContent = stored?.file ? "Delete" : "Discard";
        progress.hidden = !worker;
    }
    async function refresh(note = "") {
        if (worker || !selected) return;
        const entry = selected;
        stored = null;
        controls();
        try {
            const snapshot = await cachedModel(entry);
            if (entry !== selected || worker) return;
            stored = snapshot;
            state.textContent = note || (stored.file ? "Downloaded and verified."
                : stored.bytes ? size(stored.bytes) + " saved. Resume to continue." : "Download from Hugging Face.");
        } catch (error) {
            if (entry === selected) state.textContent = "Browser storage is unavailable. Choose a GGUF file instead.";
        }
        controls();
    }
    byId("models").addEventListener("pane-open", async () => {
        if (worker || editing) return;
        try {
            if (!entries) {
                entries = await catalog();
                select.replaceChildren(...entries.map((entry, i) => new Option(entry.file + " · " + size(entry.size), String(i))));
                selected = entries[0];
                if (!selected) throw Error("No compatible models are available.");
            }
            await refresh();
        } catch (error) { state.textContent = messageOf(error); }
    });
    select.onchange = () => { selected = entries?.[select.selectedIndex]; void refresh(); };
    download.onclick = () => {
        if (worker || editing || !stored || !selected) return;
        const entry = selected;
        try {
            worker = new Worker(new URL("./download-worker.js", import.meta.url), { type: "module" });
        } catch (error) { state.textContent = "Could not start the model download. " + messageOf(error); return; }
        progress.max = entry.size;
        progress.value = stored.bytes;
        pause.disabled = false;
        state.textContent = "Connecting to Hugging Face…";
        controls();
        const finish = (message: string) => {
            worker?.terminate();
            worker = null;
            void refresh(message);
        };
        worker.onmessage = ({ data }: MessageEvent<DownloadUpdate>) => {
            if ("error" in data) return finish(data.error);
            if ("done" in data) return finish("Downloaded and verified.");
            progress.value = data.bytes;
            state.textContent = data.stage + " · " + size(data.bytes) + " of " + size(entry.size);
        };
        worker.onerror = () => finish("Model download worker failed. Try again.");
        worker.postMessage(entry);
    };
    pause.onclick = () => {
        pause.disabled = true;
        worker?.postMessage("cancel");
    };
    use.onclick = async () => {
        if (!selected || editing || !canLoad()) return;
        // Check again in case another tab removed the copy after this pane opened.
        editing = true; controls();
        try {
            const { file } = await cachedModel(selected);
            if (!file) throw Error("The saved model is unavailable. Download it again.");
            await load(file, selected.sha256);
        } catch (error) { state.textContent = messageOf(error); }
        finally { editing = false; await refresh(state.textContent); }
    };
    remove.onclick = async () => {
        if (!selected || editing || !confirm("Remove the saved copy of " + selected.file + " from this browser?")) return;
        editing = true; controls();
        let notice;
        try { await removeModel(selected); notice = "Saved copy removed."; }
        catch (error) { notice = messageOf(error); }
        editing = false;
        await refresh(notice);
    };
    return controls;
}
