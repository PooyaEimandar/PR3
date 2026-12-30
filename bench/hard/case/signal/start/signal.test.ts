import assert from "node:assert/strict";
import { test } from "node:test";
import { batch, computed, effect, signal } from "./signal.ts";

test("an effect runs again after a change", () => {
  const price = signal(10);
  const total = computed(() => price.value * 2);
  const seen: number[] = [];
  const stop = effect(() => {
    seen.push(total.value);
  });
  price.value = 12;
  stop();
  price.value = 13;
  assert.deepEqual(seen, [20, 24]);
});

test("a computed value waits until it is read", () => {
  let worked = 0;
  const a = signal(1);
  const b = computed(() => {
    worked += 1;
    return a.value + 1;
  });
  assert.equal(worked, 0);
  assert.equal(b.value + b.value, 4);
  assert.equal(worked, 1);
});

test("one change runs an effect once", () => {
  const a = signal(1);
  const twice = computed(() => a.value * 2);
  const seen: number[] = [];
  effect(() => {
    seen.push(a.value + twice.value);
  });
  a.value = 2;
  assert.deepEqual(seen, [3, 6]);
});

test("a batch is one change", () => {
  const a = signal(1);
  const b = signal(1);
  const seen: number[] = [];
  effect(() => {
    seen.push(a.value + b.value);
  });
  batch(() => {
    a.value = 2;
    b.value = 2;
  });
  assert.deepEqual(seen, [2, 4]);
});
