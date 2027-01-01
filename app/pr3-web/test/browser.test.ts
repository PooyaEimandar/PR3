import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { basename, extname } from "node:path";
import { after, before, test, type TestContext } from "node:test";
import { fileURLToPath } from "node:url";
import { chromium, type Browser, type Locator, type Page } from "playwright-core";
import type { View } from "../web/contracts.ts";

interface SearchRequest { query: string; include_domains?: string[] }
interface Trace {
    outcome: string;
    model: string;
    engine: string;
    total_tokens: number;
    result: string;
    steps: { step_type: string; output?: unknown }[];
}

async function lastTrace(page: Page): Promise<Trace> {
    const text = await page.locator("details pre").last().textContent();
    assert.ok(text, "Expected a trace");
    return JSON.parse(text);
}

async function bounds(locator: Locator) {
    const rect = await locator.boundingBox();
    assert.ok(rect, "Expected a visible element");
    return rect;
}

function modelFile() {
    const path = process.env.PR3_BROWSER_MODEL;
    assert.ok(path);
    return path;
}

const dist = new URL("../dist/", import.meta.url);
const types: Record<string, string> = { ".js": "text/javascript", ".wasm": "application/wasm", ".css": "text/css",
    ".png": "image/png", ".html": "text/html", ".json": "application/json" };
let server: ReturnType<typeof createServer>, browser: Browser, url: string;

before(async () => {
    // A subpath catches accidentally root-relative assets in a static embed.
    server = createServer(async (req, res) => {
        const path = new URL(req.url ?? "/", "http://localhost").pathname;
        if (!path.startsWith("/embed/")) return res.writeHead(404).end();
        const file = path.slice(7) || "index.html";
        try {
            const body = await readFile(new URL(file, dist));
            return res.writeHead(200, { "Content-Type": types[extname(file)] ?? "application/octet-stream" }).end(body);
        } catch { return res.writeHead(404).end(); }
    });
    server.listen(0, "127.0.0.1");
    await once(server, "listening");
    const address = server.address();
    assert.ok(address && typeof address !== "string");
    url = "http://127.0.0.1:" + address.port + "/embed/";
    browser = await chromium.launch(process.env.CHROME_BIN
        ? { executablePath: process.env.CHROME_BIN } : { channel: "chrome" });
});
after(async () => {
    await browser?.close();
    server?.closeAllConnections();
    server?.close();
});

async function open(t: TestContext) {
    const page = await browser.newPage({ viewport: { width: 390, height: 844 } });
    t.after(() => page.close());
    page.on("pageerror", error => t.diagnostic(error.message));
    await page.goto(url);
    await page.getByText("Ready", { exact: true }).waitFor();
    return page;
}

async function submit(page: Page, text: string) {
    await page.getByLabel("Message", { exact: true }).fill(text);
    await page.getByRole("button", { name: "Send", exact: true }).click();
}

async function send(page: Page, text: string) {
    await submit(page, text);
    await page.getByText("Ready", { exact: true }).waitFor({ timeout: 180000 });
}

async function openModels(page: Page) {
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("button", { name: "Models", exact: true }).click();
}

test("Licences opens bundled texts and photo credits inside Settings", async t => {
    const page = await open(t);
    await page.locator("#settings-button").click();
    await page.locator("[data-tab=licences]").click();
    assert.match(await page.locator("#licences").innerText(), /Robert Knight.*CC BY-SA 4.0/s);
    for (const [name, expected] of [["PR3", "Grant of Copyright License"], ["wllama", "Permission is hereby granted"]] as const) {
        await page.locator("#licences button").filter({ hasText: name }).click();
        await page.locator("#licence-dialog pre").filter({ hasText: expected }).waitFor();
        await page.locator("#licence-dialog button").click();
    }
    await page.locator("#settings-back").click();
    assert.ok(await page.locator("#settings-home").isVisible());
});

test("chat drafts grow, scroll at the limit, shrink and respect mobile Return", async t => {
    const page = await browser.newPage({ viewport: { width: 360, height: 450 }, hasTouch: true });
    t.after(() => page.close());
    await page.goto(url);
    await page.getByText("Ready", { exact: true }).waitFor();
    const draft = page.locator("#text");
    const initial = await bounds(draft);
    await draft.fill("Compare the margins in January and February and tell me why they changed.");
    const wrapped = await bounds(draft);
    assert.ok(wrapped.height > initial.height);
    assert.ok(wrapped.width > initial.width);
    await draft.press("End");
    await draft.press("Enter");
    assert.ok((await draft.inputValue()).includes("\n"));
    assert.equal(await page.locator(".msg.user").count(), 0);
    await draft.fill("A".repeat(2000));
    assert.ok(await draft.evaluate(el => el.scrollHeight > el.clientHeight && el.clientHeight <= 160));
    const button = await bounds(page.locator("#send"));
    assert.ok(button.y + button.height <= 450);
    assert.ok(button.x + button.width <= 360);
    await draft.fill("24 + 13");
    assert.equal((await bounds(draft)).height, initial.height);
    await page.locator("#send").click();
    await page.locator(".reply").filter({ hasText: "37" }).waitFor();
    assert.equal(await draft.inputValue(), "");
    assert.equal((await bounds(draft)).width, initial.width);

    // A short viewport must still fit the conversation, a long second draft
    // and the send button. Both notices remain reachable without scrolling the page.
    await page.setViewportSize({ width: 320, height: 380 });
    await draft.fill("A".repeat(2000));
    assert.ok((await bounds(page.locator("#log"))).height > 0);
    for (const name of ["Close privacy note", "Close model status"]) {
        const close = page.getByRole("button", { name });
        await close.scrollIntoViewIfNeeded();
        const rect = await bounds(close);
        assert.ok(rect.y >= 0 && rect.y + rect.height <= (await bounds(draft)).y);
        const send = await bounds(page.locator("#send"));
        assert.ok(send.y + send.height <= 380 && send.x + send.width <= 320);
        assert.equal(await page.evaluate(() => document.documentElement.scrollHeight), 380);
    }
});

test("desktop composer supports newlines, composition and a single Enter submission", async t => {
    const page = await open(t);
    await page.setViewportSize({ width: 980, height: 720 });
    const draft = page.locator("#text");
    const first = await bounds(draft);
    await draft.fill("11 +");
    await draft.press("Shift+Enter");
    await page.keyboard.insertText("5");
    assert.equal(await draft.inputValue(), "11 +\n5");
    assert.ok((await bounds(draft)).height > first.height);
    await draft.dispatchEvent("keydown", { key: "Enter", isComposing: true });
    assert.equal(await draft.inputValue(), "11 +\n5");
    await draft.press("Enter");
    await page.locator(".reply").filter({ hasText: "16" }).waitFor();
    assert.equal(await page.locator(".msg.user").count(), 1);
    assert.equal((await bounds(draft)).height, first.height);
});

test("reply actions copy only the answer and let one offline voice read at a time", async t => {
    const page = await open(t);
    await page.evaluate(() => {
        const data = document.body.dataset;
        Object.defineProperty(navigator, "clipboard", { value: {
            writeText: async (text: string) => { data.copied = text; },
        } });
        Object.defineProperty(window, "speechSynthesis", { value: {
            getVoices: () => [
                { localService: false, default: true, lang: "en-US" },
                { localService: true, default: false, lang: "en-US" },
            ],
            speak: (line: SpeechSynthesisUtterance) => { data.spoken = line.voice?.localService ? line.text : "remote"; },
            cancel: () => { data.spoken = ""; },
        } });
        Object.defineProperty(window, "SpeechSynthesisUtterance", { value: class {
            text: string;
            constructor(text: string) { this.text = text; }
        } });
    });
    await send(page, "11 + 5");
    await send(page, "6 * 7");
    const first = page.locator(".reply").first();
    const last = page.locator(".reply").last();
    const copy = first.getByRole("button", { name: "Copy message" });
    const play = first.getByRole("button", { name: "Read aloud" });
    assert.equal(await page.locator(".user .message-actions").count(), 0);
    for (const width of [320, 980]) {
        await page.setViewportSize({ width, height: 750 });
        const left = await bounds(copy);
        const right = await bounds(play);
        assert.ok(left.x + left.width <= right.x && right.x + right.width <= (await bounds(first.locator("time"))).x);
        assert.ok(left.y >= (await bounds(first.locator(".content"))).y);
    }
    await copy.click();
    await first.getByRole("button", { name: "Copied" }).waitFor();
    assert.equal(await page.locator("body").getAttribute("data-copied"), "16");
    await play.click();
    assert.equal(await page.locator("body").getAttribute("data-spoken"), "16");
    await last.getByRole("button", { name: "Read aloud" }).click();
    assert.ok(await play.isVisible());
    assert.equal(await page.locator("body").getAttribute("data-spoken"), "42");
    await last.getByRole("button", { name: "Stop reading" }).click();
    assert.equal(await page.locator("body").getAttribute("data-spoken"), "");
});

test("a real browser runs the core, calculator, approval preview and turn traces", async t => {
    const page = await open(t);
    await send(page, "18 × (7 + 5)");
    await page.locator(".reply").filter({ hasText: "216" }).waitFor();
    const trace = await lastTrace(page);
    assert.equal(trace.total_tokens, 0);
    assert.equal(trace.result, "216");
    assert.ok(trace.steps.some(s => s.step_type === "tool_call"));
    await send(page, "100000000000.25");
    assert.equal(await page.locator(".reply .content").last().textContent(), "100000000000");
    await send(page, "1e999");
    assert.match(await page.locator(".error .content").last().textContent() ?? "", /too large/);
    await page.getByRole("button", { name: "History" }).click();
    await page.getByRole("button", { name: "100000000000.25", exact: true }).click();
    assert.equal(await page.locator(".msg.user:focus .content").textContent(), "100000000000.25");
    await page.getByRole("button", { name: "History" }).click();
    await page.getByRole("button", { name: "Clear chat" }).click();
    await send(page, "Preview sharing: The meeting starts at 10.");
    await page.locator(".held").filter({ hasText: "The meeting starts at 10." }).waitFor();
    assert.match(await page.locator(".reply").last().textContent() ?? "", /stayed in this tab/);
    assert.equal(await page.evaluate(() => performance.getEntriesByType("resource")
        .some(e => e.name.includes("/inference/"))), false);
    assert.ok(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth));
    await page.reload();
    await page.getByText("Ready", { exact: true }).waitFor();
    assert.equal(await page.locator("#log").textContent(), "");
});

test("notices show apps, models and privacy in order above the composer and remember dismissal", async t => {
    const page = await open(t);
    const note = page.getByRole("complementary", { name: "Privacy note" });
    assert.equal(await note.locator("p").textContent(), "Clearing or reloading this tab erases chat and tool history.");
    for (const [width, height] of [[390, 844], [1280, 800]] as const) {
        await page.setViewportSize({ width, height });
        const banner = await bounds(note);
        const model = await bounds(page.locator("#model-note"));
        const apps = await bounds(page.locator("#downloads-note"));
        const composer = await bounds(page.locator("#composer"));
        assert.ok(apps.y + apps.height <= model.y && apps.x === model.x && apps.width === model.width);
        assert.ok(model.y + model.height <= banner.y && model.x === banner.x && model.width === banner.width);
        assert.ok(banner.y + banner.height <= composer.y && composer.y + composer.height <= height);
        assert.ok(banner.y > height / 2 && banner.x >= 0 && banner.x + banner.width <= width);
    }
    await note.getByRole("button", { name: "Close privacy note" }).click();
    await page.reload();
    await page.getByText("Ready", { exact: true }).waitFor();
    assert.equal(await note.isVisible(), false);
    await page.emulateMedia({ colorScheme: "dark" });
    await page.waitForFunction(() => document.documentElement.dataset.palette === "dark");
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("button", { name: "Theme" }).click();
    await page.getByText("White", { exact: true }).click();
    await page.reload();
    await page.getByText("Ready", { exact: true }).waitFor();
    assert.equal(await page.locator("html").getAttribute("data-palette"), "white");
});

test("Downloads opens from the notice and Settings and follows each deployment", async t => {
    const page = await open(t);
    const repo = "https://github.com/PooyaEimandar/PR3";
    const runId = "12345678901";
    const nightly = repo + "/actions/runs/" + runId + "/artifacts/";
    const version = "2026.01.01.00005";
    const release = repo + `/releases/download/v${version}/pr3-${version}-x86_64.exe`;
    const expires = new Date(Date.now() + 86400000).toISOString();
    const files = ["android", "macos", "windows", "appimage", "deb", "ios-simulator"].map((platform, i) =>
        ({ platform, url: nightly + (i + 1), size: 25000000, expires }));
    let updated = false;
    await page.route("**/embed/downloads.json", route => route.fulfill({ json: updated
        ? { channel: "release", version, packages: [{ platform: "windows", url: release, size: 30000000 }] }
        : { channel: "nightly", version, run_id: runId, packages: [...files,
            { platform: "android", url: nightly + "7", size: 10000000, expires: "2000-01-01" },
            { platform: "windows", url: "https://example.org/test.exe", size: 10000000, expires },
            { platform: "windows", url: release, size: 10000000, expires }] } }));

    const note = page.getByRole("complementary", { name: "Get the PR3 app" });
    const shortcut = note.getByRole("button", { name: "Get the PR3 app", exact: true });
    assert.equal(await note.getByRole("button").count(), 2);
    const links = page.locator("#download-list a");
    await shortcut.click();
    await links.last().waitFor();
    assert.match(await page.locator("#downloads-status").innerText(), /Nightly .*GitHub sign-in required.*expire/s);
    const run = page.locator(".nightly-run");
    assert.ok((await run.innerText()).includes("Run " + runId));
    await page.evaluate(() => {
        Object.defineProperty(navigator, "clipboard", { value: {
            writeText: async (text: string) => { document.body.dataset.copied = text; },
        } });
    });
    await run.getByRole("button", { name: "Copy ID" }).click();
    await run.getByRole("button", { name: "Copied" }).waitFor();
    assert.equal(await page.locator("body").getAttribute("data-copied"), runId);
    assert.deepEqual(await links.evaluateAll(rows => rows.map(row => row.getAttribute("href"))), files.map(file => file.url));
    assert.match(await page.locator("#download-list").innerText(),
        /Android.*APK.*25 MB.*macOS.*DMG.*Windows.*EXE.*Linux.*AppImage.*Linux.*DEB.*iOS Simulator.*Apple silicon Mac/s);
    assert.equal(await links.first().getAttribute("rel"), "noopener noreferrer");
    assert.equal(await links.first().getAttribute("target"), "_blank");
    await page.keyboard.press("Escape");
    assert.ok(await shortcut.evaluate(el => el === document.activeElement));
    await note.getByRole("button", { name: "Close downloads notice" }).click();
    assert.ok(await page.locator("#settings").isHidden());
    await page.reload();
    await page.getByText("Ready", { exact: true }).waitFor();
    assert.ok(await note.isHidden());
    assert.ok(await page.locator("#privacy-note").isVisible());
    updated = true;
    await page.locator("#settings-button").click();
    await page.locator("[data-tab=downloads]").click();
    await links.waitFor();
    assert.equal(await links.getAttribute("href"), release);
    assert.equal(await page.locator("#downloads-status").innerText(), "Release " + version);
    assert.equal(await run.count(), 0);
    await page.locator("#settings-back").click();
    assert.ok(await page.locator("[data-tab=downloads]").evaluate(el => el === document.activeElement));
});

test("Downloads offers GitHub links when the catalog is empty or offline", async t => {
    const page = await open(t);
    let offline = false;
    await page.route("**/downloads.json", route => offline ? route.abort() : route.fulfill({ json: { packages: [] } }));
    for (offline of [false, true]) {
        await page.locator("#open-downloads").click();
        await page.locator("#download-fallback").waitFor();
        assert.equal(await page.locator("#download-list a").count(), 0);
        assert.equal(await page.locator("#download-fallback a").count(), 2);
        assert.match(await page.locator("#downloads-status").innerText(), offline ? /Couldn’t load/ : /No downloads/);
        await page.keyboard.press("Escape");
    }
});

test("model status opens Models directly and dismisses independently of privacy", async t => {
    const page = await open(t);
    const note = page.getByRole("complementary", { name: "Model status" });
    const shortcut = note.getByRole("button", { name: "Open Models" });
    assert.ok(await note.isVisible());
    assert.equal(await note.getByRole("status").textContent(), "No model is currently loaded.");
    await shortcut.click();
    await page.locator("#models").waitFor();
    assert.ok(await page.locator("#settings-home").isHidden());
    await page.locator("#model-catalog option").first().waitFor({ state: "attached" });
    await page.keyboard.press("Escape");
    assert.ok(await shortcut.evaluate(el => el === document.activeElement));
    await note.getByRole("button", { name: "Close model status" }).click();
    await page.reload();
    await page.getByText("Ready", { exact: true }).waitFor();
    assert.equal(await note.isVisible(), false);
    assert.ok(await page.locator("#privacy-note").isVisible());
});

test("a model-free chat opens Models even after dismissing the startup notice", async t => {
    const page = await open(t);
    await page.getByRole("button", { name: "Close model status" }).click();
    await send(page, "What causes rainbows?");
    const notice = page.locator("#log .model-required");
    await notice.waitFor();
    assert.match(await notice.textContent() ?? "", /load a model first/i);
    assert.equal(await page.locator("#log .reply").count(), 0);
    const shortcut = notice.getByRole("button", { name: "Open Models" });
    await shortcut.click();
    await page.locator("#models").waitFor();
    assert.ok(await page.locator("#settings-home").isHidden());
    await page.keyboard.press("Escape");
    assert.ok(await shortcut.evaluate(el => el === document.activeElement));
    await send(page, "6*7");
    assert.equal(await page.locator(".reply .content").last().textContent(), "42");
});

test("stopping a tool and rejecting a bad model leave the next turn usable", async t => {
    const page = await open(t);
    let resume!: () => void;
    const paused = new Promise<void>(resolve => { resume = resolve; });
    await page.route("**/tools/worker.js*", async route => {
        await paused;
        await route.continue().catch(() => {});
    });
    await submit(page, "18 × (7 + 5)");
    await page.getByRole("button", { name: "Stop", exact: true }).click();
    await page.locator(".error").filter({ hasText: "Turn stopped" }).waitFor();
    resume();
    await page.unroute("**/tools/worker.js*");
    await openModels(page);
    await page.locator("#model-file").setInputFiles({
        name: "invalid.gguf", mimeType: "application/octet-stream", buffer: Buffer.from("invalid"),
    });
    await page.getByText(/Model load failed/).waitFor();
    await page.getByRole("button", { name: "Close settings" }).click();
    assert.ok(await page.locator("#model-note").isVisible());
    assert.equal(await page.locator("#model-state").textContent(), "No model is currently loaded.");
    await send(page, "6*7");
    assert.equal(await page.locator(".reply .content").last().textContent(), "42");
});

test("a user-selected local GGUF answers a chat with real token usage", {
    skip: !process.env.PR3_BROWSER_MODEL, timeout: 240000,
}, async t => {
    const page = await open(t);
    const external: string[] = [];
    page.on("request", req => {
        if (/^https?:/.test(req.url()) && new URL(req.url()).origin !== new URL(url).origin) external.push(req.url());
    });
    await openModels(page);
    await page.locator("#model-file").setInputFiles(modelFile());
    await page.waitForFunction(() => /ready|failed/i.test(document.getElementById("model-status")?.textContent ?? ""),
        null, { timeout: 120000 });
    assert.equal(await page.locator("#model-status").textContent(), "Model ready");
    await page.getByRole("button", { name: "Close settings" }).click();
    assert.ok(await page.locator("#model-note").isVisible());
    assert.equal(await page.locator("#model-state").textContent(), basename(modelFile()) + " is loaded.");
    await send(page, "Count colors. " + "blue red ".repeat(1250));
    assert.ok(await page.locator("#model-note").isHidden());
    await page.getByText(/too long for the model’s context window/).waitFor();
    assert.equal(await page.locator("details.trace").count(), 0);
    await send(page, "What is the capital of France? Answer in one word.");
    const trace = await lastTrace(page);
    assert.equal(trace.outcome, "success", trace.result);
    assert.equal(trace.engine, "wllama");
    assert.equal(trace.model, basename(modelFile()));
    assert.ok(trace.total_tokens > 0);
    assert.match(trace.result, /Paris/i);
    // Neither a file of another kind nor a broken GGUF costs the user the open model.
    await openModels(page);
    for (const text of ["invalid", "GGUF and nothing a model needs"]) {
        await page.locator("#model-file").setInputFiles({
            name: "broken.gguf", mimeType: "application/octet-stream", buffer: Buffer.from(text),
        });
        await page.getByText(/Model load failed.*Still using/).waitFor({ timeout: 120000 });
        assert.equal(await page.locator("#mode").textContent(), basename(modelFile()));
        await page.evaluate(() => { document.getElementById("model-status")!.textContent = ""; });
    }
    await page.getByRole("button", { name: "Close settings" }).click();
    await send(page, "What is the capital of Italy? Answer in one word.");
    assert.match((await lastTrace(page)).result, /Rome/i);
    t.diagnostic(trace.result + " (" + trace.total_tokens + " total tokens)");
    await send(page, "Use the calculate tool with the expression 1234 * 5678. Report its result.");
    const calculation = await lastTrace(page);
    assert.equal(calculation.outcome, "success", calculation.result);
    assert.ok(calculation.steps.some(s => s.step_type === "tool_call" && JSON.stringify(s.output).includes("7006652")),
        "the selected model must propose a working calculator call");
    assert.match(calculation.result.replaceAll(",", ""), /7006652/);
    // Each request fits alone, but their combined history exceeds the context.
    for (const color of ["blue", "green"]) {
        await send(page, "Answer only OK after reading these colors: " + (color + " red ").repeat(490));
        const kept = await lastTrace(page);
        assert.equal(kept.outcome, "success", kept.result);
        assert.ok(kept.total_tokens > 900, "the turn exercised a substantial part of the context");
    }
    assert.deepEqual(external, []);
    let searchQuery: SearchRequest | undefined;
    await page.route("https://api.tavily.com/search", route => {
        searchQuery = route.request().postDataJSON();
        return route.fulfill({ json: { results: [
            { ...hit, url: "https://other.example.net/", title: "Different harbor", raw_content: "The ferry leaves at 09:14." },
            hit,
        ] } });
    });
    await enableWeb(page, "example.org");
    const publicQuestion = "At what time does the first public harbor ferry leave according to the published timetable?";
    await send(page, publicQuestion);
    assert.equal(searchQuery?.query, publicQuestion, await page.locator("#log .msg").last().textContent() ?? "Missing search");
    assert.deepEqual(searchQuery.include_domains, ["example.org"]);
    const sources = page.getByRole("region", { name: "Web sources" });
    await sources.waitFor();
    assert.equal(await sources.locator("a").count(), 1);
    assert.equal(await sources.locator("a").getAttribute("href"), hit.url);
    assert.match(await page.locator(".reply .content").last().textContent() ?? "", /0?7:35/);
    await openModels(page);
    await page.getByRole("button", { name: "Unload model" }).click();
    await page.getByText("Model unloaded", { exact: true }).waitFor();
    assert.ok(await page.locator("#model-note").isVisible());
    assert.equal(await page.locator("#model-state").textContent(), "No model is currently loaded.");
    await page.getByRole("button", { name: "Close settings" }).click();
    await send(page, "What makes a rainbow?");
    await page.locator("#log .model-required").getByRole("button", { name: "Open Models" }).waitFor();
    assert.deepEqual(external, ["https://api.tavily.com/search"]);
});

test("catalog downloads resume, verify before use, survive reload and delete", async t => {
    const page = await open(t);
    const bytes = Buffer.from("GGUF verified fixture");
    const entry = { repo: "PR3/test", revision: "1", file: "test.gguf", size: bytes.length,
        sha256: createHash("sha256").update(bytes).digest("hex") };
    const split = { ...entry, file: "split-00001-of-00002.gguf", shards: [{ ...entry, file: "split-00002-of-00002.gguf" }] };
    await page.route("**/models.json", route => route.fulfill({ json: { test: entry, split } }));
    let corrupt = false, requests = 0;
    await page.context().route("https://huggingface.co/PR3/test/resolve/1/test.gguf", async route => {
        const range = route.request().headers().range;
        requests++;
        await route.fulfill({ status: range ? 206 : 200,
            headers: { "Access-Control-Allow-Origin": "*", "Access-Control-Expose-Headers": "Content-Range",
                ...(range ? { "Content-Range": "bytes 4-" + (bytes.length - 1) + "/" + bytes.length } : {}) },
            body: corrupt ? Buffer.alloc(bytes.length, 42) : range ? bytes.subarray(4) : bytes });
    });
    await page.evaluate(async entry => {
        const { modelRoot } = await import("./model-store.js");
        const dir = await (await modelRoot()).getDirectoryHandle(entry.sha256, { create: true });
        const writer = await (await dir.getFileHandle(entry.file, { create: true })).createWritable();
        await writer.write("GGUF");
        await writer.close();
    }, entry);
    await openModels(page);
    await page.locator("#model-catalog option").first().waitFor({ state: "attached" });
    assert.equal(await page.locator("#model-catalog option").count(), 1);
    await page.getByRole("button", { name: "Resume", exact: true }).click();
    await page.getByText("Downloaded and verified.").waitFor();
    await page.reload();
    await openModels(page);
    await page.getByRole("button", { name: "Use", exact: true }).waitFor();
    assert.equal(requests, 1);
    page.once("dialog", dialog => dialog.accept());
    await page.getByRole("button", { name: "Delete", exact: true }).click();
    await page.getByText("Saved copy removed.").waitFor();
    corrupt = true;
    await page.getByRole("button", { name: "Download", exact: true }).click();
    await page.getByText(/SHA-256 verification failed/).waitFor();
    assert.equal(await page.getByRole("button", { name: "Use", exact: true }).isVisible(), false);
});

async function enableWeb(page: Page, domains?: string) {
    await page.getByRole("button", { name: "Settings", exact: true }).click();
    await page.getByRole("button", { name: "Web", exact: true }).click();
    await page.getByLabel("Tavily API key").fill("fixture-key");
    await page.getByRole("button", { name: "Set key" }).click();
    await page.getByRole("button", { name: "Close settings" }).click();
    await page.locator("#message-sources > summary").click();
    assert.equal(await page.locator("#chat-sources").isVisible(), false);
    assert.equal(await page.locator("#message-sources button").count(), 0);
    await page.getByRole("switch", { name: "Web" }).check();
    await page.getByText("Tavily", { exact: true }).waitFor();
    if (domains) {
        await page.locator("#chat-sources > summary").click();
        await page.getByLabel("Only these websites (optional)").fill(domains);
    }
    await page.keyboard.press("Escape");
}

const hit = { title: "Harbor timetable", url: "https://example.org/timetable",
    raw_content: "The first harbor ferry departs at 07:35 each morning.", content: "Candidate snippet." };

test("only a reply cut at the length limit says so", async t => {
    const page = await open(t);
    const kinds = await page.evaluate(async () => {
        const { openSession, runTurn } = await import("./host.js");
        const shown: string[][] = [];
        for (const truncated of [true, false]) {
            const info = { model: "test", engine: "test", prompt_tokens: 1, completion_tokens: 1, truncated };
            const model = {
                routeSearch: async () => ({ search: false, info: { ...info } }),
                infer: async () => ({ content: "The first reason is…", tool_calls: [], info: { ...info } }),
            };
            const actions: View[] = [];
            const core = await openSession();
            try { await runTurn(core, "Why?", model, new AbortController().signal, a => actions.push(a)); }
            finally { core.free(); }
            shown.push(actions.map(a => a.type).filter(type => type === "reply" || type === "cut"));
        }
        return shown;
    });
    assert.deepEqual(kinds, [["reply", "cut"], ["reply"]]);
});

test("only enabled, locally routed public questions send the current text to search", async t => {
    const page = await open(t);
    const queries: SearchRequest[] = [];
    await page.route("https://api.tavily.com/search", async route => {
        const request = route.request();
        assert.equal(request.headers().authorization, "Bearer fixture-key");
        queries.push(request.postDataJSON());
        await route.fulfill({ json: { results: [hit] } });
    });
    async function turn(text: string, publicQuestion: boolean, truncated = false) {
        return page.evaluate(async ({ text, publicQuestion, truncated }) => {
            const { openSession, runTurn } = await import("./host.js");
            const { searchForTurn } = await import("./search.js");
            const info = { model: "test", engine: "test", prompt_tokens: 1, completion_tokens: 1 };
            const model = {
                routeSearch: async () => ({ search: publicQuestion, info: { ...info, truncated } }),
                infer: async () => ({ content: publicQuestion && !truncated ? "Done. [1]" : "Done.", tool_calls: [], info: { ...info } }),
            };
            const actions: View[] = [];
            const core = await openSession();
            try { await runTurn(core, text, model, new AbortController().signal, a => actions.push(a), searchForTurn(text)); }
            finally { core.free(); }
            return actions;
        }, { text, publicQuestion, truncated });
    }
    await turn("Is the harbor open?", true);
    assert.equal(queries.length, 0);
    await enableWeb(page);
    await turn("Edit this private note", false);
    const incomplete = await turn("Check my notes", true, true);
    assert.ok(incomplete.some(a => a.type === "reply" && a.content === "Done."));
    assert.ok(!incomplete.some(a => a.type === "searching"));
    assert.equal(queries.length, 0);
    const asked = "When does the first ferry depart?";
    const actions = await turn(asked, true);
    assert.deepEqual(queries.map(q => q.query), [asked]);
    assert.equal(queries[0]?.include_domains, undefined);
    assert.equal(actions.find(a => a.type === "sources")?.hits[0]?.excerpt, hit.raw_content);
    assert.ok(!JSON.stringify(actions).includes("fixture-key"));
    await turn("Timetable? Sources only: EXAMPLE.org", true);
    await turn("Hours? Sources only: ferry.example.org", true);
    assert.deepEqual(queries.at(-1)?.include_domains, ["ferry.example.org"]);
    assert.equal(await page.locator("#research-websites").inputValue(), "ferry.example.org");
    await page.locator("#message-sources > summary").click();
    await page.locator("#chat-sources > summary").click();
    await page.getByLabel("Only these websites (optional)").fill("");
    const filtered = await turn(asked, true);
    assert.deepEqual(queries.at(-1)?.include_domains, ["ferry.example.org"]);
    assert.ok(filtered.some(a => a.type === "failed" && a.reason.includes("no readable source")));
    await page.getByLabel("Only these websites (optional)").fill("unrelated.org");
    await submit(page, asked);
    await page.getByText(/do not overlap/).waitFor();
    assert.equal(await page.locator("#text").inputValue(), asked);
    await page.getByLabel("Only these websites (optional)").fill("https://example.org/path");
    await submit(page, asked);
    await page.getByText(/comma-separated website domains/).waitFor();
    assert.equal(queries.length, 4);
    await page.getByRole("switch").uncheck();
    await send(page, "2+2");
    await page.getByRole("button", { name: "History" }).click();
    await page.getByRole("button", { name: "Clear chat" }).click();
    assert.equal(await page.locator("#research-websites").inputValue(), "");
    await page.reload();
    await page.locator("#message-sources > summary").click();
    assert.equal(await page.getByRole("switch").isChecked(), false);
});

test("browser research validates references against this turn before keeping an answer", async t => {
    const page = await open(t);
    const results = await page.evaluate(async () => {
        const { openSession, runTurn } = await import("./host.js");
        const info = { model: "test", engine: "test", prompt_tokens: 1, completion_tokens: 1 };
        const hits = ["The ferry leaves at noon.", "The return leaves at five."].map((excerpt, i) =>
            ({ excerpt, url: "https://example.org/" + i, title: "Ferries" }));
        const core = await openSession();
        const outcomes = [];
        try {
            for (const content of ["At noon [1].", "Both times [1, 2].", hits[1]!.excerpt,
                "At noon [99].", "At noon [0].", "Both [1, 3].", "At noon [1] [3].",
                "At noon [1](https://other.example/)", "No supporting passage.", "no", "At noon [1] [99"]) {
                const actions: View[] = [];
                const model = {
                    routeSearch: async () => ({ search: true, info }),
                    infer: async () => ({ content, tool_calls: [], info: { ...info } }),
                };
                await runTurn(core, "When is the ferry?", model, new AbortController().signal,
                    a => actions.push(a), async () => hits);
                outcomes.push({
                    reply: actions.find(a => a.type === "reply")?.content,
                    failed: actions.some(a => a.type === "failed" && a.reason.includes("citations")),
                });
            }
        } finally { core.free(); }
        return outcomes;
    });
    assert.deepEqual(results.slice(0, 3).map(r => r.reply),
        ["At noon [1].", "Both times [1, 2].", "The return leaves at five. [2]"]);
    assert.ok(results.slice(3).every(r => !r.reply && r.failed));
});

for (const kind of ["prose", "timetable"]) {
    test("a short question fits the context with three passages of " + kind, {
        skip: !process.env.PR3_BROWSER_MODEL, timeout: 240000,
    }, async t => {
        const page = await open(t);
        await openModels(page);
        await page.locator("#model-file").setInputFiles(modelFile());
        await page.getByText("Model ready", { exact: true }).waitFor({ timeout: 120000 });
        await page.getByRole("button", { name: "Close settings" }).click();
        const query = "Research online: When does the morning ferry depart?";
        let resultCount = 0;
        await page.route("https://api.tavily.com/search", route => {
            const passages = [
                "طبق مقررات اداره بندر اولین کشتی مسافربری ساعت هفت و سی و پنج دقیقه صبح به سمت جزیره حرکت می‌کند. مسافران باید نیم ساعت زودتر در بندر باشند. ",
                "تغادر العبّارة صباحًا في السّاعة السابعة وخمس وثلاثين دقيقة، ويُنصح جميع المسافرين بالتواجد في الميناء قبل موعد المغادرة بنصف ساعةٍ على الأقل. ",
                "港から島へ向かう最初のフェリーは毎朝七時三十五分に出発します。切符を事前に購入し、出港予定時刻の三十分前までに乗船手続きを済ませてください。"
            ];
            const time = (h: number, n: number) => String((h + Math.floor(n / 4)) % 24).padStart(2, "0")
                + ":" + ["05", "20", "35", "50"][n % 4];
            const schedule = Array.from({ length: 65 }, (_, j) => time(7, j) + " – " + time(8, j)).join(" | ");
            const results = passages.map((content, i) => ({
                title: "Harbor schedule", url: "https://example.org/" + i,
                raw_content: "The morning ferry departs at 07:35. "
                    + (kind === "prose" ? content.repeat(14) : schedule + content),
            }));
            resultCount = results.length;
            return route.fulfill({ json: { results } });
        });
        await enableWeb(page, "example.org");
        await send(page, query);
        const answer = await lastTrace(page);
        t.diagnostic(JSON.stringify({ query, resultCount, outcome: answer.outcome, result: answer.result }));
        assert.equal(resultCount, 3);
        assert.equal(answer.outcome, "success", answer.result);
        const sources = page.getByRole("region", { name: "Web sources" });
        assert.equal(await sources.locator("a").count(), 3);
        for (const [i, title] of (await sources.locator("summary").allTextContents()).entries()) {
            assert.equal(title, "[" + (i + 1) + "] Harbor schedule");
        }
        for (const excerpt of await sources.locator("p").allTextContents()) {
            assert.match(excerpt, /07:35/);
            if (kind === "timetable") assert.ok(excerpt.length < 700);
        }
    });
}

test("PDF text and OCR pages stay offline and searchable without a model", { timeout: 90000 }, async t => {
    const page = await open(t);
    await page.locator('#composer[data-photos-ready="true"]').waitFor();
    const requests: string[] = [];
    page.on("request", request => requests.push(request.url()));
    await page.context().setOffline(true);
    const buffer = await readFile(new URL("../../../crate/pr3-pdf/tests/mixed.pdf", import.meta.url));
    const dropped = await page.evaluate((bytes) => {
        const data = new DataTransfer();
        data.items.add(new File([new Uint8Array(bytes)], "scan.pdf", { type: "application/pdf" }));
        const log = document.getElementById("log")!;
        const drag = (type: string) => log.dispatchEvent(new DragEvent(type, {
            bubbles: true, cancelable: true, dataTransfer: data,
        }));
        drag("dragover");
        const hint = document.querySelector<HTMLElement>(".file-drop")!;
        const shown = !hint.hidden;
        const accepted = !drag("drop");
        return shown && accepted && hint.hidden;
    }, Array.from(buffer));
    assert.ok(dropped);
    await page.getByText("Preparing data", { exact: true }).waitFor();
    const chip = page.getByRole("button", { name: "Deselect scan.pdf" });
    await chip.waitFor({ timeout: 60000 }).catch(async e => { throw Error(String(e) + await page.locator("#log").textContent()); });
    assert.equal(await page.locator("#research-online").isDisabled(), true);
    await page.getByText("Read pages", { exact: true }).click();
    await page.locator("#log details[open] section").first().waitFor();
    assert.match(await page.locator("#log").textContent() ?? "", /Sample holdings.*Page 3.*Asset/s);
    await send(page, "Amount");
    assert.ok(await page.locator("#log .model-required .models-shortcut").isVisible());
    assert.ok(await page.getByLabel("Matching passages").locator("div").isHidden());
    await page.getByText("Matching passages", { exact: true }).click();
    assert.ok(await page.getByLabel("Matching passages").locator("div").isVisible());
    assert.match(await page.getByLabel("Matching passages").textContent() ?? "", /Page 3.*0.01234567/s);
    await send(page, "btc");
    assert.match(await page.getByLabel("Matching passages").last().textContent() ?? "", /Page 3.*BTC/s);
    await send(page, "tc");
    assert.match(await page.getByLabel("Matching passages").last().textContent() ?? "", /No matching text/);
    await chip.click();
    assert.equal(await page.locator("#research-online").isEnabled(), true);
    // A second attachment can use the existing preview, but a changed file
    // with the same name and length must still be parsed.
    await page.locator("#attachment-picker").setInputFiles({ name: "scan.pdf", mimeType: "application/pdf", buffer });
    await chip.waitFor();
    await chip.click();
    // A scan that can't be drawn costs neither the file nor its text.
    const broken = Buffer.from(buffer);
    broken.write("/Height -10", broken.indexOf("/Height 238"));
    await page.locator("#attachment-picker").setInputFiles({ name: "scan.pdf", mimeType: "application/pdf", buffer: broken });
    await chip.waitFor();
    assert.match(await page.locator("#log").textContent() ?? "", /Page 3 was not scanned/);
    await send(page, "Sample");
    assert.match(await page.getByLabel("Matching passages").last().textContent() ?? "", /Page 2.*Sample holdings/s);
    await chip.click();
    await page.locator("#attachment-picker").setInputFiles({
        name: "scan.pdf", mimeType: "application/pdf", buffer: Buffer.alloc(buffer.length),
    });
    await page.locator("#log .error").last().waitFor();
    assert.ok(await chip.isHidden());
    assert.deepEqual(requests, []);
});

test("the local model can answer from an offline scan without running a tool", {
    skip: !process.env.PR3_BROWSER_MODEL, timeout: 180000,
}, async t => {
    const page = await open(t);
    await openModels(page);
    await page.locator("#model-file").setInputFiles(modelFile());
    await page.getByText("Model ready", { exact: true }).waitFor({ timeout: 90000 });
    await page.getByRole("button", { name: "Close settings" }).click();
    const requests: string[] = [];
    page.on("request", request => requests.push(request.url()));
    await page.context().setOffline(true);
    await page.locator("#attachment-picker").setInputFiles(
        fileURLToPath(new URL("../../../crate/pr3-pdf/tests/mixed.pdf", import.meta.url)));
    await page.getByRole("button", { name: "Deselect mixed.pdf" }).waitFor({ timeout: 60000 });
    await send(page, "Which asset has the price 2168.99 in the table on page 3?");
    assert.ok(await page.locator('.msg.assistant.reply[aria-label="PDF answer"] .content > *').first().isVisible());
    assert.match(await page.getByLabel("PDF answer").textContent() ?? "", /ETH/i);
    assert.equal(await page.locator("#log .trace").count(), 0);
    assert.deepEqual(requests, []);
});

test("Photos to Excel reviews two screenshots and exports without network or a chat model", { timeout: 120000 }, async t => {
    const page = await open(t);
    await page.locator('#composer[data-photos-ready="true"]').waitFor();
    const requests: string[] = [];
    page.on("request", request => { if (/^https?:/.test(request.url())) requests.push(request.url()); });
    await page.context().setOffline(true);
    const photo = await readFile(new URL("../../../crate/pr3-photos/tests/portfolio.png", import.meta.url));
    assert.equal(await page.getByRole("button", { name: "Photos to Excel" }).count(), 0);
    await submit(page, "/excel");
    await page.locator("#photo-picker").setInputFiles([
        ...["one", "two"].map(name => ({ name: name + ".png", mimeType: "image/png", buffer: photo })),
        { name: "damaged.png", mimeType: "image/png", buffer: Buffer.from("invalid") },
    ]);
    const amount = page.getByLabel("Cell B2", { exact: true });
    await page.locator("#photos .photo-review").waitFor({ timeout: 90000 }).catch(async error => {
        throw Error(String(error) + " " + await page.locator("#photos").textContent());
    });
    assert.equal(await amount.inputValue(), "0.01234567");
    assert.equal(await page.locator("#photos tr.duplicate").count(), 6);
    await amount.click();
    assert.match(await page.locator(".photo-source").textContent() ?? "", /Photo 1 .* B2/);
    for (const long of ["1".repeat(1025), "€".repeat(342)]) {
        await amount.fill(long);
        assert.equal(await amount.inputValue(), long);
        assert.equal(await page.locator("#export-photos").isDisabled(), true);
        assert.match(await page.locator(".photo-actions").textContent() ?? "", /Cell B2/);
    }
    await amount.fill("001234567890123456789");
    assert.equal(await page.locator("#export-photos").isEnabled(), true);
    assert.equal(await page.locator(".photo-value").textContent(), "001234567890123456789");
    await page.getByLabel("Cell A3", { exact: true }).fill("=1+1");
    assert.equal(await page.locator("#photos tr.duplicate").count(), 2);
    assert.equal(await page.locator("#photos").evaluate(el => el.scrollWidth <= el.clientWidth + 1), true);
    const pending = page.waitForEvent("download");
    await page.locator("#export-photos").click();
    const file = await pending;
    assert.equal(file.suggestedFilename(), "PR3 Photos.xlsx");
    const bytes = await readFile(await file.path());
    assert.match(await page.locator("#photos [role=alert]").textContent() ?? "", /Photo 3 skipped/);
    assert.equal(bytes.readUInt32LE(), 0x04034b50);
    assert.ok(bytes.includes("001234567890123456789"));
    assert.ok(bytes.includes("=1+1"));
    assert.ok(!bytes.includes("<f>"));
    assert.ok(bytes.includes("Photo 2"));
    assert.deepEqual(requests, []);
    await page.locator("#photos .photo-heading button").click();
    assert.equal(await page.locator("#log").textContent(), "");
    await page.locator("#photos tbody").waitFor({ state: "detached" });

    // A pending image takes precedence over web search even for a typo.
    await page.locator("#message-sources summary").first().click();
    await page.locator("#research-online").check();
    await page.locator("#message-sources summary").first().click();
    const chooser = page.waitForEvent("filechooser");
    await page.getByRole("button", { name: "Attach files" }).click();
    await (await chooser).setFiles({ name: "three.png", mimeType: "image/png", buffer: photo });
    assert.equal(await page.locator("#photo-hint").isVisible(), false);
    assert.equal(await page.locator("#photos").isVisible(), false);
    assert.equal(await page.locator("#research-online").isDisabled(), true);
    await submit(page, "convertt");
    assert.match(await page.locator("#photo-hint").textContent() ?? "", /Nothing sent/);
    assert.equal(await page.locator("#text").inputValue(), "convertt");
    await page.setViewportSize({ width: 360, height: 740 });
    await submit(page, "Convert these pictures to Excel");
    await amount.waitFor();
    assert.ok(await amount.evaluate(el => el.scrollWidth <= el.clientWidth));
    assert.equal(await amount.inputValue(), "0.01234567");
    await page.locator("#photos .photo-heading button").click();
    assert.equal(await page.locator("#photo-attachments button").count(), 0);
    assert.equal(await page.locator("#log").textContent(), "");
    assert.deepEqual(requests, []);
});

test("a blocked OCR worker leaves the composer usable and never sends a photo to chat", async t => {
    const page = await browser.newPage();
    t.after(() => page.close());
    await page.addInitScript(() => {
        const WorkerBase = window.Worker;
        window.Worker = class extends WorkerBase {
            constructor(url: string | URL, options?: WorkerOptions) {
                if (String(url).endsWith("/photo-worker.js")) throw new Error("Worker blocked");
                super(url, options);
            }
        };
    });
    await page.goto(url);
    await page.locator('#composer[data-photos-ready="false"]').waitFor();
    await page.getByText("Ready", { exact: true }).waitFor();
    await submit(page, "/excel");
    await page.locator("#photo-picker").setInputFiles(
        fileURLToPath(new URL("../../../crate/pr3-photos/tests/portfolio.png", import.meta.url)));
    await page.getByText(/Photo engine unavailable/).waitFor();
    await page.locator("#photos .photo-heading button").click();
    assert.equal(await page.locator("#log").textContent(), "");
    await send(page, "18 × (7 + 5)");
    await page.locator(".reply").filter({ hasText: "216" }).waitFor();
});

test("workbooks answer inline through the composer and export the selected file offline", { timeout: 90000 }, async t => {
    const page = await open(t);
    await page.locator('#composer[data-photos-ready="true"]').waitFor();
    const requests: string[] = [];
    page.on("request", r => { if (/^https?:/.test(r.url())) requests.push(r.url()); });
    await page.context().setOffline(true);
    await page.locator("#message-sources > summary").click();
    await page.locator("#research-online").check();
    await page.locator("#message-sources > summary").click();
    const file = fileURLToPath(new URL("../../../crate/pr3-workbook/tests/trades.xlsx", import.meta.url));
    await page.locator("#attachment-picker").setInputFiles(file);
    assert.ok(await page.locator("#research-online").isDisabled());
    assert.equal(await page.locator("#workbook").count(), 0);
    await submit(page, "Total revenue by region");
    const report = page.locator("#log .workbook-turn:last-child article");
    const sheet = page.locator("#workbook-attachment select");
    const ask = async (question: string) => {
        await submit(page, question);
        await report.locator("h3").waitFor();
        assert.match(await page.locator("#log .workbook-question").last().textContent() ?? "", new RegExp(question.replace("?", "")));
    };
    await report.getByText(/502\.7/).waitFor();
    assert.match(await report.textContent() ?? "", /240\.2/);
    const columns = report.locator(".workbook-fields");
    assert.equal(await columns.locator("p").first().isVisible(), false);
    await columns.locator("summary").click();
    assert.match(await columns.innerText(), /Asset.*Revenue/);
    assert.equal(await report.locator("progress").count(), 3);
    assert.equal(await sheet.locator("option").count(), 2);
    assert.ok(await page.locator("#log").evaluate(el => el.scrollWidth <= el.clientWidth + 1));
    assert.equal(await page.locator("dialog[open]").count(), 0);
    await ask("What is the average?");
    assert.match(await report.textContent() ?? "", /125\.675/);
    await ask("Is it correct?");
    assert.match(await report.textContent() ?? "", /B4, E4, I4/);
    await ask("where is the issue?");
    assert.match(await report.textContent() ?? "", /Rows 2, 5/);
    assert.doesNotMatch(await report.textContent() ?? "", /Check the question/);
    await ask("find duplicate rows");
    assert.match(await report.textContent() ?? "", /1 extra copy/);
    await ask("compare revenue across sheets");
    assert.match(await report.textContent() ?? "", /103/);
    const downloading = page.waitForEvent("download");
    await report.getByRole("button", { name: "Export report" }).click();
    const download = await downloading;
    assert.equal(download.suggestedFilename(), "PR3 Analysis.xlsx");
    const bytes = await readFile(await download.path());
    assert.ok(bytes.includes("502.7") && bytes.includes("605.7"));
    assert.ok(!bytes.includes("<f>"));
    await ask("What might explain these patterns?");
    assert.ok(await report.getByRole("button", { name: "Open Models" }).isVisible());
    await ask("Set A2 to February");
    assert.equal(await sheet.inputValue(), "January");
    assert.match(await page.locator("#log .workbook-draft").textContent() ?? "", /January!A2/);
    await ask("Set E4 to 10.25");
    await ask("Set B3 to 5");
    const draft = page.locator("#log .workbook-draft");
    assert.match(await draft.textContent() ?? "", /January!E4/);
    await ask("Set B3 to 2.5");
    assert.doesNotMatch(await draft.textContent() ?? "", /January!B3/);
    await ask("Set B3 to 6");
    await draft.getByRole("button", { name: "Remove" }).last().click();
    assert.doesNotMatch(await draft.textContent() ?? "", /January!B3/);
    const copyDownload = page.waitForEvent("download");
    assert.equal(await page.getByRole("button", {name: "Export report"}).count(), 0);
    await submit(page, "Export the revised file");
    const copy = await copyDownload;
    assert.equal(copy.suggestedFilename(), "PR3 Revised.xlsx");
    const copyPath = await copy.path();
    await sheet.selectOption("February");
    await report.getByText(/1 data row/).waitFor();
    await ask("show rows");
    assert.match(await report.textContent() ?? "", /SOL/);
    await page.getByRole("button", {name: "Remove workbook trades.xlsx"}).click();
    assert.equal(await page.locator("#log .workbook-draft").count(), 0);
    assert.match(await page.locator("#log").textContent() ?? "", /502\.7/);
    assert.equal(await page.locator("#workbook-attachment button").count(), 0);
    await page.locator("#attachment-picker").setInputFiles({
        name: "edited.xlsx", mimeType: "application/octet-stream", buffer: await readFile(copyPath),
    });
    await submit(page, "Show E4");
    await report.getByText(/E4 · Cost · 10.25/).waitFor();
    await ask("Show A2");
    assert.match(await report.textContent() ?? "", /A2 · Asset · February/);
    await sheet.selectOption("February");
    await report.getByText(/1 data row/).waitFor();
    await ask("Show A2");
    assert.match(await report.textContent() ?? "", /A2 · Asset · SOL/);
    assert.equal(await sheet.locator("option").count(), 2);
    assert.equal(await page.locator("#log .workbook-question").count(), await page.locator("#log .workbook-turn").count());
    assert.deepEqual(requests, []);
    // Opening Settings explicitly loads the site's model catalog.
    await page.context().setOffline(false);
    await page.locator("#log .workbook-view").getByRole("button", { name: "Open Models" }).first().click();
    await page.locator("#models").waitFor();
    await page.locator("#model-catalog option").first().waitFor({ state: "attached" });
    assert.deepEqual(requests, [url + "models.json"]);
});

test("review then fix and export produces the original worksheet with calculated cells on mobile", async t => {
    const page = await open(t);
    await page.locator('#composer[data-photos-ready="true"]').waitFor();
    const requests: string[] = [];
    page.on("request", request => { if (/^https?:/.test(request.url())) requests.push(request.url()); });
    await page.context().setOffline(true);
    const picker = page.locator("#attachment-picker");
    const sections = fileURLToPath(new URL("../../../crate/pr3-workbook/tests/sections.xlsx", import.meta.url));
    await picker.setInputFiles(sections);
    await submit(page, "Find issues");
    const latest = page.locator("#log .workbook-turn:last-child");
    await latest.getByText("=F9+E9", {exact: true}).waitFor();
    assert.equal(await page.locator("dialog[open]").count(), 0);
    const downloading = page.waitForEvent("download");
    await submit(page, "Fix it and export the revised file");
    const copy = await downloading;
    assert.equal(copy.suggestedFilename(), "PR3 Revised.xlsx");
    assert.equal(await page.locator("#log .workbook-turn").count(), 2);
    assert.equal(await page.getByRole("button", { name: "Export report" }).count(), 0);
    assert.equal(await latest.locator(".workbook-draft tbody tr").count(), 4);
    assert.ok(await page.locator("#log").evaluate(el => el.scrollWidth <= el.clientWidth + 1));
    await page.getByRole("button", {name: "Remove workbook sections.xlsx"}).click();
    await picker.setInputFiles({ name: "result.xlsx", mimeType: "application/octet-stream", buffer: await readFile(await copy.path()) });
    await submit(page, "Show G9");
    await latest.getByText(/G9 · Available · 50/).waitFor();
    assert.match(await latest.textContent() ?? "", /=F9\+E9/);
    await submit(page, "Fix it and export the revised file");
    await latest.getByText(/exact replacement/).waitFor();
    assert.equal(await page.locator("#log .workbook-draft button").count(), 0);
    assert.equal(await page.getByRole("button", {name: "Export report"}).count(), 0);
    await page.getByRole("button", { name: "History" }).click();
    await page.locator("#clear").click();
    await page.locator("#workbook-attachment button").waitFor({state: "detached"});
    assert.equal(await page.locator("#log").textContent(), "");
    assert.deepEqual(requests, []);
});

test("a pending manual edit cannot hide the reviewed repairs on export", async t => {
    const page = await open(t);
    await page.locator('#composer[data-photos-ready="true"]').waitFor();
    await page.context().setOffline(true);
    const picker = page.locator("#attachment-picker");
    await picker.setInputFiles(fileURLToPath(new URL("../../../crate/pr3-workbook/tests/sections.xlsx", import.meta.url)));
    const latest = page.locator("#log .workbook-turn:last-child");
    await submit(page, "Set C7 to 55");
    await latest.getByText("Stock!C7", {exact: true}).waitFor();
    await submit(page, "Find issues");
    await latest.getByText("=F9+E9", {exact:true}).waitFor();
    const download = page.waitForEvent("download", {timeout: 10000});
    await submit(page, "Fix it and export the revised file");
    const result = await download;
    assert.equal(await latest.locator(".workbook-draft tbody tr").count(), 5);
    await page.getByRole("button", {name: "Remove workbook sections.xlsx"}).click();
    await picker.setInputFiles({name:"new.xlsx", mimeType:"application/octet-stream", buffer:await readFile(await result.path())});
    await submit(page, "Show G9");
    await latest.locator("h3").waitFor();
    assert.match(await latest.textContent() ?? "", /G9 · Available · 55/);
    assert.match(await latest.textContent() ?? "", /=F9\+E9/);
});

test("a second review cannot silently restore a declined formula on export", async t => {
    const page = await open(t);
    await page.locator('#composer[data-photos-ready="true"]').waitFor();
    await page.context().setOffline(true);
    const picker = page.locator("#attachment-picker");
    await picker.setInputFiles(fileURLToPath(new URL("../../../crate/pr3-workbook/tests/sections.xlsx", import.meta.url)));
    const latest = page.locator("#log .workbook-turn:last-child");
    await submit(page, "Fix the issues");
    await latest.getByTitle("Remove Stock!H3").click();
    await submit(page, "Find issues");
    await latest.getByText("=C3+E3", {exact: true}).waitFor();
    const downloading = page.waitForEvent("download", {timeout: 10000});
    await submit(page, "Fix it and export the revised file");
    const copy = await downloading;
    assert.equal(await latest.locator(".workbook-draft tbody tr").count(), 3);
    await page.locator("#text").fill("private workbook note");
    await page.getByRole("button", {name: "Remove workbook sections.xlsx"}).click();
    assert.equal(await page.locator("#text").inputValue(), "");
    await picker.setInputFiles({name: "result.xlsx", mimeType: "application/octet-stream", buffer: await readFile(await copy.path())});
    await submit(page, "Find issues");
    await latest.getByText("=C3+E3", {exact: true}).waitFor();
    assert.doesNotMatch(await latest.textContent() ?? "", /=F9\+E9/);
});

test("corrupt Excel data fails locally and leaves the next selection usable", async t => {
    const page = await open(t);
    await page.locator("#attachment-picker").setInputFiles({
        name: "legacy.xls", mimeType: "application/vnd.ms-excel", buffer: Buffer.from("legacy")
    });
    await submit(page, "Private workbook question");
    assert.equal(await page.locator("#text").inputValue(), "Private workbook question");
    assert.equal(await page.locator("#log").textContent(), "");
    assert.ok(await page.locator("#research-online").isDisabled());
    await page.locator("#attachment-picker").setInputFiles({
        name: "bad.xlsx", mimeType: "application/octet-stream", buffer: Buffer.from("broken")
    });
    await submit(page, "Analyze this file");
    await page.locator("#log .workbook-status").filter({hasText: /unencrypted/}).waitFor();
    await page.getByRole("button", { name: "Remove workbook bad.xlsx" }).click();
    await page.locator("#attachment-picker").setInputFiles(
        fileURLToPath(new URL("../../../crate/pr3-workbook/tests/trades.xlsx", import.meta.url)));
    await page.getByRole("button", { name: "Remove workbook trades.xlsx" }).click();
    assert.match(await page.locator("#log").textContent() ?? "", /unencrypted/);
    assert.equal(await page.locator("#research-online").isDisabled(), false);
});

test("the offline chat model can discuss the attached workbook in its own conversation", {
    skip: !process.env.PR3_BROWSER_MODEL, timeout: 180000,
}, async t => {
    const page = await open(t);
    await openModels(page);
    await page.locator("#model-file").setInputFiles(modelFile());
    await page.getByText("Model ready", { exact: true }).waitFor({ timeout: 90000 });
    await page.getByRole("button", { name: "Close settings" }).click();
    const requests: string[] = [];
    page.on("request", r => { if (/^https?:/.test(r.url())) requests.push(r.url()); });
    await page.context().setOffline(true);
    await page.locator("#attachment-picker").setInputFiles(
        fileURLToPath(new URL("../../../crate/pr3-workbook/tests/trades.xlsx", import.meta.url)));
    await submit(page, "Which asset appears in A2? Only give me the asset name.");
    const reply = page.locator("#log .workbook-turn:last-child .workbook-reply");
    await reply.waitFor({timeout: 90000});
    assert.match(await reply.textContent() ?? "", /BTC/i);
    await submit(page, "Could you explain what you just found in one sentence?");
    await reply.waitFor({timeout: 90000});
    assert.ok((await reply.textContent())?.length);
    assert.equal(await page.locator("#log .workbook-turn").count(), 2);
    assert.deepEqual(requests, []);
});
