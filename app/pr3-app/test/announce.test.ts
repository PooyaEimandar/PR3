import assert from 'node:assert/strict';
import { test } from 'node:test';
import { announcer } from '../src/announce.ts';

function frames() {
  const queued: (() => void)[] = [];
  return {
    next: (run: () => void) => queued.push(run),
    run: () => { for (const run of queued.splice(0)) run(); },
  };
}

test('lines said in one frame are all heard, in order', () => {
  const region = { textContent: 'earlier' as string | null };
  const frame = frames();
  const announce = announcer(region, frame.next);
  announce('The pool locker is 58.');
  announce('Start a separate thread for this question?');
  assert.equal(region.textContent, '');
  frame.run();
  assert.equal(region.textContent, 'The pool locker is 58.\nStart a separate thread for this question?');
});

test('a later frame replaces what was heard, and the same words are said again', () => {
  const region = { textContent: '' as string | null };
  const frame = frames();
  const announce = announcer(region, frame.next);
  announce('Saved.');
  frame.run();
  announce('Saved.');
  assert.equal(region.textContent, '', 'emptied first, so the repeat is a change');
  frame.run();
  assert.equal(region.textContent, 'Saved.');
  announce('');
  frame.run();
  assert.equal(region.textContent, 'Saved.', 'nothing to say leaves the region alone');
});
