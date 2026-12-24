// Load the packaged Wasm when the page opens, before any photo is selected.
import init, { scan_photo, photo_workbook, analyze_workbook, analysis_workbook, revise_workbook } from "./core/pr3_web.js";
import type { Payload, Reply } from "./photo-jobs.ts";

const ready = init();
const send = (reply: Reply, transfer: Transferable[] = []) => self.postMessage(reply, transfer);
self.onmessage = async ({ data }: MessageEvent<Payload & { id: number }>) => {
    const { id } = data;
    try {
        await ready;
        if (data.kind === "analyze") {
            const { bytes, question, sheet, metric, history } = data;
            send({ id, result: JSON.parse(analyze_workbook(bytes, question, sheet, metric, JSON.stringify(history))) });
        } else if (data.kind === "scan") {
            const { gray, width, height } = data.image;
            send({ id, result: JSON.parse(scan_photo(gray, width, height)) });
        } else {
            const result = data.kind === "revise" ? revise_workbook(data.bytes, JSON.stringify(data.edits))
                : data.report ? analysis_workbook(JSON.stringify(data.rows)) : photo_workbook(JSON.stringify(data.rows), data.numbers);
            send({ id, result }, [result.buffer]);
        }
    } catch (error) {
        send({ id, error: String(error) });
    }
};
ready.then(() => send({ ready: true }), () => send({ ready: false }));
