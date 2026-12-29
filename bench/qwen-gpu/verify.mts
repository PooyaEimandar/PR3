// Run with Node 24. Checks the actual compiled wrappers embedded in index.html,
// independent of the WebGPU runtime. It never dispatches to the GPU.
import { readFileSync } from "node:fs";
import assert from "node:assert/strict";

const html = readFileSync(new URL("index.html", import.meta.url), "utf8");
const payload = /^const variants=(\[[\s\S]*?^\]);/m.exec(html)?.[1];
assert.ok(payload, "Missing WebAssembly variants in index.html");
const variants: unknown = JSON.parse(payload);
assert.ok(Array.isArray(variants) && variants.length > 0, "Expected compiled variants");
for (const v of variants) {
  assert.ok(typeof v?.lang === "string" && typeof v.wasm === "string");
  const binary = Buffer.from(v.wasm, "base64");
  const module = new WebAssembly.Module(binary);
  let calls = 0, addr = -1, len = 0;
  let count: number | undefined;
  const { exports: host } = new WebAssembly.Instance(module, {
    env: {
      launch(p: number, size: number, groups: number) {
        calls++;
        count = groups;
        addr = p;
        len = size;
      },
    },
  });
  const { run, memory } = host;
  assert.ok(typeof run === "function" && memory instanceof WebAssembly.Memory);
  const check = (n: number) => {
    calls = 0;
    count = 0;
    run(n);
    if (calls !== Number(n > 0) || count !== Math.ceil(n / 256)) {
      throw new Error(v.lang + " failed for length " + n);
    }
  };
  for (let n = 0; n <= 8_000_000; n++) check(n);
  assert.ok(addr >= 0 && len > 0 && addr + len <= memory.buffer.byteLength);
  console.log(v.lang, "passed every launch count for 0 through 8,000,000.");

  // Negative control outside the prompt's supported range. This is only an
  // arithmetic check. Real WebGPU devices impose their own dispatch limits.
  check(0xffffff00);
  count = undefined;
  run(0xffffff01);
  console.log(v.lang, "at 4,294,967,041 elements:", count, "groups, expected", Math.ceil(0xffffff01/256));
}
