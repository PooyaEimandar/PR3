// Compile the local binary once. Each worker gets its own instance and memory,
// but can reuse the compiled code without fetching or compiling it again.
async function compile() {
    const response = await fetch(new URL("./core/pr3_web_bg.wasm", import.meta.url));
    if (!response.ok) throw Error("Could not load PR3 (" + response.status + ").");
    if (WebAssembly.compileStreaming && response.headers.get("Content-Type") === "application/wasm") {
        return WebAssembly.compileStreaming(response);
    }
    return WebAssembly.compile(await response.arrayBuffer());
}

export const coreModule = compile();
