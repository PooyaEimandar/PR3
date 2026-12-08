import { cachedModel, catalog, removeModel } from "./model-store.js";

const byId = id => document.getElementById(id);
const size = n => n < 1e9 ? Math.round(n / 1e6) + " MB" : (n / 1e9).toFixed(2) + " GB";

export function modelLibrary(load, canLoad, activeDigest) {
    const select = byId("model-catalog");
    const state = byId("cache-state");
    const progress = byId("download-progress");
    let entries, selected, stored, worker, editing = false;
    function controls() {
        select.disabled = !entries || Boolean(worker) || editing;
        byId("download-model").hidden = !stored || Boolean(worker || stored.file);
        byId("download-model").disabled = editing;
        byId("download-model").textContent = stored?.bytes ? "Resume" : "Download";
        byId("pause-download").hidden = !worker;
        byId("use-model").hidden = !stored?.file || Boolean(worker);
        byId("use-model").disabled = !canLoad() || editing || activeDigest() === selected?.sha256;
        byId("delete-model").hidden = !stored?.bytes || Boolean(worker);
        byId("delete-model").disabled = editing || activeDigest() === selected?.sha256;
        byId("delete-model").textContent = stored?.file ? "Delete" : "Discard";
        progress.hidden = !worker;
    }
    async function refresh(note = "") {
        if (worker) return;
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
                select.replaceChildren(...entries.map((entry, i) => new Option(entry.file + " · " + size(entry.size), i)));
                selected = entries[0];
            }
            await refresh();
        } catch (error) { state.textContent = error.message; }
    });
    select.onchange = () => { selected = entries[select.selectedIndex]; void refresh(); };
    byId("download-model").onclick = () => {
        if (worker || editing) return;
        try {
            worker = new Worker(new URL("./download-worker.js", import.meta.url), { type: "module" });
        } catch (error) { state.textContent = "Could not start the model download. " + error.message; return; }
        progress.max = selected.size;
        progress.value = stored.bytes;
        byId("pause-download").disabled = false;
        state.textContent = "Connecting to Hugging Face…";
        controls();
        const finish = message => {
            worker.terminate();
            worker = null;
            void refresh(message);
        };
        worker.onmessage = ({ data }) => {
            if (data.done || data.error) { finish(data.error || "Downloaded and verified."); return; }
            progress.value = data.bytes;
            state.textContent = data.stage + " · " + size(data.bytes) + " of " + size(selected.size);
        };
        worker.onerror = () => finish("Model download worker failed. Try again.");
        worker.postMessage(selected);
    };
    byId("pause-download").onclick = () => {
        byId("pause-download").disabled = true;
        worker?.postMessage("cancel");
    };
    byId("use-model").onclick = async () => {
        if (editing || !canLoad()) return;
        // Check again in case another tab removed the copy after this pane opened.
        editing = true; controls();
        try {
            const { file } = await cachedModel(selected);
            if (!file) throw Error("The saved model is unavailable. Download it again.");
            await load(file, selected.sha256);
        } catch (error) { state.textContent = error.message; }
        finally { editing = false; await refresh(state.textContent); }
    };
    byId("delete-model").onclick = async () => {
        if (editing || !confirm("Remove the saved copy of " + selected.file + " from this browser?")) return;
        editing = true; controls();
        let notice;
        try { await removeModel(selected); notice = "Saved copy removed."; }
        catch (error) { notice = error.message; }
        editing = false;
        await refresh(notice);
    };
    return controls;
}
