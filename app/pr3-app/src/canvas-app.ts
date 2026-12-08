// The host transfers only a canvas and input events to a worker in a separate-origin,
// network-disabled frame. The trusted prelude and generated program are parsed
// separately. See doc/security.md, "Programs the model writes".

export interface CanvasAppHost {
  /** A line the program shows with `alert` or in a status element. */
  status(text: string): void;
  /** The program's canvas size in pixels. */
  size(width: number, height: number): void;
  /** An error the program hit; it may still be running. */
  error(text: string): void;
  /** The program ended and its worker is gone. */
  ended(reason: string): void;
}

export interface CanvasApp {
  stop(): void;
  /** Holds the program's timers and frames while it is out of view. */
  pause(paused: boolean): void;
}

/** Longest a program may go without answering before it is ended, in milliseconds. */
const UNRESPONSIVE_MS = 5000;
/** Why a program that stopped answering was ended. */
export const UNRESPONSIVE = "Stopped: the program stopped responding.";
const STATUS_CHARS = 200;
let running: { stop(reason: string): void } | undefined;

export function canvasAppsSupported(): boolean {
  return typeof Worker === "function" && typeof OffscreenCanvas === "function"
    && typeof HTMLCanvasElement.prototype.transferControlToOffscreen === "function";
}

// Serialized into the worker, so it may use nothing from this module. `scope` is the
// worker's global object; everything here is the worker's own.
export function prelude(scope: any, install: (program: string) => void): void {
  const post = scope.postMessage.bind(scope);
  const later = scope.setTimeout.bind(scope);
  const cancel = scope.clearTimeout.bind(scope);
  const every = scope.setInterval.bind(scope);
  const listen = scope.addEventListener.bind(scope);
  const now = () => scope.performance.now();
  const seal = (target: any, names: string[]) => {
    for (const name of names) {
      for (let o = target; o; o = Object.getPrototypeOf(o)) {
        try { delete o[name]; } catch { /* Checked below. */ }
      }
      if (name in target) {
        try { Object.defineProperty(target, name, { value: undefined }); } catch { /* Checked by the app's sandbox test. */ }
      }
    }
  };
  seal(scope, ["fetch", "XMLHttpRequest", "WebSocket", "WebTransport", "EventSource", "importScripts",
    "indexedDB", "caches", "cookieStore", "Worker", "SharedWorker", "BroadcastChannel", "Notification",
    "FontFace", "fonts", "postMessage", "close", "__TAURI__", "__TAURI_INTERNALS__", "ipc"]);
  if (scope.navigator) seal(scope.navigator, ["storage", "locks", "serviceWorker", "sendBeacon"]);

  let sent = 0, since = now();
  const status = (text: unknown) => {
    const t = now();
    if (t - since > 1000) { since = t; sent = 0; }
    if (++sent <= 20) post({ type: "status", text: String(text).slice(0, 200) });
  };
  let paused = false;
  const held: (() => void)[] = [];
  const gate = (fn: (...a: unknown[]) => void) => (...args: unknown[]) => {
    if (paused) held.push(() => fn(...args)); else fn(...args);
  };
  scope.setTimeout = (fn: unknown, ms?: number, ...args: unknown[]) =>
    typeof fn === "function" ? later(gate(fn as (...a: unknown[]) => void), ms, ...args) : 0;
  scope.setInterval = (fn: unknown, ms?: number, ...args: unknown[]) =>
    typeof fn === "function" ? every(() => { if (!paused) (fn as (...a: unknown[]) => void)(...args); }, Math.max(Number(ms) || 0, 4)) : 0;
  scope.requestAnimationFrame = (fn: unknown) =>
    typeof fn === "function" ? later(gate(() => (fn as (t: number) => void)(now())), 16) : 0;
  scope.cancelAnimationFrame = cancel;
  scope.alert = status;
  scope.confirm = (text: unknown) => { status(text); return true; };
  scope.prompt = () => null;

  every(() => post({ type: "beat" }), 1000);
  let canvas: any;
  const extra = (target: any, element: any) => {
    target.style = {};
    target.classList = { add() {}, remove() {}, toggle() {}, contains: () => false };
    for (const name of ["setAttribute", "removeAttribute", "focus", "blur", "appendChild", "append", "remove", "insertBefore", "removeChild", "replaceChildren"]) {
      target[name] = () => element;
    }
    target.getAttribute = () => null;
  };
  // An element a program expected beside its canvas: what it writes shows as status.
  const stub = () => {
    const element: any = new EventTarget();
    extra(element, element);
    let text = "";
    for (const name of ["textContent", "innerText", "innerHTML", "value"]) {
      Object.defineProperty(element, name, {
        get: () => text,
        set: (value: unknown) => { text = String(value); status(text.replace(/<[^>]*>/g, " ")); },
      });
    }
    return element;
  };
  const body = stub();
  const doc: any = new EventTarget();
  Object.assign(doc, { body, documentElement: body, head: body, readyState: "complete", title: "" });
  // The canvas for what is named like one, or for the first name that is not named
  // like a label or a button; a stub for the rest.
  const isCanvas = (name: string) => /canvas|game|board|screen|stage|^#?cv?$/i.test(name);
  const isOther = (name: string) => /status|score|message|msg|info|text|label|result|turn|winner|restart|reset|button|btn|player|title/i.test(name);
  let given = false;
  const pick = (name: string) => {
    if (isCanvas(name) || (!given && !isOther(name))) { given = true; return canvas; }
    return stub();
  };
  doc.getElementById = (id: string) => pick(String(id));
  doc.querySelector = (selector: string) => pick(String(selector));
  doc.querySelectorAll = (selector: string) => [pick(String(selector))];
  doc.getElementsByTagName = (tag: string) => [String(tag).toLowerCase() === "canvas" ? canvas : stub()];
  doc.createElement = (tag: string) => {
    if (String(tag).toLowerCase() !== "canvas") return stub();
    if (!given) { given = true; return canvas; }
    const spare: any = new scope.OffscreenCanvas(300, 150);
    extra(spare, spare);
    return spare;
  };
  scope.document = doc;
  scope.window = scope;
  Object.defineProperty(scope, "innerWidth", { get: () => canvas?.width ?? 0 });
  Object.defineProperty(scope, "innerHeight", { get: () => canvas?.height ?? 0 });
  scope.devicePixelRatio = 1;

  const fire = (target: any, type: string, props: Record<string, unknown>) => {
    const event: any = new Event(type, { cancelable: true });
    for (const [key, value] of Object.entries(props)) {
      try { Object.defineProperty(event, key, { value }); } catch { /* A built-in field. */ }
    }
    Object.defineProperty(event, "currentTarget", { value: target });
    target.dispatchEvent(event);
    const handler = target["on" + type];
    if (typeof handler === "function") handler.call(target, event);
  };
  const deliver = (types: string[], props: Record<string, unknown>, onCanvas: boolean) => {
    for (const type of types) {
      if (onCanvas) fire(canvas, type, { ...props, target: canvas });
      fire(doc, type, { ...props, target: onCanvas ? canvas : body });
      fire(scope, type, { ...props, target: onCanvas ? canvas : body });
    }
  };
  let width = 0, height = 0;
  const measure = () => {
    if (canvas.width !== width || canvas.height !== height) {
      width = canvas.width; height = canvas.height;
      post({ type: "size", width, height });
    }
  };
  listen("message", (message: MessageEvent) => {
    const data = message.data;
    if (data.type === "start") {
      if (canvas) return;
      canvas = data.canvas;
      extra(canvas, canvas);
      Object.defineProperty(canvas, "clientWidth", { get: () => canvas.width });
      Object.defineProperty(canvas, "clientHeight", { get: () => canvas.height });
      Object.defineProperty(canvas, "offsetWidth", { get: () => canvas.width });
      Object.defineProperty(canvas, "offsetHeight", { get: () => canvas.height });
      canvas.getBoundingClientRect = () =>
        ({ left: 0, top: 0, x: 0, y: 0, right: canvas.width, bottom: canvas.height, width: canvas.width, height: canvas.height });
      canvas.parentNode = canvas.parentElement = body;
      scope.canvas = canvas;
      every(measure, 250);
      install(data.program);
      scope.__pr3_program();
      measure();
      fire(doc, "DOMContentLoaded", {});
      fire(scope, "load", {});
    } else if (data.type === "pause") {
      paused = data.paused === true;
      if (!paused) for (const run of held.splice(0)) run();
    } else if (data.type === "pointer") {
      const point = { offsetX: data.x, offsetY: data.y, clientX: data.x, clientY: data.y, pageX: data.x, pageY: data.y, x: data.x, y: data.y };
      const touch = [{ ...point, identifier: data.id, target: canvas }];
      const props = {
        ...point, button: data.button, buttons: data.buttons, pointerId: data.id, pointerType: data.kind,
        isPrimary: true, touches: data.phase === "up" ? [] : touch, changedTouches: touch, targetTouches: touch,
        shiftKey: data.shift, ctrlKey: data.ctrl, altKey: data.alt, metaKey: data.meta,
      };
      const types: Record<string, string[]> = {
        down: ["pointerdown", "mousedown", "touchstart"],
        move: ["pointermove", "mousemove", "touchmove"],
        up: ["pointerup", "mouseup", "touchend", "click"],
      };
      deliver(types[data.phase] ?? [], props, true);
    } else if (data.type === "key") {
      deliver([data.phase === "down" ? "keydown" : "keyup"], {
        key: data.key, code: data.code, keyCode: data.keyCode, which: data.keyCode, repeat: data.repeat,
        shiftKey: data.shift, ctrlKey: data.ctrl, altKey: data.alt, metaKey: data.meta,
      }, false);
    }
  });
  listen("unhandledrejection", (event: PromiseRejectionEvent) => {
    post({ type: "error", text: String(event.reason?.message ?? event.reason).slice(0, 200) });
  });
}

// Capture the loader before the prelude removes it. Only the trusted start
// handler receives it, and both scripts execute under the isolated frame's CSP.
function programLoader(scope: any): (program: string) => void {
  const load = scope.importScripts.bind(scope);
  return program => {
    const url = URL.createObjectURL(new Blob([program], { type: "text/javascript" }));
    try { load(url); } finally { URL.revokeObjectURL(url); }
  };
}

export function canvasWorkerSource(code: string): { text: string; firstLine: number } {
  return { text: "self.__pr3_program = function () {\n" + code + "\n};", firstLine: 2 };
}

/** Starts `code` drawing on `canvas`, ending any other running program first. */
export function runCanvasApp(canvas: HTMLCanvasElement, code: string, host: CanvasAppHost): CanvasApp {
  running?.stop("Stopped: another program started.");
  const { text, firstLine } = canvasWorkerSource(code);
  const frame = document.createElement("iframe");
  frame.hidden = true;
  // The frame lives exclusively on pr3-canvas. Keeping that distinct origin
  // lets WebKit import a local blob without giving the frame the app's origin.
  frame.setAttribute("sandbox", "allow-scripts allow-same-origin");
  const webScheme = location.protocol === "http:" || location.protocol === "https:";
  frame.src = webScheme ? location.protocol + "//pr3-canvas.localhost/" : "pr3-canvas://localhost/";
  const channel = new MessageChannel();
  let worker: MessagePort | undefined = channel.port1;
  const bootstrap = "(" + prelude.toString() + ")(self, (" + programLoader.toString() + ")(self));";
  frame.addEventListener("load", () => {
    if (worker) frame.contentWindow?.postMessage({ bootstrap }, "*", [channel.port2]);
  }, { once: true });
  const offscreen = canvas.transferControlToOffscreen();
  let width = 360, height = 360, lastBeat = performance.now(), paused = false, started = false;
  offscreen.width = width; offscreen.height = height;
  canvas.style.aspectRatio = `${width} / ${height}`;
  // A frozen program burns the battery out of view too, so this runs while paused;
  // its heartbeat is not held. A background page runs timers late: time it slept for
  // does not count against the program.
  let lastTick = performance.now();
  const watchdog = setInterval(() => {
    const t = performance.now();
    if (t - lastTick > 2000) lastBeat = Math.max(lastBeat, t - 1000);
    lastTick = t;
    if (t - lastBeat > UNRESPONSIVE_MS) end(UNRESPONSIVE);
  }, 1000);
  const abort = new AbortController();
  const end = (reason: string) => {
    if (!worker) return;
    worker.close(); worker = undefined;
    channel.port2.close(); frame.remove();
    clearInterval(watchdog); abort.abort();
    if (running === app) running = undefined;
    host.ended(reason);
  };
  const app = { stop: end };
  running = app;
  worker.onmessage = ({ data }) => {
    if (!data || typeof data !== "object") return;
    if (data.type === "fault") {
      const line = data.line ? ` (line ${Math.max(1, data.line - firstLine + 1)})` : "";
      const reason = String(data.message || "The program failed").slice(0, STATUS_CHARS - 12) + line;
      host.error(reason);
      if (!started) end(reason);
    } else if (data.type === "beat") lastBeat = performance.now();
    else if (data.type === "status" && typeof data.text === "string") host.status(data.text.slice(0, STATUS_CHARS));
    else if (data.type === "error" && typeof data.text === "string") host.error(data.text.slice(0, STATUS_CHARS));
    else if (data.type === "size") {
      started = true;
      const w = Number(data.width), h = Number(data.height);
      if (w >= 1 && h >= 1 && w <= 8192 && h <= 8192) {
        width = w; height = h;
        canvas.style.aspectRatio = `${w} / ${h}`;
        host.size(w, h);
      }
    }
  };
  document.body.append(frame);
  worker.postMessage({ type: "start", program: text, canvas: offscreen }, [offscreen]);

  // Where a pointer is in the program's pixels, past any letterboxing of the canvas.
  const point = (event: PointerEvent) => {
    const box = canvas.getBoundingClientRect();
    const scale = Math.min(box.width / width, box.height / height) || 1;
    const left = box.left + (box.width - width * scale) / 2, top = box.top + (box.height - height * scale) / 2;
    return { x: Math.round((event.clientX - left) / scale), y: Math.round((event.clientY - top) / scale) };
  };
  let moved = 0;
  const pointer = (phase: string) => (event: PointerEvent) => {
    if (!worker) return;
    if (phase === "move") {
      const t = performance.now();
      if (t - moved < 16) return;
      moved = t;
    }
    if (phase === "down") canvas.focus({ preventScroll: true });
    worker.postMessage({
      type: "pointer", phase, ...point(event), id: event.pointerId, kind: event.pointerType,
      button: event.button, buttons: event.buttons,
      shift: event.shiftKey, ctrl: event.ctrlKey, alt: event.altKey, meta: event.metaKey,
    });
  };
  const options = { signal: abort.signal };
  canvas.addEventListener("pointerdown", pointer("down"), options);
  canvas.addEventListener("pointermove", pointer("move"), options);
  canvas.addEventListener("pointerup", pointer("up"), options);
  const key = (phase: string) => (event: KeyboardEvent) => {
    if (!worker || event.key === "Tab" || event.key === "Escape") return;
    if (event.key.startsWith("Arrow") || event.key === " ") event.preventDefault();
    worker.postMessage({
      type: "key", phase, key: event.key, code: event.code, keyCode: event.keyCode, repeat: event.repeat,
      shift: event.shiftKey, ctrl: event.ctrlKey, alt: event.altKey, meta: event.metaKey,
    });
  };
  canvas.addEventListener("keydown", key("down"), options);
  canvas.addEventListener("keyup", key("up"), options);
  return {
    stop: () => end("Stopped."),
    pause(next: boolean) {
      if (!worker || next === paused) return;
      paused = next;
      worker.postMessage({ type: "pause", paused });
    },
  };
}

/** A stored `create_canvas_app` result, checked as the host checks it. */
export function parseCanvasApp(output: string): { title: string; code: string } | null {
  let value: unknown;
  try { value = JSON.parse(output); } catch { return null; }
  if (!value || typeof value !== "object") return null;
  const { version, title, code } = value as Record<string, unknown>;
  if (version !== 1 || typeof title !== "string" || typeof code !== "string") return null;
  if (!title || [...title].length > 60 || !code.trim() || new TextEncoder().encode(code).length > 32 * 1024) return null;
  return { title, code };
}
