// A checksum names a private directory. Its ready marker is created only after
// the complete cached file matches the release catalog.
export async function catalog() {
    const res = await fetch(new URL("./models.json", import.meta.url));
    if (!res.ok) throw Error("Could not load the model catalog.");
    // The browser loads one file in one Wasm address space. The first shard
    // of a large model can be small enough to look like a standalone model.
    return Object.values(await res.json()).filter(entry => !entry.shards?.length && entry.size < 2 ** 32)
        .sort((a, b) => a.size - b.size);
}

export function rememberModel(sha) {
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

export async function modelRoot() {
    const root = await navigator.storage.getDirectory();
    return root.getDirectoryHandle("pr3-models", { create: true });
}

export async function cachedModel(entry) {
    try {
        const dir = await (await modelRoot()).getDirectoryHandle(entry.sha256);
        const file = await (await dir.getFileHandle(entry.file)).getFile();
        if (file.size === entry.size) {
            try {
                await dir.getFileHandle("ready");
                return { bytes: file.size, file };
            } catch (error) { if (error.name !== "NotFoundError") throw error; }
        }
        return { bytes: file.size, file: null };
    } catch (error) {
        if (error.name !== "NotFoundError") throw error;
        return { bytes: 0, file: null };
    }
}

export function changeModel(entry, operation) {
    return navigator.locks.request("pr3-model-" + entry.sha256, { ifAvailable: true }, lock => {
        if (!lock) throw Error("Another tab is changing this model.");
        return operation();
    });
}

export function removeModel(entry) {
    return changeModel(entry, async () => (await modelRoot()).removeEntry(entry.sha256, { recursive: true }));
}
