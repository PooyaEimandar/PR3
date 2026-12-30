import assert from "node:assert/strict";
import { test } from "node:test";
import { batch, computed, effect, signal, untracked } from "./signal.ts";

/** An effect that notes every value of `read`. */
function watch<T>(read: () => T): { seen: T[]; stop: () => void } {
  const seen: T[] = [];
  const stop = effect(() => {
    seen.push(read());
  });
  return { seen, stop };
}

test("the same value is no change", () => {
  const a = signal(Number.NaN);
  const { seen } = watch(() => a.value);
  a.value = Number.NaN;
  a.value = 0;
  a.value = -0;
  a.value = -0;
  assert.deepEqual(seen, [Number.NaN, 0, -0]);
  const list = signal([1]);
  const lists = watch(() => list.value.length);
  list.value = [1];
  assert.equal(lists.seen.length, 2);
});

test("only what the latest run read is used", () => {
  const which = signal(true);
  const a = signal("a");
  const b = signal("b");
  let worked = 0;
  const chosen = computed(() => {
    worked += 1;
    return which.value ? a.value : b.value;
  });
  const { seen } = watch(() => chosen.value);
  b.value = "b2";
  assert.equal(worked, 1);
  which.value = false;
  a.value = "a2";
  assert.equal(worked, 2);
  b.value = "b3";
  assert.deepEqual(seen, ["a", "b2", "b3"]);
});

test("a computed value works no more than it must", () => {
  const a = signal(1);
  let odd = 0;
  let text = 0;
  const isOdd = computed(() => {
    odd += 1;
    return a.value % 2 === 1;
  });
  const words = computed(() => {
    text += 1;
    return isOdd.value ? "odd" : "even";
  });
  const { seen } = watch(() => words.value);
  a.value = 3;
  a.value = 5;
  assert.deepEqual([odd, text, seen], [3, 1, ["odd"]]);
  a.value = 6;
  assert.deepEqual([odd, text, seen], [4, 2, ["odd", "even"]]);
  const other = signal(0);
  other.value = 1;
  assert.equal(words.value, "even");
  assert.deepEqual([odd, text], [4, 2]);
});

test("nothing works that nobody reads", () => {
  const a = signal(1);
  let worked = 0;
  const b = computed(() => {
    worked += 1;
    return a.value;
  });
  const { stop } = watch(() => b.value);
  stop();
  a.value = 2;
  a.value = 3;
  assert.equal(worked, 1);
  assert.equal(b.value, 3);
  a.value = 4;
  a.value = 3;
  assert.equal(b.value, 3);
  assert.equal(worked, 2);
});

test("no source is asked that may no longer be needed", () => {
  const list = signal<number[] | null>([1]);
  const has = computed(() => list.value !== null);
  const first = computed(() => {
    if (!list.value) throw new Error("asked for nothing");
    return list.value[0];
  });
  const { seen } = watch(() => (has.value ? first.value : "none"));
  list.value = null;
  list.value = [2];
  assert.deepEqual(seen, [1, "none", 2]);
});

test("never an old value beside a new one", () => {
  const a = signal(1);
  const b = computed(() => a.value + 1);
  const c = computed(() => b.value + a.value);
  const { seen } = watch(() => [a.value, b.value, c.value].join());
  a.value = 2;
  a.value = 3;
  assert.deepEqual(seen, ["1,2,3", "2,3,5", "3,4,7"]);
});

test("order of the effects", () => {
  const a = signal(0);
  const b = signal(0);
  const order: string[] = [];
  effect(() => {
    order.push(`one ${b.value}`);
  });
  effect(() => {
    order.push(`two ${a.value}`);
    b.value = a.value;
    order.push("two done");
  });
  effect(() => {
    order.push(`three ${a.value}`);
  });
  order.length = 0;
  a.value = 1;
  assert.deepEqual(order, ["two 1", "two done", "one 1", "three 1"]);
});

test("batches", () => {
  const a = signal(1);
  const b = signal(1);
  const sum = computed(() => a.value + b.value);
  const { seen } = watch(() => sum.value);
  const result = batch(() => {
    a.value = 2;
    assert.equal(sum.value, 3);
    batch(() => {
      b.value = 2;
    });
    assert.deepEqual(seen, [2]);
    return "done";
  });
  assert.equal(result, "done");
  assert.deepEqual(seen, [2, 4]);
  const direct = watch(() => a.value);
  batch(() => {
    a.value = 9;
    a.value = 2;
  });
  batch(() => {
    a.value = 3;
    b.value = 1;
  });
  assert.deepEqual([seen, direct.seen], [[2, 4], [2, 3]]);
  const wrong = new Error("wrong");
  assert.throws(
    () =>
      batch(() => {
        a.value = 7;
        throw wrong;
      }),
    (error) => error === wrong,
  );
  assert.deepEqual(direct.seen, [2, 3, 7]);
  a.value = 8;
  assert.deepEqual(direct.seen, [2, 3, 7, 8]);
});

test("cleaning up", () => {
  const a = signal(1);
  const b = signal(1);
  const seen: string[] = [];
  const stop = effect(() => {
    const now = a.value;
    seen.push(`run ${now}`);
    return () => {
      seen.push(`clean ${now} ${b.value}`);
    };
  });
  b.value = 2;
  a.value = 2;
  b.value = 3;
  stop();
  stop();
  a.value = 3;
  assert.deepEqual(seen, ["run 1", "clean 1 2", "run 2", "clean 2 3"]);
});

test("untracked", () => {
  const a = signal(1);
  const b = signal(1);
  const { seen } = watch(() => a.value + untracked(() => b.value));
  b.value = 5;
  assert.deepEqual(seen, [2]);
  a.value = 2;
  assert.deepEqual(seen, [2, 7]);
  const wrong = watch(() => {
    try {
      untracked(() => {
        throw new Error("inside");
      });
    } catch {}
    return b.value;
  });
  b.value = 6;
  assert.deepEqual(wrong.seen, [5, 6]);
});

test("an effect that sets what it uses", () => {
  const a = signal(0);
  const seen: number[] = [];
  effect(() => {
    seen.push(a.value);
    if (a.value > 0 && a.value < 5) {
      a.value += 1;
      seen.push(a.value * 10);
    }
  });
  a.value = 3;
  assert.deepEqual(seen, [0, 3, 40, 4, 50, 5]);
});

test("effects without an end", () => {
  const on = signal(false);
  const a = signal(0);
  let runs = 0;
  effect(() => {
    runs += 1;
    if (on.value) a.value += 1;
  });
  assert.throws(() => {
    on.value = true;
  }, Error);
  assert.equal(runs, 101);
  signal(1).value = 2;
  const other = signal(1);
  const { seen } = watch(() => other.value);
  other.value = 2;
  assert.deepEqual([runs, seen], [101, [1, 2]]);
  on.value = false;
  assert.equal(runs, 102);
  a.value = -1;
  assert.equal(runs, 102);
});

test("many effects are no endless ones", () => {
  const a = signal(0);
  let runs = 0;
  for (let n = 0; n < 250; n += 1) {
    effect(() => {
      runs += a.value;
    });
  }
  a.value = 1;
  assert.equal(runs, 250);
});

test("a computed value sets nothing", () => {
  const a = signal(1);
  const b = signal(1);
  const bad = computed(() => {
    if (a.value === 1) b.value = 2;
    return a.value;
  });
  assert.throws(() => bad.value, Error);
  assert.equal(b.value, 1);
  a.value = 2;
  assert.equal(bad.value, 2);
  b.value = 3;
  assert.equal(b.value, 3);
});

test("circles", () => {
  const on = signal(true);
  const a: { readonly value: number } = computed(() => (on.value ? b.value : 1));
  const b: { readonly value: number } = computed(() => a.value + 1);
  assert.throws(() => a.value, Error);
  assert.throws(() => b.value, Error);
  on.value = false;
  assert.deepEqual([a.value, b.value], [1, 2]);
  on.value = true;
  assert.throws(() => b.value, Error);
  on.value = false;
  assert.deepEqual([b.value, a.value], [2, 1]);
});

test("a computed value that throws", () => {
  const a = signal(1);
  const wrong = new Error("wrong");
  let worked = 0;
  const bad = computed(() => {
    worked += 1;
    if (a.value === 1) throw wrong;
    return a.value;
  });
  for (let n = 0; n < 3; n += 1) assert.throws(() => bad.value, (error) => error === wrong);
  assert.equal(worked, 1);
  const { seen } = watch(() => {
    try {
      return bad.value;
    } catch {
      return "failed";
    }
  });
  a.value = 2;
  a.value = 1;
  assert.deepEqual([seen, worked], [["failed", 2, "failed"], 3]);
});

test("effects that throw", () => {
  const a = signal(1);
  const seen: string[] = [];
  const errors = [new Error("first"), new Error("second")];
  for (const [at, error] of errors.entries()) {
    effect(() => {
      seen.push(`${at} ${a.value}`);
      if (a.value === 2) throw error;
    });
  }
  effect(() => {
    seen.push(`last ${a.value}`);
  });
  seen.length = 0;
  assert.throws(() => {
    a.value = 2;
  }, (error) => error === errors[0]);
  assert.deepEqual(seen, ["0 2", "1 2", "last 2"]);
  assert.equal(a.value, 2);
  a.value = 3;
  assert.deepEqual(seen.slice(3), ["0 3", "1 3", "last 3"]);
  let runs = 0;
  assert.throws(
    () =>
      effect(() => {
        runs += a.value;
        throw errors[1];
      }),
    (error) => error === errors[1],
  );
  a.value = 4;
  assert.equal(runs, 3);
});

test("stopping", () => {
  const a = signal(1);
  const seen: string[] = [];
  let stopLater = (): void => {};
  effect(() => {
    if (a.value === 2) stopLater();
  });
  stopLater = effect(() => {
    seen.push(`later ${a.value}`);
    return () => seen.push("cleaned") as unknown as void;
  });
  a.value = 2;
  assert.deepEqual(seen, ["later 1", "cleaned"]);
  let stopSelf = (): void => {};
  let runs = 0;
  stopSelf = effect(() => {
    runs += 1;
    if (a.value < 3) return;
    stopSelf();
    return () => seen.push("self") as unknown as void;
  });
  a.value = 3;
  a.value = 4;
  assert.deepEqual([runs, seen.at(-1)], [2, "self"]);
});

test("an effect inside an effect does not take its reads", () => {
  const a = signal(1);
  const b = signal(1);
  let outer = 0;
  let inner = 0;
  effect(() => {
    outer += 1;
    untracked(() => a.value);
    if (outer === 1) {
      effect(() => {
        inner += b.value;
      });
    }
    a.value;
  });
  b.value = 2;
  assert.deepEqual([outer, inner], [1, 3]);
  a.value = 2;
  assert.equal(outer, 2);
});

test("a net of many layers", () => {
  const started = performance.now();
  const a = signal(1);
  let layer: { readonly value: number }[] = [computed(() => a.value), computed(() => a.value)];
  for (let n = 0; n < 60; n += 1) {
    const [left, right] = layer;
    layer = [computed(() => (left.value + right.value) / 2), computed(() => Math.max(left.value, right.value))];
  }
  const { seen } = watch(() => layer[0].value + layer[1].value);
  a.value = 2;
  assert.deepEqual(seen, [2, 4]);
  assert.ok(performance.now() - started < 3_000);
});
