import assert from 'node:assert/strict';
import { test } from 'node:test';
import { speechQueue } from '../src/speech-queue.ts';

// A voice whose commands each finish when the test says, in any order.
function voice() {
  const said: string[] = [];
  const pending: (() => void)[] = [];
  const send = (what: string) => () =>
    new Promise<void>((done) => {
      pending.push(() => {
        said.push(what);
        done();
      });
    });
  return { said, pending, send };
}

const settle = () => new Promise((done) => setImmediate(done));
const never = (err: unknown) => assert.fail(String(err));

test('runs sent together reach the voice in the order asked', async () => {
  const v = voice();
  const queue = speechQueue(async () => {});
  queue.say(v.send('English, interrupting'), never);
  queue.say(v.send('Persian, queued'), never);
  await settle();
  // Only the first has been sent: the second waits for it.
  assert.equal(v.pending.length, 1);
  v.pending.shift()!();
  await settle();
  assert.equal(v.pending.length, 1);
  v.pending.shift()!();
  await settle();
  assert.deepEqual(v.said, ['English, interrupting', 'Persian, queued']);
});

test('a failed run is reported and the next one is still said', async () => {
  const said: string[] = [];
  const failures: unknown[] = [];
  const queue = speechQueue(async () => {});
  queue.say(() => Promise.reject(new Error('no voice for fa')), (err) => failures.push(err));
  queue.say(async () => { said.push('next'); }, never);
  await settle();
  assert.equal(failures.length, 1);
  assert.deepEqual(said, ['next']);
});

test('Stop drops what waits and silences what was already on its way', async () => {
  const v = voice();
  const events: string[] = [];
  const queue = speechQueue(async () => { events.push('stop'); });
  queue.say(v.send('first'), never);
  queue.say(v.send('second'), never);
  await settle();
  queue.stop();
  assert.deepEqual(events, ['stop']);
  // The first was already sent; once it arrives the voice is stopped again.
  v.pending.shift()!();
  await settle();
  assert.deepEqual(v.said, ['first']);
  assert.deepEqual(events, ['stop', 'stop']);
  assert.equal(v.pending.length, 0, 'the second is never sent');
  // What is asked after Stop is said.
  queue.say(v.send('after'), never);
  await settle();
  v.pending.shift()!();
  await settle();
  assert.deepEqual(v.said, ['first', 'after']);
});

test('a delayed stop cannot cut off the new message', async () => {
  const v = voice();
  const queue = speechQueue(v.send('stop'));
  queue.stop();
  queue.say(v.send('selected'), never);
  await settle();
  assert.equal(v.pending.length, 2);
  v.pending.pop()!();
  await settle();
  assert.equal(v.pending.length, 1, 'the earlier stop is still pending');
  v.pending.shift()!();
  await settle();
  v.pending.shift()!();
  await queue.sent();
  assert.deepEqual(v.said, ['stop', 'stop', 'selected']);
});
