// No search, model, storage or HTTP clients. The worker only gets local pixels
// and workbook data. Construct it before the user goes offline.
export function photoAdapter() {
    const pending = new Map();
    let ticket = 0;
    const composer = document.getElementById("composer");
    const unavailable = workbook => Error(workbook ? "Workbook reader unavailable. Reload PR3." : "Photo engine unavailable. Reload PR3.");
    let worker;
    function failed() {
        composer.dataset.photosReady = "false";
        worker?.terminate();
        worker = null;
        for (const { reject, workbook } of pending.values()) reject(unavailable(workbook));
        pending.clear();
    }
    // A browser that blocks module workers should still be able to start chat.
    try {
        worker = new Worker(new URL("photo-worker.js", import.meta.url), { type: "module" });
        worker.onerror = worker.onmessageerror = failed;
        worker.onmessage = receive;
    } catch {
        failed();
    }
    function receive({ data }) {
        if ("ready" in data) {
            if (data.ready) composer.dataset.photosReady = "true";
            else failed();
            return;
        }
        const job = pending.get(data.id);
        pending.delete(data.id);
        if (!job) return;
        if (data.error) job.reject(Error(data.error));
        else job.resolve(data.result);
    }
    function request(payload, signal) {
        return new Promise((resolve, reject) => {
            const workbook = Boolean(payload.workbook || payload.report);
            if (!worker) return reject(unavailable(workbook));
            signal?.throwIfAborted();
            const id = ++ticket;
            const abort = () => {
                pending.delete(id);
                reject(Error(workbook ? "Workbook closed." : "Photo review closed."));
            };
            signal?.addEventListener("abort", abort, { once: true });
            const finish = callback => value => {
                signal?.removeEventListener("abort", abort);
                callback(value);
            };
            pending.set(id, { workbook, resolve: finish(resolve), reject: finish(reject) });
            try {
                worker.postMessage({ id, ...payload }, payload.workbook ? [payload.workbook.bytes.buffer] : []);
            } catch (error) {
                pending.delete(id);
                finish(reject)(error);
            }
        });
    }
    return {
        async analyze(file, query, signal) {
            const bytes = new Uint8Array(await file.arrayBuffer());
            return request({ workbook: { bytes, ...query } }, signal);
        },
        scan: (image, signal) => request({ image }, signal),
        async revise(file, edits) {
            const bytes = new Uint8Array(await file.arrayBuffer());
            return download(await request({ workbook: { bytes, edits } }), "PR3 Revised.xlsx");
        },
        async save(rows, numbers, report = false) {
            const bytes = await request({ rows, numbers, report });
            return download(bytes, report ? "PR3 Analysis.xlsx" : "PR3 Photos.xlsx");
        },
    };
    function download(bytes, name) {
        const type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
        const link = document.createElement("a");
        link.href = URL.createObjectURL(new Blob([bytes], { type }));
        link.download = name;
        document.body.append(link);
        link.click();
        link.remove();
        setTimeout(() => URL.revokeObjectURL(link.href), 10000);
        return "Workbook ready. Check your downloads.";
    }
}
