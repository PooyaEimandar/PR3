self.onmessage = async () => {
    try {
        const response = await fetch("./guest.wasm");
        const {module, instance} = await WebAssembly.instantiateStreaming(response, {});
        const {memory, buffer, digest, score} = instance.exports;
        if (!(memory instanceof WebAssembly.Memory) || typeof buffer !== "function" ||
            typeof digest !== "function" || typeof score !== "function") throw Error("Invalid guest exports");
        const phrase = new TextEncoder().encode("amber and cedar grow here. ");
        let bytes = new Uint8Array(memory.buffer, buffer(), 4096);
        for (let i = 0; i < bytes.length; i++) bytes[i] = phrase[i % phrase.length]!;
        const hits = score(4096);
        bytes = new Uint8Array(memory.buffer, buffer(), 4096);
        for (let i = 0; i < bytes.length; i++) bytes[i] = i % 251;
        const sums = [1, 256].map(rounds => (digest(4096, rounds) >>> 0).toString(16));
        let capped = false;
        try { memory.grow(33); } catch (err) { capped = err instanceof RangeError; }
        postMessage({sums, hits, capped, imports: WebAssembly.Module.imports(module).length});
    } catch (err) { postMessage({error: String(err)}); }
};
