// Load the packaged Wasm when the page opens, before any photo is selected.
import init, { scan_photo, photo_workbook, analyze_workbook, analysis_workbook, revise_workbook } from "./core/pr3_web.js";
const ready = init();
self.onmessage = async ({ data }) => {
    const { id, image, rows, numbers, workbook } = data;
    try {
        await ready;
        if (workbook?.edits) {
            const result = revise_workbook(workbook.bytes, JSON.stringify(workbook.edits));
            self.postMessage({ id, result }, [result.buffer]);
        } else if (workbook) {
            const { bytes, question, sheet, metric, history } = workbook;
            self.postMessage({ id, result: JSON.parse(analyze_workbook(bytes, question, sheet, metric, JSON.stringify(history))) });
        } else if (image) {
            const result = JSON.parse(scan_photo(image.gray, image.width, image.height));
            self.postMessage({ id, result });
        } else {
            const result = data.report ? analysis_workbook(JSON.stringify(rows)) : photo_workbook(JSON.stringify(rows), numbers);
            self.postMessage({ id, result }, [result.buffer]);
        }
    } catch (error) {
        self.postMessage({ id, error: String(error) });
    }
};
ready.then(() => self.postMessage({ ready: true }), () => self.postMessage({ ready: false }));
