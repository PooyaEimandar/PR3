import { messageOf } from "./contracts.ts";
import init, { ModelDigest } from "./core/pr3_web.js";
import { cachedModel, changeModel, modelRoot, type DownloadUpdate, type ModelEntry } from "./model-store.ts";

const report = (update: DownloadUpdate) => postMessage(update);
const cancel = new AbortController();
const { signal } = cancel;

async function transfer(entry: ModelEntry, handle: FileSystemFileHandle) {
    const writer = await handle.createSyncAccessHandle();
    let bytes = writer.getSize();
    try {
        if (bytes > entry.size) { writer.truncate(0); bytes = 0; }
        if (bytes === entry.size) return;
        const url = "https://huggingface.co/" + entry.repo + "/resolve/" + entry.revision + "/" + encodeURIComponent(entry.file);
        const response = await fetch(url, {
            headers: bytes ? { Range: "bytes=" + bytes + "-" } : {},
            credentials: "omit", referrerPolicy: "no-referrer", cache: "no-store", signal,
        });
        if (response.status === 200) { writer.truncate(0); bytes = 0; }
        else if (response.status !== 206 ||
            response.headers.get("Content-Range") !== "bytes " + bytes + "-" + (entry.size - 1) + "/" + entry.size) {
            throw Error("Model host returned an unexpected response (HTTP " + response.status + ").");
        }
        let nextProgress = 0;
        if (!response.body) throw Error("Model host returned an empty response.");
        const reader = response.body.getReader();
        try {
            while (true) {
                const { value, done } = await reader.read();
                if (done) break;
                if (bytes + value.length > entry.size) throw Error("The download exceeds its catalog size.");
                const written = writer.write(value, { at: bytes });
                if (written !== value.length) throw Error("Browser storage could not save the full chunk.");
                bytes += written;
                if (bytes >= nextProgress) {
                    report({ stage: "Downloading", bytes });
                    nextProgress = bytes + 1048576;
                }
            }
        } finally { await reader.cancel().catch(() => {}); }
        if (bytes !== entry.size) throw Error("Download interrupted. Resume to continue.");
        writer.flush();
    } finally { writer.close(); }
}

async function download(entry: ModelEntry) {
    const root = await modelRoot();
    if ((await cachedModel(entry)).file) return;
    const dir = await root.getDirectoryHandle(entry.sha256, { create: true });
    try { await dir.removeEntry("ready"); } catch (e) { if (!(e instanceof DOMException) || e.name !== "NotFoundError") throw e; }
    const handle = await dir.getFileHandle(entry.file, { create: true });
    await transfer(entry, handle);
    signal.throwIfAborted();
    await init();
    let hash: ModelDigest | null = new ModelDigest();
    let bytes = 0;
    const file = await handle.getFile();
    try {
        for (let offset = 0; offset < file.size; offset += 4 * 1024 * 1024) {
            signal.throwIfAborted();
            const chunk = new Uint8Array(await file.slice(offset, offset + 4 * 1024 * 1024).arrayBuffer());
            hash.update(chunk);
            bytes += chunk.length;
            report({ stage: "Verifying", bytes });
        }
        const actual = hash.hex();
        hash = null; // hex consumes the Wasm object
        if (actual !== entry.sha256 || file.size !== entry.size) {
            await root.removeEntry(entry.sha256, { recursive: true });
            throw Error("SHA-256 verification failed. The downloaded copy was removed.");
        }
        signal.throwIfAborted();
        await dir.getFileHandle("ready", { create: true });
    } finally { hash?.free(); }
}

self.onmessage = async ({ data }: MessageEvent<ModelEntry | "cancel">) => {
    if (data === "cancel") { cancel.abort(); return; }
    try {
        await changeModel(data, () => download(data));
        report({ done: true });
    } catch (error) {
        report({ error: signal.aborted ? "Download paused." : messageOf(error) });
    }
};
