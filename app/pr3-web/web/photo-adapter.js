// No search, model, storage or HTTP clients. The worker only gets local pixels
// and reviewed text. Construct it before the user goes offline.
export function photoAdapter() {
    const pending = new Map();
    let ticket = 0;
    const composer = document.getElementById("composer");
    const unavailable = () => Error("Photo engine unavailable. Reload PR3.");
    let worker;
    function failed() {
        composer.dataset.photosReady = "false";
        worker?.terminate();
        worker = null;
        for (const { reject } of pending.values()) reject(unavailable());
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
            if (!worker) return reject(unavailable());
            signal?.throwIfAborted();
            const id = ++ticket;
            const abort = () => {
                pending.delete(id);
                reject(Error("Photo review closed."));
            };
            signal?.addEventListener("abort", abort, { once: true });
            const finish = callback => value => {
                signal?.removeEventListener("abort", abort);
                callback(value);
            };
            pending.set(id, { resolve: finish(resolve), reject: finish(reject) });
            try {
                worker.postMessage({ id, ...payload });
            } catch (error) {
                pending.delete(id);
                finish(reject)(error);
            }
        });
    }
    return {
        scan: (image, signal) => request({ image }, signal),
        async save(rows, numbers) {
            const bytes = await request({ rows, numbers });
            const type = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet";
            const link = document.createElement("a");
            link.href = URL.createObjectURL(new Blob([bytes], { type }));
            link.download = "PR3 Photos.xlsx";
            document.body.append(link);
            link.click();
            link.remove();
            setTimeout(() => URL.revokeObjectURL(link.href), 10000);
            return "Workbook ready. Check your downloads.";
        },
    };
}
