import { copyFileSync, mkdirSync } from "node:fs";

// Package only the public API, worker and verified guests. Test fixtures stay out.
const dist = new URL("./wasm/dist/", import.meta.url);
mkdirSync(new URL("particles/", dist), { recursive: true });
for (const name of ["index.js", "index.d.ts", "worker.js"]) {
    copyFileSync(new URL(".build/wasm/" + name, import.meta.url), new URL(name, dist));
}
for (const name of ["calculate.wasm", "integrity.js", "particles/particles.wasm", "particles/integrity.js"]) {
    copyFileSync(new URL("wasm/" + name, import.meta.url), new URL(name, dist));
}
