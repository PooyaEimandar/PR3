// CI also rebuilds these three manifests byte for byte with build-wasm-tool.py.
import { execFileSync } from "node:child_process";
import { lstatSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const generated = new Set([
    "crate/pr3-tool/wasm/integrity.js",
    "crate/pr3-tool/wasm/particles/integrity.js",
    "crate/pr3-tool/test/key-maze/integrity.js",
]);
const root = fileURLToPath(new URL("../", import.meta.url));
const files = execFileSync("git", ["ls-files", "--cached", "--others", "--exclude-standard", "-z"],
    { cwd: root, encoding: "utf8" });
const violations = files.split("\0").filter(file =>
    /\.(?:[cm]?js|jsx)$/i.test(file) && !generated.has(file) &&
    lstatSync(join(root, file), { throwIfNoEntry: false }));
if (violations.length) {
    console.error("Use TypeScript for handwritten scripts. Unexpected JavaScript files:");
    for (const file of violations) console.error("  " + file);
    process.exitCode = 1;
}
