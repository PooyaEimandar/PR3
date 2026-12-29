import { byId } from "./elements.ts";
import { coreModule } from "./core-module.ts";
import type { Edit, Pixels, PhotoRow, Question } from "./attachment-types.ts";
import type { Payload, Reply, Results } from "./photo-jobs.ts";

interface Pending {
    unavailable: Error;
    progress: ((page: number, total: number) => void) | undefined;
    resolve(value: Results[keyof Results]): void;
    reject(error: unknown): void;
}

// No search, model, storage or HTTP clients. The worker only gets local pixels
// and selected files. Construct it before the user goes offline.
export function photoAdapter() {
    const pending = new Map<number, Pending>();
    // The preview already lives in this chat. Reuse just the latest complete
    // document in memory, keyed by its contents rather than file metadata.
    let lastPdf: { digest: string; result: Results["pdf"] } | undefined;
    let ticket = 0;
    const composer = byId("composer");
    const unavailable = (workbook: boolean) => Error(workbook ? "Workbook reader unavailable. Reload PR3." : "Photo engine unavailable. Reload PR3.");
    let worker: Worker | null = null;
    function failed() {
        composer.dataset.photosReady = "false";
        worker?.terminate();
        worker = null;
        for (const job of pending.values()) job.reject(job.unavailable);
        pending.clear();
    }
    // A browser that blocks module workers should still be able to start chat.
    try {
        worker = new Worker(new URL("photo-worker.js", import.meta.url), { type: "module" });
        worker.onerror = worker.onmessageerror = failed;
        worker.onmessage = receive;
        coreModule.then(module => {
            try { worker?.postMessage({ kind: "init", module }); }
            catch { worker?.postMessage({ kind: "init" }); }
        }).catch(failed);
    } catch {
        failed();
    }
    function receive({ data }: MessageEvent<Reply>) {
        if ("ready" in data) {
            if (data.ready) composer.dataset.photosReady = "true";
            else failed();
            return;
        }
        const job = pending.get(data.id);
        if ("page" in data) {
            job?.progress?.(data.page, data.total);
            return;
        }
        pending.delete(data.id);
        if (!job) return;
        if ("error" in data) job.reject(Error(data.error));
        else job.resolve(data.result);
    }
    function request<P extends Payload>(payload: P, signal?: AbortSignal, progress?: Pending["progress"]): Promise<Results[P["kind"]]> {
        return new Promise((resolve, reject) => {
            const workbook = payload.kind === "analyze" || payload.kind === "revise" ||
                (payload.kind === "save" && payload.report);
            const failure = payload.kind === "pdf" ? Error("PDF reader unavailable. Reload PR3.") : unavailable(workbook);
            if (!worker) return reject(failure);
            signal?.throwIfAborted();
            const id = ++ticket;
            const abort = () => {
                pending.delete(id);
                if (payload.kind === "pdf") {
                    worker?.postMessage({ kind: "cancel", id });
                    return reject(Error("PDF import stopped."));
                }
                reject(Error(workbook ? "Workbook closed." : "Photo review closed."));
            };
            signal?.addEventListener("abort", abort, { once: true });
            const finish = () => signal?.removeEventListener("abort", abort);
            pending.set(id, {
                unavailable: failure, progress,
                // Each worker reply carries the unique ticket of this request.
                resolve(value) { finish(); resolve(value as Results[P["kind"]]); },
                reject(error) { finish(); reject(error); },
            });
            try {
                worker.postMessage({ id, ...payload }, "bytes" in payload ? [payload.bytes.buffer] : []);
            } catch (error) {
                pending.delete(id);
                finish();
                reject(error);
            }
        });
    }
    return {
        clearPdf() { lastPdf = undefined; },
        async pdf(file: File, signal: AbortSignal, progress: NonNullable<Pending["progress"]>) {
            if (file.size > 64 * 1024 * 1024) throw Error("Maximum file size is 64 MiB.");
            signal.throwIfAborted();
            const bytes = new Uint8Array(await file.arrayBuffer());
            signal.throwIfAborted();
            const hash = await crypto.subtle?.digest("SHA-256", bytes).catch(() => null);
            signal.throwIfAborted();
            const digest = hash && new Uint8Array(hash).join(",");
            if (digest && lastPdf?.digest === digest) return lastPdf.result;
            const result = await request({ kind: "pdf", bytes }, signal, progress);
            signal.throwIfAborted();
            lastPdf = digest ? { digest, result } : undefined;
            return result;
        },
        async analyze(file: File, query: Question, signal: AbortSignal) {
            const bytes = new Uint8Array(await file.arrayBuffer());
            return request({ kind: "analyze", bytes, ...query }, signal);
        },
        scan: (image: Pixels, signal: AbortSignal) => request({ kind: "scan", image }, signal),
        async revise(file: File, edits: Edit[]) {
            const bytes = new Uint8Array(await file.arrayBuffer());
            return download(await request({ kind: "revise", bytes, edits }), "PR3 Revised.xlsx");
        },
        async save(rows: PhotoRow[] | string[][], numbers: boolean, report = false) {
            const bytes = await request({ kind: "save", rows, numbers, report });
            return download(bytes, report ? "PR3 Analysis.xlsx" : "PR3 Photos.xlsx");
        },
    };
    function download(bytes: Uint8Array, name: string) {
        if (!(bytes.buffer instanceof ArrayBuffer)) throw Error("Unexpected workbook buffer.");
        const view = new Uint8Array(bytes.buffer, bytes.byteOffset, bytes.byteLength);
        const type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
        const link = document.createElement("a");
        link.href = URL.createObjectURL(new Blob([view], { type }));
        link.download = name;
        document.body.append(link);
        link.click();
        link.remove();
        setTimeout(() => URL.revokeObjectURL(link.href), 10000);
        return "Workbook ready. Check your downloads.";
    }
}
