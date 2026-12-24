import assert from 'node:assert/strict';
import { test } from 'node:test';
import { changeCallOutput, sentencesFrom, voiceNote } from '../src/call.ts';

test('a sentence is said once it is whole, and a mark at the end waits', () => {
  assert.deepEqual(sentencesFrom('It is 5 pm. The shop', 0), { sentences: ['It is 5 pm.'], next: 11 });
  assert.deepEqual(sentencesFrom('The price is 3.', 0).sentences, []);
  assert.deepEqual(sentencesFrom('The price is 3.5 euros. ', 0).sentences, ['The price is 3.5 euros.']);
  assert.deepEqual(sentencesFrom('He said "yes." Then', 0).sentences, ['He said "yes."']);
  assert.deepEqual(sentencesFrom('- milk\n- bread\n', 0).sentences, ['- milk', '- bread']);
  assert.deepEqual(sentencesFrom('ساعت پنج است. فردا؟ بله', 0).sentences, ['ساعت پنج است.', 'فردا؟']);
  assert.deepEqual(sentencesFrom('الساعة الخامسة. ', 0).sentences, ['الساعة الخامسة.']);
});

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>(complete => { resolve = complete; });
  return { resolve, promise };
}

function recorder() {
  const events: string[] = [];
  const mic = {
    start: async () => { events.push('start'); },
    stop: async () => { events.push('stop'); return '  final answer  '; },
    cancel: async () => { events.push('cancel'); },
  };
  return { mic, events };
}

test('release returns only the final recognition result and never reopens the mic', async () => {
  const { mic, events } = recorder();
  const note = voiceNote(mic);
  assert.equal(await note.end(true), 'final answer');
  assert.deepEqual(events, ['start', 'stop']);
});

test('pointer release and lost capture cannot send the same recording twice', async () => {
  const { mic, events } = recorder();
  const note = voiceNote(mic);
  assert.deepEqual(await Promise.all([note.end(true), note.end(true)]), ['final answer', '']);
  assert.deepEqual(events, ['start', 'stop']);
});

test('a release while requesting permission waits for startup before stopping', async () => {
  const { mic, events } = recorder();
  const gate = deferred<void>();
  const note = voiceNote({ ...mic, start: async () => { await gate.promise; await mic.start(); } });
  const result = note.end(true);
  assert.deepEqual(events, []);
  gate.resolve();
  assert.equal(await result, 'final answer');
  assert.deepEqual(events, ['start', 'stop']);
});

test('cancel while opening discards without requesting transcription', async () => {
  const { mic, events } = recorder();
  const note = voiceNote(mic);
  assert.equal(await note.end(false), '');
  assert.deepEqual(events, ['start', 'cancel']);
});

test('blur or Escape while the recognizer finishes discards its result', async () => {
  const { mic } = recorder();
  const gate = deferred<string>();
  const note = voiceNote({ ...mic, stop: () => gate.promise });
  const result = note.end(true);
  await note.ready;
  note.discard();
  gate.resolve('do not send');
  assert.equal(await result, '');
});

test('silence sends nothing', async () => {
  const { mic } = recorder();
  assert.equal(await voiceNote({ ...mic, stop: async () => '   ' }).end(true), '');
});

test('failed recognition cleans up and a new hold works', async () => {
  const { mic, events } = recorder();
  await assert.rejects(voiceNote({ ...mic, stop: async () => { throw new Error('offline'); } }).end(true), /offline/);
  assert.equal(await voiceNote(mic).end(true), 'final answer');
  assert.deepEqual(events, ['start', 'cancel', 'start', 'stop']);
});

test('permission rejection does not stop some other session', async () => {
  const { mic, events } = recorder();
  const note = voiceNote({ ...mic, start: async () => { throw new Error('permission'); } });
  await assert.rejects(note.end(true), /permission/);
  assert.deepEqual(events, []);
});

test('phone audio routes before it unmutes and never needs to cycle through speaker', async () => {
  const steps: string[] = [];
  const phone = {
    route: async (speaker: boolean) => { steps.push(speaker ? 'speaker' : 'phone'); return true; },
    mute: async (muted: boolean) => { steps.push(muted ? 'mute' : 'resume'); },
  };
  await changeCallOutput('phone', 'mute', phone);
  await changeCallOutput('mute', 'phone', phone);
  await changeCallOutput('phone', 'speaker', phone);
  await changeCallOutput('speaker', 'phone', phone);
  await changeCallOutput('phone', 'phone', phone);
  assert.deepEqual(steps, ['mute', 'phone', 'resume', 'speaker', 'phone']);
});

test('a refused or failed route keeps playback muted', async () => {
  let resumed = false;
  const mute = async () => { resumed = true; };
  await assert.rejects(changeCallOutput('mute', 'phone', { route: async () => false, mute }), /switch call audio/);
  await assert.rejects(changeCallOutput('mute', 'speaker', {
    route: async () => { throw new Error('Disconnected'); }, mute,
  }), /Disconnected/);
  assert.equal(resumed, false);
});

test('desktop playback mute works without a route switch', async () => {
  const steps: boolean[] = [];
  const desktop = { route: null, mute: async (muted: boolean) => { steps.push(muted); } };
  await changeCallOutput('speaker', 'mute', desktop);
  await changeCallOutput('mute', 'speaker', desktop);
  assert.deepEqual(steps, [true, false]);
});
