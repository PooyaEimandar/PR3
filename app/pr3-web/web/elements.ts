// Fail at startup if the static page and its controls disagree.
export function byId(id: string): HTMLElement;
export function byId<T extends HTMLElement>(id: string, kind: new () => T): T;
export function byId(id: string, kind: new () => HTMLElement = HTMLElement) {
    const element = document.getElementById(id);
    if (!(element instanceof kind)) throw Error("Missing or invalid control: " + id);
    return element;
}
