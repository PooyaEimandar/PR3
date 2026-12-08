// Runs a canvas program through the app's real worker prelude in a Node `vm` context:
// a stand-in worker scope, an OffscreenCanvas whose 2D context records what is drawn,
// and the messages the app sends. For the prelude's unit test and for checking the
// programs real models write (canvas-check.ts). It is not a sandbox; the app's is the
// worker.
import vm from 'node:vm';
import { canvasWorkerSource, prelude } from '../src/canvas-app.ts';

export interface Run {
  /** The worker's global object, as the program sees it. */
  scope: Record<string, unknown>;
  canvas: { width: number; height: number; picture: Picture };
  /** Every status line the program showed. */
  statuses: string[];
  /** Every text drawn with fillText or strokeText. */
  texts: string[];
  /** How many drawing calls have been made. */
  drawn(): number;
  /** What failed: a thrown error or a rejected promise. */
  errors: string[];
  send(data: Record<string, unknown>): void;
  tap(x: number, y: number): void;
  settle(ms?: number): Promise<void>;
  stop(): void;
}

/** An error as the app shows it: its name and message, and the program's line it names
 * (the app takes the line from the worker's error event). */
export function describeError(e: unknown, firstLine: number): string {
  if (typeof e !== 'object' || e === null || !('message' in e)) return String(e);
  const { name, message, stack } = e as { name?: string; message: string; stack?: string };
  const at = /program\.js:(\d+)/.exec(stack ?? '');
  const line = at ? ` (line ${Math.max(1, Number(at[1]) - firstLine + 1)})` : '';
  return `${name ?? 'Error'}: ${message}${line}`;
}

/** What is on the canvas: the drawing calls since it was last cleared whole. */
export interface Picture { ops: string[]; texts: string[] }

const round = (v: unknown) => typeof v === 'number' ? Math.round(v) : typeof v === 'string' ? JSON.stringify(v) : typeof v;

class Canvas extends EventTarget {
  width = 300;
  height = 150;
  picture: Picture = { ops: [], texts: [] };
  private context: unknown;
  private count: () => void;
  private text: (t: string) => void;
  constructor(count: () => void, text: (t: string) => void) { super(); this.count = count; this.text = text; }
  private record(key: string, args: unknown[]): void {
    const [x, y, w, h] = args.map(Number);
    if ((key === 'fillRect' || key === 'clearRect') && x! <= 0 && y! <= 0 && x! + w! >= this.width && y! + h! >= this.height) {
      this.picture = { ops: [], texts: [] };
    }
    this.picture.ops.push(`${key}(${args.map(round).join(',')})`);
    if (key === 'fillText' || key === 'strokeText') this.picture.texts.push(String(args[0]));
  }
  getContext(type: string): unknown {
    if (type !== '2d') return null;
    this.context ??= new Proxy({ canvas: this } as Record<string | symbol, unknown>, {
      get: (target, key) => {
        if (key in target) return target[key];
        return (...args: unknown[]) => {
          this.count();
          if (typeof key === 'string') this.record(key, args);
          if (key === 'fillText' || key === 'strokeText') this.text(String(args[0]));
          if (key === 'measureText') return { width: String(args[0]).length * 8 };
          if (key === 'createLinearGradient' || key === 'createRadialGradient' || key === 'createPattern') return { addColorStop() {} };
          if (key === 'getImageData' || key === 'createImageData') {
            return { width: Number(args[2]) || 1, height: Number(args[3]) || 1, data: new Uint8ClampedArray(4 * (Number(args[2]) || 1) * (Number(args[3]) || 1)) };
          }
          if (key === 'getTransform') return { a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 };
          return undefined;
        };
      },
      set: (target, key, value) => { target[key] = value; return true; },
    });
    return this.context;
  }
}

/** Loads `code` behind the prelude and starts it, as the app does. */
export function runProgram(code: string, extra: Record<string, unknown> = {}): Run {
  const listeners: ((event: { data: unknown }) => void)[] = [];
  const timeouts = new Set<ReturnType<typeof setTimeout>>();
  const intervals = new Set<ReturnType<typeof setInterval>>();
  const statuses: string[] = [], texts: string[] = [], errors: string[] = [];
  let calls = 0;
  const { text: source, firstLine } = canvasWorkerSource(code);
  const fault = (e: unknown) => { errors.push(describeError(e, firstLine)); };
  const count = () => { calls++; };
  const text = (t: string) => { texts.push(t); };
  // A worker's global object is an event target, as the prelude expects.
  const scope = Object.assign(new EventTarget(), {
    ...extra,
    console,
    performance,
    EventTarget,
    Event,
    navigator: {},
    OffscreenCanvas: class extends Canvas { constructor() { super(count, text); } },
    postMessage(message: { type?: string; text?: string }) {
      if (message.type === 'status') statuses.push(String(message.text));
      if (message.type === 'error') errors.push(String(message.text));
    },
    setTimeout(fn: () => void, ms?: number, ...args: unknown[]) {
      const id = setTimeout(() => { timeouts.delete(id); try { fn(...(args as [])); } catch (e) { fault(e); } }, ms);
      timeouts.add(id);
      return id;
    },
    clearTimeout(id: ReturnType<typeof setTimeout>) { clearTimeout(id); timeouts.delete(id); },
    setInterval(fn: () => void, ms?: number, ...args: unknown[]) {
      const id = setInterval(() => { try { fn(...(args as [])); } catch (e) { fault(e); } }, ms);
      intervals.add(id);
      return id;
    },
    clearInterval(id: ReturnType<typeof setInterval>) { clearInterval(id); intervals.delete(id); },
    addEventListener(type: string, fn: (event: { data: unknown }) => void) {
      if (type === 'message') listeners.push(fn);
      else EventTarget.prototype.addEventListener.call(scope, type, fn as unknown as EventListener);
    },
  }) as unknown as Record<string, unknown>;
  scope.self = scope;
  vm.createContext(scope);
  const compiled = new vm.Script(source, { filename: 'program.js' });
  scope.install = () => compiled.runInContext(scope, { timeout: 2000 });
  vm.runInContext('(' + prelude.toString() + ')(self, install)', scope, { timeout: 2000 });
  // As the app hands it over.
  const canvas = new Canvas(count, text);
  canvas.width = 360; canvas.height = 360;
  // Delivered inside the context, so a program stuck in a loop is cut off.
  scope.__harness = { listeners, data: null };
  const send = (data: Record<string, unknown>) => {
    (scope.__harness as { data: unknown }).data = data;
    try {
      vm.runInContext('for (const l of __harness.listeners) l({ data: __harness.data })', scope, { timeout: 2000 });
    } catch (e) { fault(e); }
  };
  // A listener's exception reaches the worker's onerror in the app; under Node's
  // EventTarget it escapes as an uncaught exception, so it is caught here instead.
  const caught = fault;
  process.on('uncaughtException', caught);
  send({ type: 'start', canvas });
  return {
    scope, canvas, statuses, texts, errors, send,
    drawn: () => calls,
    tap(x: number, y: number) {
      for (const phase of ['down', 'up']) {
        send({ type: 'pointer', phase, x: Math.round(x), y: Math.round(y), id: 1, kind: 'touch', button: 0, buttons: phase === 'down' ? 1 : 0 });
      }
    },
    settle: (ms = 60) => new Promise(done => setTimeout(done, ms)),
    stop() {
      process.off('uncaughtException', caught);
      for (const id of timeouts) clearTimeout(id);
      for (const id of intervals) clearInterval(id);
    },
  };
}
