import assert from 'node:assert/strict';
import { readdirSync, readFileSync } from 'node:fs';
import { test } from 'node:test';

// The webview may call only the commands src-tauri/permission/ui.toml lists. A command
// the UI calls but the list leaves out fails only when someone presses its button, so
// the list is checked here against what src/ names and what the app registers.
const read = (path: string): string => readFileSync(new URL(path, import.meta.url), 'utf8');
const group = (match: RegExpMatchArray | null): string => match?.[1] ?? '';

function registered(): Set<string> {
  // A command only some systems have carries a #[cfg(…)].
  const source = read('../src-tauri/src/lib.rs').replace(/#\[cfg\([^\]]*\)\]/g, '');
  const handler = group(/generate_handler!\[([^\]]*)\]/.exec(source));
  assert.ok(handler, 'lib.rs registers its commands with generate_handler!');
  const names = handler.replace(/\w+::/g, '').replace(/[{}]/g, ',').split(',').map(n => n.trim());
  return new Set(names.filter(n => n !== ''));
}

function allowed(): string[] {
  const list = group(/commands\.allow = \[([^\]]*)\]/.exec(read('../src-tauri/permission/ui.toml')));
  assert.ok(list, 'ui.toml lists the commands it allows');
  return [...list.matchAll(/"([a-z_]+)"/g)].map(group);
}

test('the webview may call exactly the registered commands the UI names', () => {
  const commands = registered();
  const sources = readdirSync(new URL('../src/', import.meta.url)).filter(f => f.endsWith('.ts')).map(f => read(`../src/${f}`)).join('\n');
  const named = new Set(
    [...sources.matchAll(/["']([a-z]+(?:_[a-z]+)*)["']/g)].map(group).filter(n => commands.has(n)),
  );
  const allow = allowed();
  assert.ok(named.size > 40, `found only ${named.size} commands in src/`);
  assert.deepEqual(allow.filter(n => !commands.has(n)), [], 'allowed but not registered');
  assert.deepEqual([...named].filter(n => !allow.includes(n)), [], 'called by the UI but not allowed');
  // Read-only, and how the native workflow checks see the document library.
  const forChecks = ['list_documents'];
  assert.deepEqual(allow.filter(n => !named.has(n) && !forChecks.includes(n)), [], 'allowed but never called by the UI');
  assert.ok(!allow.includes('answer_approval'), 'no card answers an approval any more');
});
