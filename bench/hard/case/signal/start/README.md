# Signal

Values that know who uses them, for an interface that updates itself.

```ts
const price = signal(10);
const total = computed(() => price.value * 2);
const stop = effect(() => console.log(total.value)); // prints 20
price.value = 12;                                    // prints 24
stop();
```

- `signal(first)` has a `value` that can be read and set.
- `computed(work)` has a `value` that can only be read: what `work` returns.
- `effect(run)` calls `run` at once, and again whenever something it used has changed. It returns a
  function that stops it.
- `batch(work)` calls `work` and returns what it returns.
- `untracked(work)` does the same, and what `work` reads is not counted as used.

## Rules

1. What an effect or a computed value **uses** is what it read during its latest run, and nothing
   from earlier runs. Reading a computed value uses that value, not what is behind it.
2. Two values are the same if `Object.is` says so. Setting a signal to the same value does nothing.
3. A computed value works only when it is read, and only if it never did or something it used has
   another value than at its latest run. If its result is the same as before, whoever uses it has no
   reason to run again.
4. An effect runs again only if something it used has another value than at its latest run. However
   many of these have changed, one change runs it once, and it never sees an old value beside a new
   one.
5. Effects that must run do so before the change returns. Of those that must, the one created first
   always runs next.
6. In a `batch`, effects wait for the end of the outermost batch. If everything they used then has
   its old value again, they do not run. Computed values read inside the batch are up to date. If
   `work` throws, the waiting effects run all the same, and then the error goes on.
7. `run` may return a function. It is called before the next run and when the effect is stopped,
   once each time, and at once if the effect was stopped during the run that returned it. What it
   reads is not used.
8. A signal set inside an effect takes effect at once, but other effects, and the same one again if
   it used it, wait until the running one is done. If an effect has run 100 times for one change and
   must run again, an `Error` is thrown and no effect runs again for this change.
9. Setting a signal while a computed value works throws an `Error`. So does a computed value that
   needs itself. In both cases the value itself is not harmed: it can be read again later.
10. If the work of a computed value throws, reading it throws that error, each time and without
    working again, until something it used has changed.
11. If an effect throws, the other effects still run. Then the first error is thrown where the
    change was made. The effect stays, and runs again when something it used up to then changes. If
    its very first run throws, `effect` throws the error and the effect is stopped.
12. A stopped effect never runs again, also if it was stopped while it was waiting or running.
    Stopping twice does nothing.

A net of 60 layers of two computed values, in which each uses both values of the layer below, is read
without delay.
