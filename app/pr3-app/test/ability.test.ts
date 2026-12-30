import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { test } from 'node:test';
import {
  type AbilityView, abilityChoices, abilityOptions, abilityProgress, abilityState, abilityUse, fileSize, permissionText, recordWords, unchecked,
} from '../src/ability.ts';

const card = (change: Partial<AbilityView> = {}): AbilityView => ({
  id: 'sums', name: 'Sums', about: 'Works sums out.', installed: null, offered: 1, size: 4200,
  permissions: ['workspace.read'], added: [], device: 'any', memory_gb: 0, deep: false, usable: false,
  problem: null, damaged: false, downloading: false, waiting: false, bytes: 0, error: null, ...change,
});
const labels = (change: Partial<AbilityView>) => abilityChoices(card(change)).map(c => c.label);
const here = { installed: 1, offered: null, usable: true };

test('every permission the core knows is said in words', () => {
  const core = readFileSync(new URL('../../../crate/pr3-core/src/ability.rs', import.meta.url), 'utf8');
  const names = /NAMES: \[&'static str; \d+\] = \[([^\]]+)\]/.exec(core)?.[1]?.match(/[a-z.]+/g);
  assert.ok(names && names.length >= 3, 'the names in the core');
  for (const name of names) assert.notEqual(permissionText(name), name, `${name} has no words`);
  assert.equal(permissionText('mail.send'), 'mail.send', 'an unknown one is shown, not hidden');
});

test('a card says what there is, what it takes and what it needs', () => {
  assert.equal(abilityState(card()), '4 KB download');
  assert.equal(abilityState(card(here)), 'Version 1 on this device');
  assert.equal(
    abilityState(card({ installed: 1, offered: 2, device: 'desktop', memory_gb: 48, deep: true })),
    'Version 1 on this device · Version 2 available · 4 KB download · Computers only · Needs 48 GB of memory · Needs a model with deep work',
  );
  assert.match(abilityState(card({ installed: 1, offered: 1 })), /Corrected files available/);
  assert.equal(fileSize(3), '1 KB');
  assert.equal(fileSize(4_200_000), '4.2 MB');
  assert.equal(abilityProgress(card({ bytes: 2100 })), 'Downloading · 2 KB of 4 KB');
  assert.match(abilityProgress(card({ bytes: 0, waiting: true })), /^Waiting for Wi-Fi/);
});

test('its buttons fit what can be done now', () => {
  assert.deepEqual(labels({}), ['Download']);
  assert.deepEqual(labels({ bytes: 2100 }), ['Resume', 'Discard download']);
  assert.deepEqual(labels({ bytes: 2100, error: 'closed early' }), ['Try again', 'Discard download']);
  assert.deepEqual(labels({ downloading: true, bytes: 2100 }), ['Stop']);
  assert.deepEqual(labels(here), ['Remove']);
  assert.deepEqual(labels({ installed: 1, offered: 2 }), ['Update', 'Remove']);
  // A new permission is agreed to on the button that takes it.
  assert.deepEqual(labels({ installed: 1, offered: 2, added: ['program.run'] }), ['Allow and update', 'Remove']);
  assert.deepEqual(labels({ problem: 'It runs only on a computer.' }), []);
  assert.deepEqual(labels({ problem: 'Its files are damaged. Download it again.', damaged: true }), ['Download', 'Remove']);
  assert.deepEqual(labels({ installed: 1, offered: null, problem: 'This version of PR3 does not offer it any more.' }), ['Remove']);
});

test('the composer offers what works now', () => {
  const list = [card(here), card({ ...here, id: 'code', name: 'Code', deep: true }), card({ id: 'later' })];
  assert.deepEqual(abilityOptions(list, true).map(o => [o.id, o.disabled]), [['sums', false], ['code', false]]);
  const [, code] = abilityOptions(list, false);
  assert.ok(code?.disabled && code.text.includes('needs a model with deep work'));
});

test('a use is named from the record', () => {
  assert.equal(abilityUse('{"ability":"sums","name":"Sums","version":3}'), 'Used Sums, version 3.');
  for (const broken of ['', '{}', 'null', '{"name":1}']) assert.equal(abilityUse(broken), 'Used an ability.');
});

test('work that did not pass its check stands out', () => {
  // The lines ability_turn.rs writes.
  const host = readFileSync(new URL('../src-tauri/src/host/ability_turn.rs', import.meta.url), 'utf8');
  for (const words of ['"Checked: {check} passed"', '"Checked: {check} failed"', '"Not checked: ']) assert.ok(host.includes(words), words);
  for (const bad of ['Not checked: run_tests did not run', 'Checked: run_tests failed', '1 memory note saved · Checked: run_tests failed']) assert.ok(unchecked(bad), bad);
  assert.equal(recordWords('Not checked: something changed after run_check last ran'), 'Not checked: something changed after the project’s check last ran');
  for (const good of ['Checked: run_tests passed', 'Nothing was changed, so nothing was checked', '1 memory save failed']) assert.ok(!unchecked(good), good);
});
