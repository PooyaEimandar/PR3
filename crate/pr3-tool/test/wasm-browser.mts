// End-to-end browser check using the installed Chrome and a fresh browser profile.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { once } from "node:events";
import { mkdtemp, readFile, rm } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";

test("real Web Workers replay the calculator corpus and solve a six-key maze", async () => {
    const assets = new Map<string, Buffer>();
    for (const name of ["index.js", "worker.js", "integrity.js", "calculate.wasm", "particles/integrity.js", "particles/particles.wasm"]) {
        assets.set(name, await readFile(new URL("../wasm/dist/" + name, import.meta.url)));
    }
    const ui = new Map<string, Buffer>();
    for (const name of ["tool-visual.js", "canvas-app.js", "maze-visual.js", "particle-visual.js", "tool-visual.css", "key-maze.txt"]) {
        ui.set(name, await readFile(new URL("../../../app/pr3-app/ui/" + name, import.meta.url)));
    }
    const maze = new Map([["worker.js", assets.get("worker.js")!]]);
    for (const name of ["integrity.js", "key-maze.wasm", "map.txt"]) {
        maze.set(name, await readFile(new URL("key-maze/" + name, import.meta.url)));
    }
    maze.set("oracle.js", await readFile(new URL("../.build/test/key-maze/oracle.js", import.meta.url)));
    const page = await readFile(new URL("wasm-browser.html", import.meta.url));
    const cases = await readFile(new URL("wasm-calculate.json", import.meta.url));
    const completed = Promise.withResolvers<string>();
    let alteredModuleRequested = false;
    const server = createServer((req, res) => {
        if (req.url === "/") return res.writeHead(200, {"Content-Type": "text/html"}).end(page);
        if (req.url === "/cases.json") return res.end(cases);
        if (req.url === "/result" && req.method === "POST") {
            let body = "";
            req.setEncoding("utf8").on("data", chunk => { body += chunk; });
            req.on("end", () => { res.end(); completed.resolve(body); });
            return;
        }
        const path = new URL(req.url ?? "/", "http://localhost").pathname;
        if (path.startsWith("/ui/") && ui.has(path.slice(4))) {
            return res.writeHead(200, {"Content-Type": path.endsWith(".css") ? "text/css" : path.endsWith(".js") ? "text/javascript" : "text/plain"}).end(ui.get(path.slice(4)));
        }
        const match = /^\/(embed\/tools|slow|changed|maze)\/((?:particles\/)?[\w.-]+)$/.exec(path);
        const name = match?.[2];
        if (!name) return res.writeHead(404).end();
        const bytes = (match[1] === "maze" ? maze : assets).get(name);
        if (!bytes) return res.writeHead(404).end();
        const wasm = name.endsWith(".wasm");
        if (wasm && match[1] === "slow") return;
        if (name === "worker.js") {
            res.setHeader("Content-Security-Policy", "default-src 'self'; script-src 'self' 'wasm-unsafe-eval'");
        }
        res.setHeader("Content-Type", wasm ? "application/wasm" : "text/javascript");
        if (wasm && match[1] === "changed") {
            alteredModuleRequested = true;
            return res.end(Buffer.concat([bytes, Buffer.from([0, 1, 0])])); // empty custom section
        }
        return res.end(bytes);
    });
    const profile = await mkdtemp(join(tmpdir(), "pr3-wasm-browser-"));
    let browser, exited, timer: NodeJS.Timeout | undefined;
    try {
        server.listen(0, "127.0.0.1");
        await once(server, "listening");
        const chrome = process.env.CHROME_BIN || (process.platform === "darwin"
            ? "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome" : "google-chrome");
        const address = server.address();
        assert.ok(address && typeof address !== "string");
        browser = spawn(chrome, ["--headless", "--disable-background-networking", "--disable-extensions",
            "--no-first-run", "--user-data-dir=" + profile, "http://127.0.0.1:" + address.port],
            {stdio: "ignore"});
        exited = once(browser, "exit");
        const body = await Promise.race([
            completed.promise,
            exited.then(([code]) => { throw Error("Chrome exited before reporting results: " + code); }),
            new Promise<never>((_, reject) => { timer = setTimeout(() => reject(Error("Browser test timed out")), 30000); }),
        ]);
        const result = JSON.parse(body);
        assert.ifError(result.error ? Error(result.error) : null);
        assert.equal(result.count, JSON.parse(cases.toString()).length);
        assert.equal(result.mazeSteps, 121);
        if (process.env.PR3_REQUIRE_WEBGPU === "1") assert.equal(result.particles, "webgpu");
        console.log("Verified renderers: maze (Canvas 2D), particles (" + result.particles + "), forced Canvas 2D fallback");
        assert.ok(alteredModuleRequested);
    } finally {
        clearTimeout(timer);
        server.closeAllConnections();
        server.close();
        if (browser?.pid && browser.exitCode === null && browser.signalCode === null) {
            browser.kill();
            await exited;
        }
        await rm(profile, {recursive: true, force: true, maxRetries: 3});
    }
});
