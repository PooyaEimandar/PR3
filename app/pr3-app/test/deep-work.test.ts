import assert from 'node:assert/strict';
import { test } from 'node:test';
import { clock, deepLine, stepAnnouncer, type DeepStep } from '../src/deep-work.ts';

test('the line says the step, what it does, how far and how long', () => {
  assert.equal(deepLine(null, 0), 'Deep work · 0:00');
  assert.equal(
    deepLine({ step: 1, phase: 'reading', tokens: 512, of: 14184 }, 1_900),
    'Step 1 · Reading · 512 of 14,184 tokens · 0:01',
  );
  assert.equal(
    deepLine({ step: 3, phase: 'thinking', tokens: 1240, of: 8192 }, 72_000),
    'Step 3 · Thinking · 1,240 tokens · 1:12',
  );
  assert.equal(
    deepLine({ step: 12, phase: 'writing', tokens: 96 }, 3_723_000),
    'Step 12 · Writing · 96 tokens · 1:02:03',
  );
  assert.equal(clock(-5), '0:00');
});

test('a screen reader hears each step once', () => {
  const heard: string[] = [];
  const hear = stepAnnouncer(text => heard.push(text));
  const at = (step: number, tokens: number): DeepStep => ({ step, phase: 'thinking', tokens });
  hear(at(1, 16)); hear(at(1, 32)); hear(at(2, 16)); hear(at(2, 48));
  assert.deepEqual(heard, ['Deep work, step 1', 'Deep work, step 2']);
});
