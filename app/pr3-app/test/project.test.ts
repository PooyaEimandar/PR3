import assert from 'node:assert/strict';
import { test } from 'node:test';
import { type Change, changeSize, diffRows, type ProjectView, projectState, projectStep, testWarning, visible } from '../src/project.ts';

const view = (over: Partial<ProjectView>): ProjectView => ({ id: 'a-1', name: 'shop', path: '/shop', changed: 0, can_undo: false, left_out: [], ...over });
const change = (over: Partial<Change>): Change => ({ path: 'a.py', kind: 'changed', added: 1, removed: 2, test: false, hunks: [], cut: false, ...over });

test('the card says whether the folder has the changes', () => {
  assert.match(projectState(view({ changed: 1 })), /^1 file changed in PR3’s copy\. Your folder is as it was/);
  // Changes made after an apply wait again, whatever can still be undone.
  assert.match(projectState(view({ changed: 2, can_undo: true })), /^2 files changed .* until you apply/);
  assert.equal(projectState(view({ can_undo: true })), 'PR3’s changes are in your folder.');
});

test('a changed test is named, a new one is not', () => {
  assert.equal(testWarning([change({}), change({ path: 'test_b.py', kind: 'added' })]), null);
  assert.match(testWarning([change({ path: 'test_a.py', test: true })]) ?? '', /existing tests: test_a\.py\./);
});

test('a file that is not text has no line counts', () => {
  assert.equal(changeSize(change({})), '+1 −2');
  assert.equal(changeSize(change({ hunks: null })), '');
});

test('each line of a difference has the number it has in its own version', () => {
  const rows = diffRows({ old: 5, new: 7, lines: [
    { mark: 'same', text: 'a' }, { mark: 'removed', text: 'b' }, { mark: 'added', text: 'c' }, { mark: 'added', text: 'd' }, { mark: 'same', text: 'e' },
  ] });
  assert.deepEqual(rows.map((r) => r.number), [7, 6, 8, 9, 10]);
});

test('a mark that hides or turns text around is shown, and Persian stays as it is', () => {
  assert.equal(visible('if admin\u202e {\u2066'), 'if admin⟨U+202E⟩ {⟨U+2066⟩');
  assert.equal(visible('a\r'), 'a⟨U+000D⟩');
  assert.equal(visible('x\u{e0041}'), 'x⟨U+E0041⟩');
  assert.equal(visible('\tمی\u200cخواهم 👩\u200d💻'), '\tمی\u200cخواهم 👩\u200d💻');
  assert.equal(diffRows({ old: 1, new: 1, lines: [{ mark: 'added', text: '\u200b' }] })[0]?.text, '⟨U+200B⟩');
});

test('the steps of a project are told in words, and a failed one never as done', () => {
  const step = (name: string, args: string, success = true) => projectStep({ name, arguments: args, success });
  assert.equal(step('read_file', '{"path":"src/a.rs"}'), 'Read src/a.rs');
  assert.equal(step('write_file', '{"path":"a.rs"}', false), 'Could not write a.rs');
  assert.equal(step('run_check', '{}', false), 'Ran the project’s check: it did not pass');
  assert.equal(step('search_files', '{"text":"tax"}'), 'Searched the project for “tax”');
  assert.equal(step('read_file', 'broken'), 'Read a file');
  assert.equal(step('read_file', 'null'), 'Read a file');
  assert.equal(step('recall', '{}'), null);
  assert.equal(step('toString', '{}'), null);
});
