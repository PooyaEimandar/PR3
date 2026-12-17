// Load the packaged Wasm when the page opens, before any photo is selected.
import init, { scan_photo, photo_workbook } from "./core/pr3_web.js";
const ready = init();
self.onmessage = async ({ data }) => {
    const { id, image, rows, numbers } = data;
    try {
        await ready;
        if (image) {
            const result = JSON.parse(scan_photo(image.gray, image.width, image.height));
            self.postMessage({ id, result });
        } else {
            const result = photo_workbook(JSON.stringify(rows), numbers);
            self.postMessage({ id, result }, [result.buffer]);
        }
    } catch (error) {
        self.postMessage({ id, error: String(error) });
    }
};
ready.then(() => self.postMessage({ ready: true }), () => self.postMessage({ ready: false }));
