const particles = new URL(import.meta.url).searchParams.get("tool") === "simulate_particles";
const manifest = particles ? import("./particles/integrity.js") : import("./integrity.js");

self.onmessage = async ({ data: input }: MessageEvent<unknown>) => {
    try {
        if (!(input instanceof Uint8Array)) throw new Error("Invalid Wasm input");
        if (input.length > 256) throw new Error("expression is longer than 256 characters");
        // Integrity binds the module to this release. Its only import is the capped memory.
        const { integrity, modulePath } = await manifest;
        const base = particles ? new URL("./particles/", import.meta.url) : import.meta.url;
        const response = await fetch(new URL(modulePath, base), { integrity });
        if (!response.ok) throw new Error(`Wasm tool load failed (HTTP ${response.status})`);
        const memory = new WebAssembly.Memory({ initial: 4, maximum: 32 });
        const { instance } = await WebAssembly.instantiate(await response.arrayBuffer(), { env: { memory } });
        const { pr3_buffer_v1, pr3_run_v1 } = instance.exports;
        if (typeof pr3_buffer_v1 !== "function" || typeof pr3_run_v1 !== "function") {
            throw new Error("Invalid Wasm tool exports");
        }
        const ptr = pr3_buffer_v1() >>> 0;
        new Uint8Array(memory.buffer, ptr, input.length).set(input);
        const written = pr3_run_v1(input.length);
        const size = Math.abs(written);
        if (size > 512) throw new Error("Invalid Wasm output length");
        // A guest allocation may have grown memory and detached the input view.
        const output = new Uint8Array(memory.buffer, ptr, size);
        const text = new TextDecoder("utf-8", { fatal: true }).decode(output);
        self.postMessage({ ok: written >= 0, text });
    } catch (error) {
        self.postMessage({ ok: false, text: error instanceof Error ? error.message : String(error) });
    }
};
