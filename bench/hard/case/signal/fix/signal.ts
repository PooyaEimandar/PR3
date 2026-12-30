/** Values that know who uses them. The README holds the rules. */

type Result = { failed: boolean; value: unknown };

/** What can be used: a signal or a computed value. */
interface Source {
  /** Brings `result` up to date. */
  refresh(): void;
  result: Result;
}

type Uses = Map<Source, Result>;

/** Where the running effect or computed value notes what it reads. */
let uses: Uses | null = null;
/** The computed values that work right now, from the outside in. */
const working: Computed<unknown>[] = [];
/** Batches and effects that run right now. Waiting effects wait for all of them. */
let depth = 0;
let flushing = false;
/** Counts the changes, so that a computed value is checked once for each. */
let clock = 0;
/** In the order in which they were created. */
const effects = new Set<Effect>();

const MOST_RUNS = 100;

function same(a: Result, b: Result): boolean {
  return a.failed === b.failed && Object.is(a.value, b.value);
}

function changed(used: Uses): boolean {
  for (const [source, seen] of used) {
    source.refresh();
    if (!same(source.result, seen)) return true;
  }
  return false;
}

function using<T>(next: Uses | null, work: () => T): T {
  const before = uses;
  uses = next;
  try {
    return work();
  } finally {
    uses = before;
  }
}

function read<T>(source: Source): T {
  source.refresh();
  const { result } = source;
  if (uses && !uses.has(source)) uses.set(source, result);
  if (result.failed) throw result.value;
  return result.value as T;
}

export class Signal<T> implements Source {
  result: Result;

  constructor(first: T) {
    this.result = { failed: false, value: first };
  }

  refresh(): void {}

  get value(): T {
    return read<T>(this);
  }

  set value(next: T) {
    if (working.length > 0) throw new Error("a computed value cannot set a signal");
    if (Object.is(this.result.value, next)) return;
    this.result = { failed: false, value: next };
    clock += 1;
    flush();
  }
}

class Computed<T> implements Source {
  result: Result = { failed: false, value: undefined };
  private readonly work: () => T;
  /** None before the first time, and after a circle, whose errors depend on who asked first. */
  private used: Uses | null = null;
  private checked = -1;
  circle = false;

  constructor(work: () => T) {
    this.work = work;
  }

  get value(): T {
    return read<T>(this);
  }

  refresh(): void {
    const at = working.indexOf(this as Computed<unknown>);
    if (at >= 0) {
      for (const one of working.slice(at)) one.circle = true;
      throw new Error("a computed value needs itself");
    }
    if (this.used && (this.checked === clock || !changed(this.used))) {
      this.checked = clock;
      return;
    }
    const used: Uses = new Map();
    this.circle = false;
    working.push(this as Computed<unknown>);
    try {
      this.result = { failed: false, value: using(used, this.work) };
    } catch (error) {
      this.result = { failed: true, value: error };
    } finally {
      working.pop();
    }
    this.used = this.circle ? null : used;
    this.checked = clock;
  }
}

class Effect {
  private readonly body: () => unknown;
  private used: Uses = new Map();
  private cleanup: (() => void) | null = null;

  constructor(body: () => unknown) {
    this.body = body;
    effects.add(this);
  }

  changed(): boolean {
    return changed(this.used);
  }

  /** Takes everything used as seen. */
  settle(): void {
    for (const source of this.used.keys()) this.used.set(source, source.result);
  }

  run(): void {
    depth += 1;
    try {
      this.clean();
      this.used = new Map();
      const cleanup = using(this.used, this.body);
      if (typeof cleanup === "function") this.cleanup = cleanup as () => void;
      if (!effects.has(this)) this.clean();
    } finally {
      depth -= 1;
    }
  }

  stop(): void {
    if (!effects.delete(this)) return;
    depth += 1;
    try {
      this.clean();
    } finally {
      depth -= 1;
      flush();
    }
  }

  private clean(): void {
    const { cleanup } = this;
    this.cleanup = null;
    if (cleanup) using(null, cleanup);
  }
}

/** Runs the effects that must, one after the other. */
function flush(): void {
  if (depth > 0 || flushing) return;
  flushing = true;
  const runs = new Map<Effect, number>();
  let first: { error: unknown } | null = null;
  try {
    for (;;) {
      const next = [...effects].find((one) => effects.has(one) && one.changed());
      if (!next) break;
      const count = runs.get(next) ?? 0;
      if (count === MOST_RUNS) {
        for (const one of effects) one.settle();
        throw new Error("effects keep setting off each other");
      }
      runs.set(next, count + 1);
      try {
        next.run();
      } catch (error) {
        first ??= { error };
      }
    }
  } finally {
    flushing = false;
  }
  if (first) throw first.error;
}

export function signal<T>(first: T): Signal<T> {
  return new Signal(first);
}

export function computed<T>(work: () => T): { readonly value: T } {
  return new Computed(work);
}

export function effect(run: () => void | (() => void)): () => void {
  const made = new Effect(run);
  try {
    made.run();
  } catch (error) {
    made.stop();
    throw error;
  }
  flush();
  return () => made.stop();
}

export function batch<T>(work: () => T): T {
  depth += 1;
  let result: T;
  try {
    result = work();
  } catch (error) {
    depth -= 1;
    try {
      flush();
    } catch {
      // The error of the batch itself goes on.
    }
    throw error;
  }
  depth -= 1;
  flush();
  return result;
}

export function untracked<T>(work: () => T): T {
  return using(null, work);
}
