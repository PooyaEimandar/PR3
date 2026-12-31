import { execFileSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

// Compile against the bindings for this exact Rust build. Keep declarations,
// test code and local model files out of the standalone static site.
process.chdir(fileURLToPath(new URL(".", import.meta.url)));
const target = "wasm32-unknown-unknown";
const { target_directory } = JSON.parse(execFileSync("cargo",
    ["metadata", "--locked", "--no-deps", "--format-version=1"], { encoding: "utf8" }));
function buildWasm(pkg: string, output: string, simd = false) {
    const env = { ...process.env };
    if (simd) {
        // Enable RTen's vector kernels only for this browser build. Keep the
        // portable binary for older WebViews and the other Wasm targets intact.
        const key = "CARGO_TARGET_WASM32_UNKNOWN_UNKNOWN_RUSTFLAGS";
        if (env.CARGO_ENCODED_RUSTFLAGS !== undefined) {
            env.CARGO_ENCODED_RUSTFLAGS = [env.CARGO_ENCODED_RUSTFLAGS, "-Ctarget-feature=+simd128"].filter(Boolean).join("\x1f");
        } else {
            const flags = env.RUSTFLAGS !== undefined ? "RUSTFLAGS" : key;
            env[flags] = ((env[flags] ?? "") + " -Ctarget-feature=+simd128").trim();
        }
    }
    execFileSync("cargo", ["build", "--locked", "--release", "--target", target, "-p", pkg],
        { stdio: "inherit", env });
    execFileSync("wasm-bindgen", [join(target_directory, target, "release", pkg.replaceAll("-", "_") + ".wasm"),
        "--target", "web", "--out-dir", output], { stdio: "inherit" });
}
buildWasm("pr3-web", ".build/core");
buildWasm("pr3-web-ocr", ".build/ocr");
buildWasm("pr3-web-ocr", ".build/simd", true);
writeFileSync(".build/search-route.ts", "export default " +
    JSON.stringify(readFileSync("../pr3-app/src-tauri/src/host/search-route.txt", "utf8")) + ";\n");
const check = process.argv.includes("--check");
for (const project of ["tsconfig.test.json", "../../crate/pr3-tool", "tsconfig.json", "tsconfig.workers.json"]) {
    execFileSync(process.execPath,
        ["node_modules/typescript/bin/tsc", "-p", project, ...(check ? ["--noEmit"] : [])], { stdio: "inherit" });
}
if (check) process.exit(0);
execFileSync(process.execPath, ["../../crate/pr3-tool/package-tools.mts"], { stdio: "inherit" });

mkdirSync("dist/core", { recursive: true });
// Pages supplies the matching downloads at deploy time. Local builds can
// preview the same catalog without contacting GitHub during the build.
if (existsSync(".build/downloads.json")) cpSync(".build/downloads.json", "dist/downloads.json");
else writeFileSync("dist/downloads.json", '{"packages":[]}\n');
for (const file of ["pr3_web.js", "pr3_web_bg.wasm"]) cpSync(".build/core/" + file, "dist/core/" + file);
for (const variant of ["ocr", "simd"]) {
    for (const file of ["pr3_web_ocr.js", "pr3_web_ocr_bg.wasm"]) {
        cpSync(join(".build", variant, file), join("dist", variant, file));
    }
}
for (const file of ["index.html", "style.css"]) cpSync("web/" + file, "dist/" + file);
cpSync(".build/js/app/pr3-web/web", "dist", { recursive: true });
cpSync(".build/js/app/pr3-web/.build/search-route.js", "dist/search-route.js");
cpSync("../../LICENSE", "dist/apache-2.0.txt");
for (const file of ["markdown", "numerals", "composer", "photos", "workbook", "licences", "message-actions"]) {
    cpSync(".build/js/app/pr3-app/src/" + file + ".js", "dist/" + file + ".js");
}
writeFileSync("dist/models.json", execFileSync("python3", ["-c",
    "import sys, json, tomllib; json.dump(tomllib.load(sys.stdin.buffer)['models'], sys.stdout)"],
    { input: readFileSync("../../config/pr3.toml") }));
cpSync("../pr3-app/ui/style.css", "dist/native.css");
cpSync("../pr3-app/src-tauri/icon/128x128.png", "dist/pr3.png");
mkdirSync("dist/tools", { recursive: true });
for (const file of ["index.js", "worker.js", "integrity.js", "calculate.wasm"]) {
    cpSync("../../crate/pr3-tool/wasm/dist/" + file, "dist/tools/" + file);
}
const wllama = "node_modules/@wllama/wllama/";
mkdirSync("dist/inference", { recursive: true });
for (const [source, destination] of [
    ["esm/index.js", "index.js"], ["esm/wasm/wllama.wasm", "wllama.wasm"], ["LICENCE", "LICENCE"],
] as const) {
    cpSync(wllama + source, "dist/inference/" + destination);
}
cpSync("node_modules/@wllama/wllama-compat/wasm/wllama.wasm", "dist/inference/compat.wasm");
