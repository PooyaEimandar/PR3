import { execFileSync } from "node:child_process";
import { cpSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { stripTypeScriptTypes } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// The output is a standalone static site. Ship only runtime assets, never the
// repository, test fixtures, or local model files.
process.chdir(fileURLToPath(new URL(".", import.meta.url)));
const target = "wasm32-unknown-unknown";
const { target_directory } = JSON.parse(execFileSync("cargo",
    ["metadata", "--locked", "--no-deps", "--format-version=1"], { encoding: "utf8" }));
execFileSync("cargo", ["build", "--locked", "--release", "--target", target, "-p", "pr3-web"],
    { stdio: "inherit" });
execFileSync("wasm-bindgen", [join(target_directory, target, "release/pr3_web.wasm"),
    "--target", "web", "--no-typescript", "--out-dir", "dist/core"], { stdio: "inherit" });
cpSync("web", "dist", { recursive: true });
writeFileSync("dist/models.json", execFileSync("python3", ["-c",
    "import sys, json, tomllib; json.dump(tomllib.load(sys.stdin.buffer)['models'], sys.stdout)"],
    { input: readFileSync("../../config/pr3.toml") }));
cpSync("../pr3-app/ui/style.css", "dist/native.css");
writeFileSync("dist/search-route.js", "export default " +
    JSON.stringify(readFileSync("../pr3-app/src-tauri/src/host/search-route.txt", "utf8")) + ";\n");
writeFileSync("dist/markdown.js", stripTypeScriptTypes(readFileSync("../pr3-app/src/markdown.ts", "utf8")));
writeFileSync("dist/composer.js", stripTypeScriptTypes(readFileSync("../pr3-app/src/composer.ts", "utf8")));
writeFileSync("dist/photos.js", stripTypeScriptTypes(readFileSync("../pr3-app/src/photos.ts", "utf8")));
writeFileSync("dist/workbook.js", stripTypeScriptTypes(readFileSync("../pr3-app/src/workbook.ts", "utf8")));
cpSync("../pr3-app/src-tauri/icon/128x128.png", "dist/pr3.png");
mkdirSync("dist/tools", { recursive: true });
for (const file of ["index.js", "worker.js", "integrity.js", "calculate.wasm"]) {
    cpSync("../../crate/pr3-tool/wasm/" + file, "dist/tools/" + file);
}
const wllama = "node_modules/@wllama/wllama/";
mkdirSync("dist/inference", { recursive: true });
for (const [source, destination] of [
    ["esm/index.js", "index.js"], ["esm/wasm/wllama.wasm", "wllama.wasm"], ["LICENCE", "LICENCE"],
]) {
    cpSync(wllama + source, "dist/inference/" + destination);
}
cpSync("node_modules/@wllama/wllama-compat/wasm/wllama.wasm", "dist/inference/compat.wasm");
