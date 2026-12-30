/** Values that know who uses them. The README holds the rules. */

type Run = () => void;

let running: Run | null = null;

export class Signal<T> {
  private current: T;
  private readonly users = new Set<Run>();

  constructor(first: T) {
    this.current = first;
  }

  get value(): T {
    if (running) this.users.add(running);
    return this.current;
  }

  set value(next: T) {
    this.current = next;
    for (const run of [...this.users]) run();
  }
}

export function signal<T>(first: T): Signal<T> {
  return new Signal(first);
}

export function computed<T>(work: () => T): { readonly value: T } {
  const result = new Signal<T | undefined>(undefined);
  effect(() => {
    result.value = work();
  });
  return result as { readonly value: T };
}

export function effect(run: () => void | (() => void)): () => void {
  let active = true;
  const again = (): void => {
    if (!active) return;
    running = again;
    run();
    running = null;
  };
  again();
  return () => {
    active = false;
  };
}

export function batch<T>(work: () => T): T {
  return work();
}

export function untracked<T>(work: () => T): T {
  const before = running;
  running = null;
  const result = work();
  running = before;
  return result;
}
