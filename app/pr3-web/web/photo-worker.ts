// Load the packaged Wasm when the page opens, before any photo is selected.
import init, { PdfReader, photo_workbook, analyze_workbook, analysis_workbook, revise_workbook } from "./core/pr3_web.js";
import type { Payload, Reply } from "./photo-jobs.ts";

async function loadRecognizer() {
    // A tiny function containing i8x16.splat detects SIMD before fetching
    // the model weights. Only one of the two builds is needed in this tab.
    const simd = WebAssembly.validate(new Uint8Array([
        0, 97, 115, 109, 1, 0, 0, 0, 1, 4, 1, 96, 0, 0, 3, 2, 1, 0,
        10, 9, 1, 7, 0, 65, 0, 253, 15, 26, 11,
    ]));
    const ocr = simd ? await import("./simd/pr3_web_ocr.js") : await import("./ocr/pr3_web_ocr.js");
    await ocr.default();
    let scanner: InstanceType<typeof ocr.Recognizer> | undefined;
    return () => scanner ??= new ocr.Recognizer();
}

let start!: (module?: WebAssembly.Module) => void;
const core = new Promise<WebAssembly.Module | undefined>(resolve => { start = resolve; })
    .then(module => module ? init({ module_or_path: module }) : init());
const ready = Promise.all([core, loadRecognizer()]);
const send = (reply: Reply, transfer: Transferable[] = []) => self.postMessage(reply, transfer);
const reading = new Set<number>();
type Request = ((Payload | { kind: "cancel" }) & { id: number }) | { kind: "init"; module?: WebAssembly.Module };
self.onmessage = async ({ data }: MessageEvent<Request>) => {
    if (data.kind === "init") {
        start(data.module);
        return;
    }
    const { id } = data;
    if (data.kind === "cancel") {
        reading.delete(id);
        return;
    }
    if (data.kind === "pdf") reading.add(id);
    try {
        const [, scanner] = await ready;
        if (data.kind === "pdf") {
            if (!reading.has(id)) return;
            const reader = new PdfReader(data.bytes);
            try {
                let page;
                while ((page = reader.next_scan()) !== undefined) {
                    send({ id, page, total: reader.page_count() });
                    // Process Stop messages between scans without reloading Wasm.
                    await new Promise(resolve => setTimeout(resolve, 0));
                    if (!reading.has(id)) return;
                    reader.scan_next(scanner());
                }
            } finally {
                if (reader.next_scan() !== undefined) reader.free();
            }
            send({ id, result: JSON.parse(reader.finish()) });
        } else if (data.kind === "analyze") {
            const { bytes, question, sheet, metric, history } = data;
            send({ id, result: JSON.parse(analyze_workbook(bytes, question, sheet, metric, JSON.stringify(history))) });
        } else if (data.kind === "scan") {
            const { gray, width, height } = data.image;
            send({ id, result: JSON.parse(scanner().photo(gray, width, height)) });
        } else {
            const result = data.kind === "revise" ? revise_workbook(data.bytes, JSON.stringify(data.edits))
                : data.report ? analysis_workbook(JSON.stringify(data.rows)) : photo_workbook(JSON.stringify(data.rows), data.numbers);
            send({ id, result }, [result.buffer]);
        }
    } catch (error) {
        send({ id, error: String(error) });
    } finally {
        reading.delete(id);
    }
};
ready.then(() => send({ ready: true }), () => send({ ready: false }));
