export interface ModelEntry {
    file: string;
    repo: string;
    revision: string;
    size: number;
    sha256: string;
    shards?: unknown[];
}
export type DownloadUpdate =
    | { stage: "Downloading" | "Verifying"; bytes: number }
    | { done: true }
    | { error: string };

// A checksum names a private directory. Its ready marker is created only after
// the complete cached file matches the release catalog.
export async function catalog() {
    const res = await fetch(new URL("./models.json", import.meta.url));
    if (!res.ok) throw Error("Could not load the model catalog.");
    // The browser loads one file in one Wasm address space. The first shard
    // of a large model can be small enough to look like a standalone model.
    const entries: Record<string, ModelEntry> = await res.json();
    return Object.values(entries).filter(entry => !entry.shards?.length && entry.size < 2 ** 32)
        .sort((a, b) => a.size - b.size);
}

export async function modelRoot() {
    const root = await navigator.storage.getDirectory();
    return root.getDirectoryHandle("pr3-models", { create: true });
}

export async function cachedModel(entry: ModelEntry) {
    try {
        const dir = await (await modelRoot()).getDirectoryHandle(entry.sha256);
        const file = await (await dir.getFileHandle(entry.file)).getFile();
        if (file.size === entry.size) {
            try {
                await dir.getFileHandle("ready");
                return { bytes: file.size, file };
            } catch (error) { if (!(error instanceof DOMException) || error.name !== "NotFoundError") throw error; }
        }
        return { bytes: file.size, file: null };
    } catch (error) {
        if (!(error instanceof DOMException) || error.name !== "NotFoundError") throw error;
        return { bytes: 0, file: null };
    }
}

export function changeModel(entry: ModelEntry, operation: () => Promise<void>) {
    return navigator.locks.request("pr3-model-" + entry.sha256, { ifAvailable: true }, lock => {
        if (!lock) throw Error("Another tab is changing this model.");
        return operation();
    });
}

export function removeModel(entry: ModelEntry) {
    return changeModel(entry, async () => (await modelRoot()).removeEntry(entry.sha256, { recursive: true }));
}
