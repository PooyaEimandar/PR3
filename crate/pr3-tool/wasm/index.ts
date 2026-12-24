/** Run a packaged PR3 tool in its own browser worker. Resolves to the tool's UTF-8 result. */
export async function runWasmTool(name: string, args: { expression?: unknown; seed?: unknown },
    { signal, timeoutMs = 10000 }: { signal?: AbortSignal; timeoutMs?: number } = {}): Promise<string> {
    let value: string;
    if (name === "calculate") {
        if (typeof args?.expression !== "string") throw new Error("missing 'expression'");
        value = args.expression;
    } else if (name === "simulate_particles") {
        const seed = args?.seed === undefined ? 42 : args.seed;
        if (typeof seed !== "number" || !Number.isInteger(seed) || seed < 0 || seed > 65535) throw new Error("seed must be an integer from 0 to 65535");
        value = String(seed);
    } else {
        throw new Error("Unknown Wasm tool");
    }
    if (signal?.aborted) throw new DOMException("Tool cancelled", "AbortError");
    if (!Number.isInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 10000) {
        throw new RangeError("timeoutMs must be between 1 and 10000");
    }
    if (value.length > 256) throw new Error("expression is longer than 256 characters");
    const input = new TextEncoder().encode(value);
    if (input.length > 256) throw new Error("expression is longer than 256 characters");

    const workerUrl = new URL("./worker.js", import.meta.url);
    if (name === "simulate_particles") workerUrl.searchParams.set("tool", name);
    const worker = new Worker(workerUrl, { type: "module" });
    let timer: number | undefined;
    let abort: (() => void) | undefined;
    try {
        return await new Promise<string>((resolve, reject) => {
            abort = () => reject(new DOMException("Tool cancelled", "AbortError"));
            signal?.addEventListener("abort", abort, { once: true });
            timer = self.setTimeout(() => reject(new DOMException("Tool deadline exceeded", "TimeoutError")), timeoutMs);
            worker.onerror = event => reject(new Error(event.message || "Wasm worker failed"));
            worker.onmessageerror = () => reject(new Error("Invalid Wasm worker reply"));
            worker.onmessage = ({ data }) => {
                if (typeof data?.ok !== "boolean" || typeof data.text !== "string") {
                    reject(new Error("Invalid Wasm worker reply"));
                } else if (data.ok) {
                    resolve(data.text);
                } else {
                    reject(new Error(data.text));
                }
            };
            worker.postMessage(input, [input.buffer]);
        });
    } finally {
        clearTimeout(timer);
        if (abort) signal?.removeEventListener("abort", abort);
        worker.terminate();
    }
}
