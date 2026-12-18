// Native WKWebView/WebKitGTK/WebView2 -> production Tauri IPC -> Host -> SQLite.
// Model/native-device adapters are fixtures; there is no command mocking here.
import assert from 'node:assert/strict';
import { afterEach, beforeEach, test } from 'node:test';
import { spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:net';
import { mkdtemp, writeFile, readFile, mkdir, open, rm, type FileHandle } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import { remote } from 'webdriverio';

const binary = resolve('../../target/debug/pr3-e2e');
const artifacts = resolve('test-results');
let dir: string;
let child: ChildProcess | undefined;
let driver: Awaited<ReturnType<typeof remote>> | undefined;
let logFile: FileHandle | undefined;
function browser(): Awaited<ReturnType<typeof remote>> {
  assert.ok(driver, 'The native WebDriver session must be running');
  return driver;
}
interface TaskCard { id: number; page: 'todo' | 'doing' | 'done' }
interface TaskView extends TaskCard {
  retryable: boolean;
  running: boolean;
  finished: boolean;
  waiting: boolean;
  save_error: string | null;
}
interface ReadResults {
  platform_info: { model: string; theme: string | null };
  current_task: TaskView | null;
  list_tasks: TaskCard[];
  list_memories: unknown[];
  list_documents: unknown[];
  research_settings: { provider: 'tavily' | 'brave'; configured: boolean; web_enabled: boolean };
}
let scenario = 0;
const pause = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

async function launch() {
  const socket = createServer();
  socket.listen(0, '127.0.0.1');
  await once(socket, 'listening');
  const address = socket.address();
  assert.ok(address && typeof address !== 'string', 'Expected a TCP listener');
  const port = address.port;
  await new Promise<void>((resolve, reject) => socket.close(error => error ? reject(error) : resolve()));
  logFile = await open(resolve(artifacts, `${scenario}-app.log`), 'a');
  child = spawn(binary, [], {
    env: { ...process.env, PR3_E2E_DIR: dir, TAURI_WEBDRIVER_PORT: String(port) },
    stdio: ['ignore', logFile.fd, logFile.fd],
  });
  let ready = false;
  for (let n = 0; n < 200; n++) {
    if (child.exitCode !== null) throw new Error(`E2E app exited: ${child.exitCode}; see ${artifacts}`);
    try { ready = (await fetch(`http://127.0.0.1:${port}/status`)).ok; } catch {}
    if (ready) break;
    await pause(100);
  }
  assert.ok(ready, 'native WebDriver did not start');
  driver = await remote({ hostname: '127.0.0.1', port, capabilities: { browserName: 'tauri' }, logLevel: 'error', connectionRetryCount: 0 });
  await browser().setTimeout({ implicit: 0, script: 10000 });
  await browser().$('#text').waitForDisplayed({ timeout: 15000 });
  assert.match((await invoke('platform_info')).model, /E2E scripted model/);
}

async function stop() {
  if (driver) { await browser().deleteSession().catch(() => {}); driver = undefined; }
  if (child && child.exitCode === null) {
    const exited = once(child, 'exit');
    child.kill('SIGKILL'); // A real process loss, not just a webview reload.
    await exited;
  }
  child = undefined;
  await logFile?.close(); logFile = undefined;
}

beforeEach(async () => {
  // node:test runs no afterEach for a test that skips itself, and the app it left
  // running would keep the suite from ever exiting.
  await stop();
  scenario++;
  await mkdir(artifacts, { recursive: true });
  dir = await mkdtemp(resolve(tmpdir(), 'pr3-native-e2e-'));
  await writeFile(resolve(dir, '.pr3-e2e'), 'isolated workflow fixture\n');
  await launch();
});

afterEach(async context => {
  const failed = 'error' in context && Boolean(context.error);
  if (failed && driver) {
    await browser().saveScreenshot(resolve(artifacts, `${scenario}-failure.png`)).catch(() => {});
    await writeFile(resolve(artifacts, `${scenario}-page.html`), await browser().getPageSource()).catch(() => {});
    const layout = await browser().execute(() => ({
      visibility: document.visibilityState,
      settings: getComputedStyle(document.querySelector('#settings') ?? document.documentElement).transform,
      animations: document.getAnimations().map(a => ({
        name: a instanceof CSSAnimation ? a.animationName : undefined, state: a.playState, time: a.currentTime,
      })),
    })).catch(() => null);
    await writeFile(resolve(artifacts, `${scenario}-layout.json`), JSON.stringify(layout, null, 2)).catch(() => {});
  }
  await stop();
  if (!failed) await rm(dir, { recursive: true, force: true });
  else console.error(`Failed test data retained at ${dir}`);
});

// Read-only assertions through the same IPC used by the UI. All workflow actions
// below (including approval, retry and deletion) are clicks or typed messages;
// file and native select inputs use DOM events with the production handlers.
async function invoke<K extends keyof ReadResults>(command: K): Promise<ReadResults[K]> {
  const result: unknown = await browser().execute(async (name: string) => {
    return window.__TAURI__.core.invoke<unknown>(name);
  }, String(command));
  return result as ReadResults[K];
}
async function currentTask(): Promise<TaskView> {
  const task = await invoke('current_task');
  assert.ok(task, 'Expected an active task');
  return task;
}
async function click(selector: string) {
  const split = selector.indexOf(' button=');
  const element = split < 0 ? await browser().$(selector)
    : await (await browser().$(selector.slice(0, split))).$(selector.slice(split + 1));
  await element.waitForClickable({ timeout: 10000 });
  await element.click();
  await settingsAnimationDone();
}
// As a keyboard user activates a button: it has the focus when it is clicked. A
// WebDriver click focuses it only after its handler has run.
async function press(selector: string, text: string) {
  await browser().waitUntil(() => browser().execute((selector, text) => {
    const button = Array.from(document.querySelectorAll<HTMLButtonElement>(selector)).find(b => b.textContent === text);
    if (!button || button.disabled) return false;
    button.focus();
    button.click();
    return true;
  }, selector, text), { timeout: 10000, timeoutMsg: `Expected an enabled ${selector} button "${text}"` });
  await settingsAnimationDone();
}
async function focusIs(selector: string, text = '') {
  await browser().waitUntil(() => browser().execute((selector, text) => {
    const focused = document.activeElement;
    return focused !== null && focused.matches(selector) && (focused.textContent ?? '').includes(text);
  }, selector, text), { timeout: 10000, timeoutMsg: `Expected the focus on ${selector} ${text}` });
}
// The live region is visually hidden, so WebDriver reads none of its text.
async function announced(value: string) {
  await browser().waitUntil(async () => (await browser().execute(() => document.querySelector('#announcer')?.textContent ?? '')).includes(value), { timeout: 10000, timeoutMsg: `Expected a screen reader to hear ${value}` });
}
async function textIncludes(selector: string, value: string, timeout = 10000) {
  await browser().waitUntil(async () => (await browser().$(selector).getText()).includes(value), { timeout, timeoutMsg: `Expected ${selector} to include ${value}` });
}
async function idle() {
  await browser().waitUntil(async () => (await browser().$('#composer button[type=submit]').isEnabled()), { timeout: 15000, timeoutMsg: 'Composer did not return to idle' });
}
async function fixtureReached(name: string) {
  await browser().waitUntil(async () => {
    try { await readFile(resolve(dir, name)); return true; }
    catch (e) { if (e instanceof Error && 'code' in e && e.code === 'ENOENT') return false; throw e; }
  }, { timeout: 5000, timeoutMsg: `Fixture did not reach ${name}` });
}
async function send(text: string, wait = true) {
  await browser().$('#text').setValue(text);
  await click('#composer button[type=submit]');
  if (wait) await idle();
}
async function settings(tab: string) {
  if (!(await browser().$('#settings').isDisplayed())) await click('#settings-button');
  if (await browser().$(`#${tab}`).isDisplayed()) return;
  if (await browser().$('#settings-back').isDisplayed()) await click('#settings-back');
  await click(`[data-tab="${tab}"]`);
}

async function sources() {
  if (!(await browser().$('#research-online').isDisplayed())) await click('#message-sources > summary');
}

async function settingsAnimationDone() {
  await browser().execute(async () => {
    const settings = document.querySelector('#settings');
    if (!settings) throw new Error('Settings panel is missing');
    const animations = settings.getAnimations();
    // WKWebView freezes CSS animations at time zero when its native window is
    // occluded. Finish only this visual transition so UI clicks remain testable
    // on unattended runners; commands, events and workflow state stay real.
    if (document.hidden) for (const animation of animations) animation.finish();
    await Promise.all(animations.map(animation => animation.finished.catch(() => {})));
  });
}


test('encrypted storage locks on key loss and recovers without resetting memories', { timeout: 90000 }, async context => {
  await settings('memory');
  await browser().$('[aria-label="New memory"]').setValue('private encrypted memory 8392');
  await click('#memory button=Add');
  await textIncludes('#memory', 'private encrypted memory 8392');
  await stop();
  await writeFile(resolve(dir, '.encrypted-storage'), 'synthetic encryption fixture\n');
  await launch();
  await settings('storage');
  await textIncludes('#storage', 'encrypted on this device');
  await settingsAnimationDone();
  await browser().saveScreenshot(resolve(artifacts, 'storage-encrypted.png'));
  await click('#storage button=Show recovery code');
  if (await browser().execute(() => document.hidden)) {
    const showCode = await (await browser().$('#storage')).$('button=Show recovery code');
    await browser().waitUntil(async () => showCode.isEnabled());
    assert.equal(await browser().$('#recovery-code').getValue(), '');
    assert.equal(await browser().$('#recovery-code-dialog').isDisplayed(), false);
    context.skip('Recovery code correctly withheld: this workflow needs a visible, unlocked desktop session');
    return;
  }
  await browser().$('#recovery-code-dialog').waitForDisplayed();
  const code = await browser().$('#recovery-code').getValue();
  assert.match(code, /^PR3(?:-[0-9a-f]{4}){16}$/);
  await click('#recovery-code-dialog button=Done');
  await browser().waitUntil(async () => (await browser().$('#recovery-code').getValue()) === '');
  await stop();
  const before = await readFile(resolve(dir, 'memory.sqlite'));
  assert.equal(before.includes(Buffer.from('private encrypted memory 8392')), false);
  await rm(resolve(dir, 'fixture-storage.key'));
  await launch();
  await browser().$('#storage-warning').waitForDisplayed();
  assert.equal(await browser().$('#text').isEnabled(), false);
  const rejection = await browser().execute(async () => {
    try { await window.__TAURI__.core.invoke('send_message', {
      text: 'hello', utcOffsetMinutes: 0, onEvent: new window.__TAURI__.core.Channel(),
    }); return 'unexpectedly allowed'; } catch (e) { return String(e); }
  });
  assert.match(rejection, /Storage is locked/);
  await click('#storage-open');
  await textIncludes('#storage', 'Your saved data is locked');
  await settingsAnimationDone();
  await browser().saveScreenshot(resolve(artifacts, 'storage-locked.png'));
  await browser().$('#storage [aria-label="Recovery code"]').setValue('PR3-' + '0000-'.repeat(15) + '0000');
  await click('#storage button=Recover access');
  await textIncludes('#storage [role=status]', 'locked or damaged');
  assert.deepEqual(await readFile(resolve(dir, 'memory.sqlite')), before);
  await browser().$('#storage [aria-label="Recovery code"]').setValue(code);
  await click('#storage button=Recover access');
  await textIncludes('#storage [role=status]', 'Close and reopen PR3');
  await stop(); await launch();
  await idle();
  await settings('memory');
  await textIncludes('#memory', 'private encrypted memory 8392');
});
async function taskDetail() {
  await click('#tasks-button');
  const cards = await invoke('list_tasks');
  assert.equal(cards.length, 1);
  const card = cards[0];
  assert.ok(card);
  await click(`#history-list [data-task="${card.id}"]`);
}

test('Settings keeps the theme choice and History reopens the live thread', { timeout: 60000 }, async () => {
  await click('#settings-button');
  assert.equal(await browser().$('#theme-picker').isDisplayed(), false);
  assert.equal(await browser().$('[data-tab=storage]').isDisplayed(), true);
  await settings('theme');
  const stored = await browser().execute(() => localStorage.getItem('pr3.theme'));
  assert.equal(await browser().$(`#theme-picker input[value="${stored ?? 'system'}"]`).isSelected(), true);
  for (const theme of ['white', 'dark']) {
    await click(`#theme-picker input[value="${theme}"] + span`);
    assert.equal(await browser().$('html').getAttribute('data-palette'), theme);
    await browser().waitUntil(async () => (await invoke('platform_info')).theme === theme);
  }
  // Simulate losing the webview cache on process termination.
  await browser().execute(() => localStorage.removeItem('pr3.theme'));
  await settings('documents');
  await textIncludes('#documents h2', 'Files');
  await stop(); await launch(); await settings('theme');
  await browser().waitUntil(async () => browser().$('#theme-picker input[value=dark]').isSelected());
  assert.equal(await browser().$('html').getAttribute('data-palette'), 'dark');
  await click('#theme-picker input[value=system] + span');
  const systemDark = await browser().execute(() => matchMedia('(prefers-color-scheme: dark)').matches);
  assert.equal(await browser().$('html').getAttribute('data-palette'), systemDark ? 'dark' : 'white');
  await click('#settings-close');
  await send('First conversation'); const first = (await currentTask()).id;
  await click('#tasks-button'); await click('#new-thread');
  assert.equal(await browser().$('#log .msg').isExisting(), false);
  await send('Slow request', false);
  await fixtureReached('slow-request-started');
  const active = (await currentTask()).id;
  assert.notEqual(active, first);
  await browser().$('#log .matrix-rain').waitForDisplayed();
  await click('#tasks-button');
  await textIncludes('#history-list', 'Today');
  const rows = await browser().$$('#history-list .history-row');
  assert.equal(await rows[0]?.getAttribute('data-task'), String(active));
  await click(`#history-list [data-task="${active}"]`);
  await browser().$('#log .matrix-rain').waitForDisplayed();
  await click('#stop-task'); await idle();
  assert.equal(await browser().$('#log .matrix-rain').isExisting(), false);
});

test('Photos to Excel reads pixels through Tauri without creating a task or document', { timeout: 60000 }, async () => {
  const bytes = await readFile(resolve('../../crate/pr3-photos/tests/portfolio.png'));
  await browser().execute((base64: string) => {
    const field = document.querySelector<HTMLInputElement>('#attachment-picker')!;
    const data = new DataTransfer();
    const image = Uint8Array.from(atob(base64), ch => ch.charCodeAt(0));
    data.items.add(new File([image], 'portfolio.png', {type: 'image/png'}));
    field.files = data.files;
    field.dispatchEvent(new Event('change', {bubbles: true}));
  }, bytes.toString('base64'));
  await browser().$('#photo-attachments .file-chip').waitForDisplayed();
  assert.equal(await browser().$('#photos').isDisplayed(), false);
  await browser().$('#text').setValue('Convert these photos to Excel');
  await click('#composer button[type=submit]');
  const cell = browser().$('#photos [aria-label="Cell B2"]');
  await cell.waitForDisplayed({ timeout: 30000 });
  assert.equal(await cell.getValue(), '0.01234567');
  await cell.setValue('000451');
  assert.equal(await cell.getValue(), '000451');
  await textIncludes('#photos .photo-source', 'Photo 1');
  await click('#photos .photo-heading button');
  assert.equal((await invoke('list_documents')).length, 0);
  assert.equal((await invoke('list_tasks')).length, 0);
});

test('Excel questions stay in a local workbook session and out of tasks and documents', { timeout: 60000 }, async () => {
  const bytes = await readFile(resolve('../../crate/pr3-workbook/tests/trades.xlsx'));
  await browser().execute((base64: string) => {
    const field = document.querySelector<HTMLInputElement>('#attachment-picker')!;
    const data = new DataTransfer();
    data.items.add(new File([Uint8Array.from(atob(base64), ch => ch.charCodeAt(0))], 'trades.xlsx'));
    field.files = data.files;
    field.dispatchEvent(new Event('change', { bubbles: true }));
  }, bytes.toString('base64'));
  await browser().$('#workbook-attachment button').waitForDisplayed();
  assert.equal(await browser().$('#research-online').isEnabled(), false);
  await send('Total revenue by region', false);
  await textIncludes('#log .workbook-turn:last-child article', '502.7');
  await textIncludes('#log .workbook-turn:last-child article', '240.2');
  await send('What is the average?', false);
  await textIncludes('#log .workbook-turn:last-child article', '125.675');
  for (const [question, expected] of [
    ['is it correct?', 'B4, E4, I4'],
    ['where is the issue?', 'Rows 2, 5'],
    ['Set E4 to 10.25', 'Proposed changes'],
  ] as const) {
    await send(question, false);
    await textIncludes('#log .workbook-turn:last-child article', expected);
  }
  await textIncludes('#log .workbook-draft', '10.25');
  assert.equal(await browser().$('dialog#workbook').isExisting(), false);
  await click('#workbook-attachment button');
  await textIncludes('#log', '502.7');
  assert.equal(await browser().$('#log .workbook-draft').isExisting(), false);
  assert.equal(await browser().$('#research-online').isEnabled(), true);
  assert.equal((await invoke('list_tasks')).length, 0);
  assert.equal((await invoke('list_documents')).length, 0);
});

test('composer attachments and search-result removal use the selected file', { timeout: 60000 }, async () => {
  await addDocument('other.txt', 'Other application fee: 90 euros.');
  await click('#settings-close');
  await browser().execute(() => {
    const field = document.querySelector<HTMLInputElement>('#attachment-picker')!;
    const data = new DataTransfer();
    data.items.add(new File(['Permit filing fee: 23 euros.'], 'permit.txt'));
    field.files = data.files;
    field.dispatchEvent(new Event('change', {bubbles: true}));
  });
  await textIncludes('#attachments', 'permit.txt');
  assert.equal(await browser().$('#research-online').isEnabled(), false);
  await send('What is the permit filing fee?');
  await textIncludes('#log', '23 euros');
  assert.equal(await browser().$('#attachments .file-chip').isExisting(), false);
  await settings('documents');
  assert.equal(await browser().$('#file-results .document-row').isExisting(), false);
  await searchFiles('permit.txt');
  await textIncludes('#file-results', 'permit.txt');
  assert.doesNotMatch(await browser().$('#file-results').getText(), /other.txt/);
  await click('#file-results .document-row button=Remove');
  await click('#remove-item-action');
  await textIncludes('#file-results', 'No matching files.');
  assert.equal((await invoke('list_documents')).length, 1);
});

test('Stop leaves a recoverable task and only explicit Retry resumes it', { timeout: 45000 }, async () => {
  await send('Slow request', false);
  await fixtureReached('slow-request-started');
  await click('#stop-task'); await idle();
  const before = await currentTask();
  assert.equal(before.retryable, true);
  assert.equal(before.page, 'todo');
  await taskDetail();
  await click('#task-detail .body button=Retry last request');
  await idle();
  const after = await currentTask();
  assert.equal(after.id, before.id);
  assert.equal(after.retryable, false);
  await textIncludes('#log', 'Recovered after explicit retry.');
});

for (const existing of [false, true]) {
  test(`Stop before turn registration is delivered (${existing ? 'existing task' : 'new task'})`, { timeout: 45000 }, async () => {
    if (existing) await send('Start a task.');
    const previous = await invoke('current_task');
    await writeFile(resolve(dir, 'hold-turn-events'), 'delay native event delivery');
    try {
      await send('Slow request', false);
      await fixtureReached('turn-event-held');
      await click('#stop-task');
      await textIncludes('#log', 'Stop requested. Waiting for the task to start.');
      assert.equal(await browser().$('#stop-task').isEnabled(), false);
    } finally {
      await rm(resolve(dir, 'hold-turn-events'), { force: true });
    }
    await idle();
    await textIncludes('#log', 'Stopped by you');
    const stopped = await currentTask();
    assert.equal(stopped.retryable, true);
    assert.equal(stopped.running, false);
    if (existing) { assert.ok(previous); assert.equal(stopped.id, previous.id); }
    await send('Continue after stopping.');
    await textIncludes('#log', 'We can continue with: Continue after stopping.');
    assert.equal((await currentTask()).id, stopped.id);
    });
}

test('corrected memory survives restart; Forget requires confirmation and stays forgotten', { timeout: 60000 }, async () => {
  await settings('memory');
  await browser().$('[aria-label="New memory"]').setValue('I live in Oslo.');
  await press('#memory form button', 'Add');
  await textIncludes('#memory', 'I live in Oslo.');
  // Each change draws the panel anew; the focus goes back where it was.
  await focusIs('[aria-label="New memory"]');
  await click('#memory .item button=Edit');
  // A refused correction is said aloud, and the memory keeps the focus.
  await browser().$('[aria-label=Memory]').setValue('   ');
  await press('#memory .item button', 'Save');
  await announced('write something to remember');
  await focusIs('#memory .item', 'I live in Oslo.');
  await click('#memory .item button=Edit');
  await browser().$('[aria-label=Memory]').setValue('I live in Lisbon.');
  await press('#memory .item button', 'Save');
  await textIncludes('#memory', 'I live in Lisbon.');
  await focusIs('#memory .item', 'I live in Lisbon.');
  await stop(); await launch();
  await settings('memory');
  await textIncludes('#memory', 'I live in Lisbon.');
  assert.doesNotMatch(await browser().$('#memory').getText(), /I live in Oslo/);
  await click('#memory .item button=Forget');
  await click('#remove-item-dialog button[value=cancel]');
  assert.equal((await invoke('list_memories')).length, 1);
  await press('#memory .item button', 'Forget');
  assert.equal(await browser().$('#remove-item-action').getText(), 'Forget');
  assert.match(await browser().$('#remove-item-action').getAttribute('class') ?? '', /danger/);
  await press('#remove-item-dialog button', 'Forget');
  await browser().waitUntil(async () => (await invoke('list_memories')).length === 0);
  // Nothing is left in its place: the panel's heading has the focus.
  await focusIs('#memory h2');
  await stop(); await launch();
  assert.deepEqual(await invoke('list_memories'), []);
});

// File selection is a fixture; change -> FileReader -> real import IPC -> encrypted
// library is the production path. OS picker UI is covered by device testing.
async function searchFiles(query: string) {
  await settings('documents');
  await browser().$('[aria-label="Search documents"]').setValue(query);
  await click('#documents button=Search');
}
async function selectFile(name: string) {
  await searchFiles(name);
  await click(`[aria-label="Select ${name}"]`);
}

async function addDocument(name: string, contents: string | Uint8Array) {
  await settings('documents');
  await browser().execute((name, encoded) => {
    const bytes = Uint8Array.from(atob(encoded), ch => ch.charCodeAt(0));
    const selected = new DataTransfer(); selected.items.add(new File([bytes], name));
    const input = document.querySelector<HTMLInputElement>('#documents input[type=file]');
    if (!input) throw new Error('Document picker is missing');
    input.files = selected.files;
    input.dispatchEvent(new Event('change', { bubbles: true }));
  }, name, Buffer.from(contents).toString("base64"));
  await textIncludes('#documents', name);
}
test('a long reply stays in chat and keeps its response time after restart', { timeout: 60000 }, async () => {
  const footer = '#log .msg.assistant > .message-meta:last-child .response-time';
  const prompt = 'Hello. ' + 'Here is another sentence. '.repeat(48) + 'End of the long message.';
  await send(prompt);
  await textIncludes('#log .msg.assistant', 'End of the long message.');
  await browser().$(footer).waitForExist();
  const elapsed = await browser().$(footer).getText();
  assert.match(elapsed, /^Answered in \d+(?:\.\d+)? (?:ms|s)$/);
  assert.equal(await browser().$('#log .msg.user .response-time').isExisting(), false);
  assert.equal(await browser().$('dialog[open]').isExisting(), false);
  await stop(); await launch();
  await browser().$(footer).waitForExist();
  assert.equal(await browser().$(footer).getText(), elapsed);
});

test('native PDF and Word imports retain page and table citations across restart', { timeout: 90000 }, async () => {
  await addDocument('archive.pdf', await readFile(resolve('test/fixtures/documents/archive.pdf')));
  await addDocument('inventory.docx', await readFile(resolve('test/fixtures/documents/inventory.docx')));
  await stop(); await launch(); await settings('documents');
  const query = await browser().$('[aria-label="Search documents"]');
  await query.setValue('seal'); await click('#documents button=Search');
  await textIncludes('#documents .document-passage', 'page 3');
  await textIncludes('#documents .document-passage', 'drawer 83');
  await query.setValue('کهربا'); await click('#documents button=Search');
  await textIncludes('#documents .document-passage', 'inventory.docx');
  await textIncludes('#documents .document-passage', 'کهربا & amber');
});

test('documents search, verified answer, restart, source inspection and deletion', { timeout: 90000 }, async () => {
  assert.equal(await browser().$('[data-tab=email]').isExisting(), false);
  await addDocument('permit.md', 'The permit code is JN-371.');
  await browser().$('[aria-label="Search documents"]').setValue('permit code');
  await click('#documents button=Search');
  await textIncludes('#documents .document-passage', 'JN-371');
  await browser().saveScreenshot(resolve(artifacts, 'documents.png'));
  await click('#documents button=Ask PR3'); await idle();
  await textIncludes('#log', 'Research findings');
  assert.doesNotMatch(await browser().$('#log').getText(), /MADE-UP|sent everything/);
  await stop(); await launch();
  await textIncludes('#log', 'JN-371');
  const citation = await browser().$('#log .chat-source summary');
  await citation.click();
  await textIncludes('#log .msg.assistant .chat-source[open] .source-body', 'The permit code is JN-371.');
  assert.equal(await browser().$('dialog[open]').isExisting(), false);
  await citation.click();
  assert.equal(await browser().$('#log .chat-source[open]').isExisting(), false);
  await searchFiles('permit.md'); await click('#file-results .document-row button=Remove');
  await click('#remove-item-dialog button[value=cancel]');
  assert.equal((await invoke('list_documents')).length, 1);
  await click('#documents .document-row button=Remove');
  assert.equal(await browser().$('#remove-item-action').getText(), 'Remove');
  assert.match(await browser().$('#remove-item-action').getAttribute('class') ?? '', /danger/);
  await click('#remove-item-action');
  await browser().waitUntil(async () => (await invoke('list_documents')).length === 0);
  assert.deepEqual(await invoke('list_tasks'), []);
  await stop(); await launch();
  assert.deepEqual(await invoke('list_documents'), []);
  assert.doesNotMatch(await browser().$('#log').getText(), /JN-371/);
});

test('research compares sources, restores the report and removes dependent tasks', { timeout: 90000 }, async () => {
  await addDocument('alpha.md', 'Alpha price is 25.');
  await addDocument('beta.md', 'Beta price is 40.');
  await click('#settings-close');
  assert.equal(await browser().$$('#research-button').length, 0);
  assert.equal(await browser().$$('#research-dialog').length, 0);
  assert.equal(await browser().$('#research-online').isSelected(), false);
  await send('Hello');
  const originalTask = (await currentTask()).id;
  await send('Compare these documents');
  assert.equal((await currentTask()).id, originalTask);
  await textIncludes('#log', 'Research findings');
  await textIncludes('#log', 'Alpha price is 25.');
  await textIncludes('#log', 'Beta price is 40.');
  assert.doesNotMatch(await browser().$('#log').getText(), /INVENTED|sent your files/);
  assert.equal((await invoke('list_tasks')).length, 1);
  await browser().saveScreenshot(resolve(artifacts, 'research.png'));
  await send('Hello again');
  await textIncludes('#log', 'We can continue with: Hello again');
  assert.equal((await currentTask()).id, originalTask);
  await stop(); await launch();
  await send('Continue with the saved sources');
  assert.equal((await currentTask()).id, originalTask);
  await textIncludes('#log', 'Research findings');
  const citations = await browser().$('#log').$$('summary=View source 2');
  const citation = citations[citations.length - 1]!;
  await citation.click();
  await textIncludes('#log .chat-source[open] .source-body', 'Beta price is 40.');
  await citation.click();
  await settings('documents');
  await searchFiles('alpha.md'); await click('#file-results .document-row button=Remove');
  await click('#remove-item-action');
  await browser().waitUntil(async () => (await invoke('list_documents')).length === 1);
  assert.deepEqual(await invoke('list_tasks'), []);
  await stop(); await launch();
  assert.doesNotMatch(await browser().$('#log').getText(), /Alpha price|Beta price/);
});

test('the webview cannot call a command no screen uses', { timeout: 30000 }, async () => {
  const refusal: unknown = await browser().execute(async () => {
    try {
      await window.__TAURI__.core.invoke('answer_approval', { request: 'e2e', approve: true });
      return 'allowed';
    } catch (error) { return String(error); }
  });
  assert.match(String(refusal), /answer_approval not allowed/);
  assert.ok(Array.isArray(await invoke('list_tasks')), 'a command the UI uses still answers');
});

test('inline source controls reject invalid domains without opening a task', { timeout: 30000 }, async () => {
  await send('Hello');
  const task = (await currentTask()).id;
  await sources(); await click('#research-online');
  await click('#chat-sources summary');
  await browser().$('#research-websites').setValue('https://example.org');
  await send('Research prices');
  await textIncludes('#log', 'website domains');
  assert.equal((await currentTask()).id, task);
  assert.equal((await invoke('list_tasks')).length, 1);
  await sources();
  await browser().$('#research-websites').setValue('sqlite.org');
  await browser().saveScreenshot(resolve(artifacts, 'chat-sources.png'));
  await sources(); await click('#research-online');
  await send('Hello again');
  await textIncludes('#log', 'We can continue with: Hello again');
  await send('New task');
  assert.equal(await browser().$('#research-online').isSelected(), false);
  assert.equal(await browser().$('#research-websites').getValue(), '');
});

test('search provider selection and separate keys survive restart and confirmed removal', { timeout: 90000 }, async () => {
  const chooseProvider = async (provider: 'tavily' | 'brave') => {
    await browser().$('#research-provider').waitForClickable();
    // The native driver's option.click() does not reliably change WKWebView's
    // select value. Supply the selection event; UI handlers and IPC stay real.
    await browser().execute((value) => {
      const select = document.querySelector<HTMLSelectElement>('#research-provider');
      if (!select || select.disabled) throw new Error('Search provider is not ready');
      select.value = value;
      select.dispatchEvent(new Event('change', { bubbles: true }));
    }, provider);
    await browser().waitUntil(async () => (await invoke('research_settings')).provider === provider);
    assert.equal(await browser().$$('#research-provider').length, 1, 'only the latest settings refresh is rendered');
  };
  await settings('web');
  assert.deepEqual(await invoke('research_settings'), { provider: 'tavily', configured: false, web_enabled: true });
  await textIncludes('#web', 'free Tavily account');
  await browser().$('[aria-label="Tavily API key"]').setValue('synthetic-tavily-fixture-key');
  await click('#web button=Save key');
  await textIncludes('#web', 'encrypted storage');
  assert.equal((await invoke('research_settings')).configured, false);
  await stop();
  await writeFile(resolve(dir, '.encrypted-storage'), 'synthetic encryption fixture\n');
  await launch(); await settings('web');
  await browser().$('[aria-label="Tavily API key"]').setValue('synthetic-tavily-fixture-key');
  await click('#web button=Save key');
  await textIncludes('#web', 'Tavily key saved on this device.');
  assert.equal(await browser().$('[aria-label="Tavily API key"]').getValue(), '');
  assert.deepEqual(await invoke('research_settings'), { provider: 'tavily', configured: true, web_enabled: true });
  await chooseProvider('brave');
  await textIncludes('#web', 'Without a key for this provider');
  await browser().$('[aria-label="Brave Search API key"]').setValue('synthetic-brave-fixture-key');
  await click('#web button=Save key');
  await textIncludes('#web', 'Brave Search key saved on this device.');
  await stop(); await launch();
  const database = await readFile(resolve(dir, 'memory.sqlite'));
  assert.equal(database.includes(Buffer.from('synthetic-tavily-fixture-key')), false);
  assert.equal(database.includes(Buffer.from('synthetic-brave-fixture-key')), false);
  assert.deepEqual(await invoke('research_settings'), { provider: 'brave', configured: true, web_enabled: true });
  await sources(); await click('#research-online');
  await textIncludes('#research-scope', 'Brave Search');
  await settings('web');
  await chooseProvider('tavily');
  await textIncludes('#web', 'Tavily key saved on this device.');
  await browser().saveScreenshot(resolve(artifacts, 'search-settings.png'));
  await click('#settings-close'); await sources();
  await textIncludes('#research-scope', 'Tavily');
  await settings('web');
  await click('#web button=Remove key');
  await textIncludes('#remove-item-dialog', 'Remove Tavily key?');
  assert.match(await browser().$('#remove-item-action').getAttribute('class') ?? '', /danger/);
  await click('#remove-item-dialog button[value=cancel]');
  assert.equal((await invoke('research_settings')).configured, true);
  await click('#web button=Remove key'); await click('#remove-item-action');
  await textIncludes('#web', 'Without a key for this provider');
  await click('#settings-close'); await sources();
  await textIncludes('#research-scope', 'No Tavily key');
  await stop(); await launch();
  assert.deepEqual(await invoke('research_settings'), { provider: 'tavily', configured: false, web_enabled: true });
  await settings('web');
  await chooseProvider('brave');
  await textIncludes('#web', 'Brave Search key saved on this device.');
  await click('#web input[type=checkbox]');
  await browser().waitUntil(async () => !(await invoke('research_settings')).web_enabled);
  await click('#settings-close'); await sources(); await click('#research-online');
  await textIncludes('#research-scope', 'Web is off in Settings');
});

test('selected dispute forms have cited titles and verified original-file comparisons', {timeout: 120000}, async () => {
  const pdf = await readFile(resolve('test/fixtures/documents/dispute-form.pdf'));
  await addDocument('first.pdf', pdf);
  await addDocument('copy.pdf', pdf);
  await addDocument('revision.pdf', Buffer.concat([pdf, Buffer.from('% metadata revision\n')]));
  await stop(); await launch(); await settings('documents');
  await selectFile('first.pdf'); await selectFile('copy.pdf');
  await browser().$('[aria-label="Search documents"]').setValue('What are these?');
  await click('#documents button=Ask PR3'); await idle();
  const titles = await browser().$('#log .msg.assistant').getText();
  assert.match(titles, /first\.pdf/); assert.match(titles, /copy\.pdf/);
  assert.match(titles, /Cardholder dispute form/); assert.doesNotMatch(titles, /revision\.pdf|charge slip/);
  await send('Are these identical?'); await textIncludes('#log', 'byte-for-byte duplicates');
  await send('What should I attach?'); await textIncludes('#log', 'Attach the charge slip and the marked statement.');
  assert.match(await browser().$('#log').getText(), /page 2/);
  await settings('documents');
  await selectFile('copy.pdf'); await selectFile('revision.pdf');
  await browser().$('[aria-label="Search documents"]').setValue('Are these identical?');
  await click('#documents button=Ask PR3'); await idle();
  await textIncludes('#log', 'These files differ.');
});

test('a form follow-up searches the selected file after restart', { timeout: 90000 }, async () => {
  await addDocument('equipment.txt', 'Equipment claim form\n\nSubmission deadline: 31 March 2031.\n\nProcessing fee: €45.');
  await addDocument('travel.txt', 'Travel claim form\n\nSubmission deadline: 18 March 2031.');
  await selectFile('travel.txt');
  await browser().$('[aria-label="Search documents"]').setValue('What are these?');
  await click('#documents button=Ask PR3'); await idle();
  await stop(); await launch();
  await send('What is the submission deadline on that form?');
  const reply = await browser().$$('#log .msg.assistant').at(-1);
  assert.ok(reply);
  const answer = await reply.getText();
  assert.match(answer, /18 March 2031/);
  assert.match(answer, /travel\.txt/);
  assert.doesNotMatch(answer, /31 March|equipment\.txt/);
  await send('What is the processing fee on that form?');
  await textIncludes('#log', "I couldn't find a verified answer in the selected files.");
  assert.doesNotMatch(await browser().$('#log').getText(), /€45/);
});

for (const [ext, other, track, reply, day] of [
  ['pdf', 'docx', 'Expedited', 'expedited', '23'],
  ['docx', 'pdf', 'Standard', 'The standard track, please.', '23'],
  ['docx', 'pdf', 'Expedited', 'Expedited', '14'],
  ['pdf', 'docx', 'Standard', 'standard', '14'],
] as const) {
  test(`a short deadline clarification selects ${track} in the ${ext} table`, { timeout: 60000 }, async () => {
    const fixtures = resolve('../../bench/documents/fixtures/merged-deadlines');
    for (const format of [other, ext]) {
      const name = 'district.' + format;
      await addDocument(name, await readFile(resolve(fixtures, name)));
    }
    await selectFile(`district.${ext}`);
    await browser().$('[aria-label="Search documents"]').setValue("When is Alder Bay's appeal due?");
    await click('#documents button=Ask PR3');
    await idle();
    const clarification = await browser().$$('#log .msg.assistant').at(-1)!.getText();
    assert.match(clarification, /Which column group/);
    assert.doesNotMatch(clarification, /2034-08-/);
    for (const label of ['Expedited', 'Standard']) assert.ok(clarification.includes(label), clarification);
    if (ext === 'pdf' && track === 'Standard') {
      await send('the overnight track');
      const repeated = await browser().$$('#log .msg.assistant').at(-1)!.getText();
      assert.match(repeated, /Which column group/);
      assert.doesNotMatch(repeated, /2034-08-/);
    }
    if (ext === 'docx') { await stop(); await launch(); }
    await send(reply);
    const answer = await browser().$$('#log .msg.assistant').at(-1)!.getText();
    assert.deepEqual(answer.match(/2034-08-\d{2}/g), [`2034-08-${day}`], answer);
    for (const expected of ['Alder Bay', track + ' / Appeal deadline', 'district.' + ext,
      ...(ext === 'pdf' ? ['page 1, lines 9–9', 'page 1, lines 6–6'] : ['lines 6–6', 'lines 3–3'])]) {
      assert.ok(answer.includes(expected), answer);
    }
    assert.ok(!answer.includes('district.' + other), answer);
  });
}

test('Wasm tool results render in chat and remount from saved history', { timeout: 70000 }, async () => {
  await send('Show the six-key maze');
  const card = 'pr3-tool-visual';
  const scrub = await browser().$(card + ' input[type=range]');
  await scrub.waitForEnabled({ timeout: 10000 });
  await browser().execute(() => {
    const slider = document.querySelector<HTMLInputElement>('pr3-tool-visual input')!;
    slider.value = slider.max;
    slider.dispatchEvent(new Event('input', {bubbles: true}));
  });
  await textIncludes(card, 'Step 121 of 121');
  await browser().saveScreenshot(resolve(artifacts, 'maze-render.png'));

  await stop(); await launch();
  await browser().$(card + ' input[type=range]').waitForEnabled({ timeout: 10000 });
  await textIncludes(card, 'Step 0 of 121');
  await send('OK make something from particles');
  const field = card + ':has(.particle-canvas)';
  await textIncludes('#log', 'The particle field is ready.');
  assert.equal((await browser().$$('#log ' + field)).length, 1);
  assert.equal((await browser().$$('#log .msg.error')).length, 0);
  const playback = field + ' .visual-controls > button:first-child';
  await click(playback);
  await browser().waitUntil(async () => /WebGPU|Canvas 2D/.test(await browser().$(field + ' .visual-heading span').getText()), { timeout: 15000 });
  const mode = await browser().$(field).getAttribute('data-renderer');
  assert.ok(mode === 'webgpu' || mode === 'canvas2d');
  if (await browser().execute(async () => Boolean(await navigator.gpu?.requestAdapter()))) assert.equal(mode, 'webgpu');
  console.log('Tauri particle renderer:', mode);
  const inlineSize = await browser().execute(() => {
    const log = document.querySelector<HTMLElement>('#log')!;
    const card = log.querySelector('pr3-tool-visual:has(.particle-canvas)')!;
    const style = getComputedStyle(log);
    return {
      available: log.clientWidth - parseFloat(style.paddingLeft) - parseFloat(style.paddingRight),
      card: card.getBoundingClientRect().width,
      canvas: card.querySelector('canvas')!.getBoundingClientRect().width,
    };
  });
  assert.ok(Math.abs(inlineSize.card - inlineSize.available) <= 1);
  assert.ok(Math.abs(inlineSize.canvas - inlineSize.card) <= 2);
  await browser().$(field).scrollIntoView({block: 'start'});
  await browser().saveScreenshot(resolve(artifacts, 'particle-render.png'));
  const toggle = field + ' .visual-fullscreen';
  await click(toggle);
  await textIncludes(toggle, 'Exit full screen');
  await browser().waitUntil(() => browser().execute(() => {
    const rect = document.querySelector('.visual-surface[data-expanded]')!.getBoundingClientRect();
    return Math.abs(rect.width - innerWidth) <= 1 && Math.abs(rect.height - innerHeight) <= 1;
  }));
  await browser().saveScreenshot(resolve(artifacts, 'particle-fullscreen.png'));
  await click(toggle);
  await textIncludes(toggle, 'Full screen');
  assert.equal(await browser().$(playback).getText(), 'Pause');
  await click(playback);
  assert.equal(await browser().$(playback).getText(), 'Play');

  await send('Create new particles');
  await textIncludes('#log', 'Field 43 is ready.');
  await stop(); await launch();
  await send('Yes');
  const fields = await browser().$$('#log ' + field);
  assert.equal(fields.length, 3);
  assert.equal(await fields[2]!.$('.visual-controls button:first-child').getText(), 'Pause');
  await send('Measure their repulsion after ten seconds');
  await textIncludes('#log', 'does not calculate collisions');
  assert.equal((await browser().$$('#log ' + field)).length, 3);
  assert.equal((await browser().$$('#log .runtime-result')).length, 0);
  await stop(); await launch();
  const restored = await browser().$$('#log ' + field);
  assert.equal(await restored[2]!.$('.visual-controls button:first-child').getText(), 'Play');
});

// Canvas programs: the cards in the chat, newest last.
interface CanvasCard { state: string; status: string }
function canvasCards(): Promise<CanvasCard[]> {
  return browser().execute(() => [...document.querySelectorAll<HTMLElement>('#log pr3-tool-visual[data-state]')].map(card => ({
    state: card.dataset.state ?? '',
    status: card.querySelector('.visual-heading span')?.textContent ?? '',
  })));
}
async function canvasStatus(index: number, expected: RegExp, timeout = 10000) {
  await browser().waitUntil(async () => expected.test((await canvasCards())[index]?.status ?? ''), {
    timeout, timeoutMsg: `Expected canvas program ${index} to show ${expected}; it shows ${JSON.stringify((await canvasCards())[index])}`,
  });
}
// A touch at a fraction of the canvas: pointer events, as a finger gives.
async function tapCanvas(index: number, x: number, y: number) {
  await browser().execute((index, x, y) => {
    const canvas = document.querySelectorAll('#log pr3-tool-visual[data-state] canvas')[index]!;
    const box = canvas.getBoundingClientRect();
    const init = { bubbles: true, clientX: box.left + box.width * x, clientY: box.top + box.height * y, pointerId: 1, pointerType: 'touch', isPrimary: true };
    canvas.dispatchEvent(new PointerEvent('pointerdown', init));
    canvas.dispatchEvent(new PointerEvent('pointerup', init));
  }, index, x, y);
}

test('a canvas program runs sealed, changes on request and waits for Run after restart', { timeout: 120000 }, async () => {
  await send('Make a 2D tic-tac-toe');
  await textIncludes('#log', 'Tic-tac-toe is ready and running in the chat.');
  await canvasStatus(0, /^green board ready$/);
  await tapCanvas(0, 0.5, 0.5);
  await canvasStatus(0, /^X at 4$/);
  await tapCanvas(0, 0.1, 0.9);
  await canvasStatus(0, /^O at 6$/);
  const code = await browser().execute(() => document.querySelector('#log .canvas-code')?.textContent ?? '');
  assert.match(code, /^const ctx = canvas\.getContext/);
  assert.doesNotMatch(code, /```|Here is/);
  await browser().$('#log pr3-tool-visual[data-state]').scrollIntoView({ block: 'start' });
  await browser().saveScreenshot(resolve(artifacts, 'canvas-tic-tac-toe.png'));

  // A change is written from the program the task already has; one program runs at a time.
  await send('Make the board blue');
  await canvasStatus(1, /^blue board ready$/);
  assert.deepEqual((await canvasCards())[0], { state: 'stopped', status: 'Stopped: another program started.' });

  await send('Try to escape the sandbox');
  await canvasStatus(2, /^(sealed|OPEN: .*)$/);
  assert.equal((await canvasCards())[2]!.status, 'sealed');

  // A program that fails before it gets going is written again once, with its error;
  // the repair that fails the same way is kept, with its error and Fix.
  await send('Make a program that freezes');
  await canvasStatus(3, /stopped responding/, 20000);
  await textIncludes('#log', 'Frozen is ready and running in the chat.', 20000);
  assert.equal((await canvasCards()).length, 4);
  assert.equal((await canvasCards())[3]!.state, 'stopped');

  await send('Make a broken program');
  await canvasStatus(4, /^Error: .*\(line 1\)$/);
  await textIncludes('#log', 'Broken is ready and running in the chat.');
  assert.equal((await canvasCards()).length, 5);
  assert.equal((await canvasCards())[4]!.state, 'error');
  await click('#log pr3-tool-visual[data-state=error] .visual-controls button:nth-child(2)');
  assert.match(await browser().$('#text').getValue(), /^Fix Broken\. It fails with: /);
  await browser().$('#text').setValue('');

  // One that is fixed shows only the fixed program, running.
  await send('Make a program that fails at start');
  await textIncludes('#log', 'Startup is ready and running in the chat.', 20000);
  await canvasStatus(5, /^fixed board ready$/);
  assert.equal((await canvasCards()).length, 6);
  assert.equal((await canvasCards())[5]!.state, 'running');

  // History shows the programs without running any of them, once it has loaded.
  await stop(); await launch();
  await browser().waitUntil(async () => (await canvasCards()).length === 6, { timeout: 10000, timeoutMsg: 'Expected the 6 programs back from history' });
  const restored = await canvasCards();
  assert.equal(restored.length, 6);
  for (const card of restored) assert.deepEqual(card, { state: 'stopped', status: 'Press Run to start' });
  const [run] = await browser().$$('#log pr3-tool-visual[data-state] .visual-controls button:first-child');
  assert.equal(await run!.getText(), 'Run');
  await run!.click();
  await canvasStatus(0, /^green board ready$/);
  await tapCanvas(0, 0.9, 0.1);
  await canvasStatus(0, /^X at 2$/);
});

// Talking with PR3, with the e2e build's scripted speech: the recognizer hears what is written to
// heard.txt, and the voice writes each line it is given to spoken.txt.
async function spokenLines(): Promise<string[]> {
  try { return (await readFile(resolve(dir, 'spoken.txt'), 'utf8')).split('\n').filter(Boolean); }
  catch (e) { if (e instanceof Error && 'code' in e && e.code === 'ENOENT') return []; throw e; }
}
async function spokenIncludes(line: string, times = 1, timeout = 10000) {
  await browser().waitUntil(async () => (await spokenLines()).filter(l => l === line).length >= times, {
    timeout, interval: 50, timeoutMsg: `Expected "${line}" ${times}× in spoken.txt; it holds ${JSON.stringify(await spokenLines())}`,
  });
}
const say = (words: string) => writeFile(resolve(dir, 'heard.txt'), words);
async function callState(): Promise<{ inCall: boolean; hearing: boolean }> {
  return browser().execute(() => {
    const talk = document.querySelector('#talk')!;
    return { inCall: talk.classList.contains('in-call'), hearing: talk.classList.contains('hearing') };
  });
}

test('talking with PR3: the microphone button starts it, PR3 says the answer a sentence at a time, hears the user over it, and listens again', { timeout: 60000 }, async () => {
  await click('#talk');
  await spokenIncludes('[call]');
  await spokenIncludes('[listening]');
  assert.deepEqual(await callState(), { inCall: true, hearing: true });

  // What was heard is sent once the user pauses; the answer is said a sentence at a time.
  await say('Tell me three things');
  await textIncludes('#log', 'Say goodbye when you are done.');
  await spokenIncludes('said: Say goodbye when you are done.');
  assert.deepEqual((await spokenLines()).filter(l => l.startsWith('said:')),
    ['said: Calls work both ways.', 'said: You can talk while I answer.', 'said: Say goodbye when you are done.']);
  // Then PR3 listens afresh.
  await browser().waitUntil(async () => (await callState()).hearing, { timeout: 10000, interval: 50, timeoutMsg: 'The call did not listen again' });
  await spokenIncludes('[listening]', 3);

  // Talking over the answer stops what is left of it; what the user said is sent.
  await say('Tell me three things');
  await spokenIncludes('said: Calls work both ways.', 2);
  await say('wait a second');
  await spokenIncludes('[stopped]');
  await textIncludes('#log', 'We can continue with: wait a second', 15000);
  await spokenIncludes('said: We can continue with: wait a second');
  assert.equal((await spokenLines()).filter(l => l === 'said: You can talk while I answer.').length, 1);

  // Talking while PR3 is still writing the answer stops the turn.
  await browser().waitUntil(async () => (await callState()).hearing, { timeout: 10000, interval: 50, timeoutMsg: 'The call did not listen again' });
  await say('Tell me three things');
  await browser().waitUntil(async () => !(await callState()).hearing, { timeout: 10000, interval: 50, timeoutMsg: 'The third request was not sent' });
  await say('never mind');
  await textIncludes('#log', 'We can continue with: never mind', 15000);
  assert.equal((await spokenLines()).filter(l => l === 'said: Calls work both ways.').length, 2);

  // A second tap ends it and lets go of the microphone; a third starts afresh.
  assert.equal(await browser().$('#talk').getAttribute('aria-label'), 'Stop talking with PR3');
  await click('#talk');
  await spokenIncludes('[end call]');
  assert.deepEqual(await callState(), { inCall: false, hearing: false });
  assert.equal(await browser().$('#talk').getAttribute('aria-label'), 'Talk with PR3');
  await click('#talk');
  await spokenIncludes('[call]', 2);
  await browser().waitUntil(async () => (await callState()).hearing, { timeout: 10000, interval: 50, timeoutMsg: 'PR3 did not listen afresh' });
  await click('#talk');
  await spokenIncludes('[end call]', 2);
});

// Picks `value` in a select as a user does: the change event follows.
async function choose(selector: string, value: string) {
  await browser().execute((selector, value) => {
    const select = document.querySelector<HTMLSelectElement>(selector)!;
    select.value = value;
    select.dispatchEvent(new Event('change'));
  }, selector, value);
}
// Turns one of the user's voice languages on or off by its name in Settings.
async function turnLanguage(name: string, on: boolean) {
  await browser().waitUntil(() => browser().execute((name, on) => {
    const row = Array.from(document.querySelectorAll('#voice-language-list .item')).find(r => r.textContent?.includes(name));
    const box = row?.querySelector<HTMLInputElement>('input[type=checkbox]');
    if (!box) return false;
    if (box.checked !== on) box.click();
    return true;
  }, name, on), { timeout: 10000, timeoutMsg: `Expected ${name} among the voice languages` });
}
// Keeps English alone among the voice languages, listening in it, as a user would with
// each row's Remove; WebKit keeps the e2e app's storage from one run to the next.
async function onlyEnglish() {
  await browser().execute(() => {
    for (const button of document.querySelectorAll<HTMLButtonElement>('#voice-language-list button')) {
      if (!(button.getAttribute('aria-label') ?? '').includes('English')) button.click();
    }
  });
  await turnLanguage('English', true);
  await browser().waitUntil(async () => (await browser().$$('#voice-language-list .item')).length === 1, { timeout: 10000, timeoutMsg: 'Expected English alone among the voice languages' });
  await choose('#voice-language select', 'en-US');
  await textIncludes('#voice-language-list', 'listening in it now');
}
async function switchLabel(): Promise<{ hidden: boolean; text: string }> {
  return browser().execute(() => {
    const button = document.querySelector<HTMLButtonElement>('#voice-language-switch')!;
    return { hidden: button.hasAttribute('hidden'), text: button.textContent ?? '' };
  });
}

// The text of the voice language row named `name`, in Settings.
async function languageRow(name: string): Promise<string> {
  return browser().execute((name) => {
    const row = Array.from(document.querySelectorAll('#voice-language-list .item')).find(r => r.textContent?.includes(name));
    return row?.textContent ?? '';
  }, name);
}

test('the speech pack: downloaded when asked, it hears Persian, which this device does not, until removed', { timeout: 60000 }, async () => {
  await settings('voice');
  await textIncludes('#voice-language-list', 'English');
  await onlyEnglish();

  // Persian is spoken here but not heard; the pack, not here yet, would hear it.
  await choose('#voice-language-add', 'fa-IR');
  await textIncludes('#voice-language-list', 'Speaks it; this device cannot hear it yet; PR3\'s speech pack, below, hears it');
  await textIncludes('#speech-pack', '700 MB, downloaded only when you ask');
  const listenable = () => browser().execute(() => Array.from(document.querySelectorAll<HTMLOptionElement>('#voice-language select option')).map(o => o.value));
  assert.deepEqual(await listenable(), ['en-US']);

  // Once downloaded, it hears Persian, and PR3 can listen in it.
  // Stop after the first bytes arrive and reclaim them without finishing the pack.
  await browser().execute(() => {
    const section = document.querySelector('#speech-pack')!;
    const watcher = new MutationObserver(() => {
      const cancel = Array.from(section.querySelectorAll('button')).find(button => button.textContent === 'Cancel');
      const progress = section.querySelector('progress');
      if (cancel && progress && progress.value > 0) { watcher.disconnect(); cancel.click(); }
    });
    watcher.observe(section, { attributes: true, subtree: true, childList: true });
  });
  await click('#speech-pack button=Download');
  await click('#speech-pack button=Discard download');
  await textIncludes('#remove-item-dialog', 'Discard the partial download?');
  await click('#remove-item-action');
  await textIncludes('#speech-pack', '700 MB, downloaded only when you ask');
  await click('#speech-pack button=Download');
  await textIncludes('#speech-pack', 'On this device · 700 MB');
  await textIncludes('#voice-language-list', 'Hears it with PR3\'s speech pack and speaks it on this device');
  assert.deepEqual(await listenable(), ['en-US', 'fa-IR']);
  await choose('#voice-language select', 'fa-IR');
  await browser().waitUntil(async () => (await languageRow('Persian')).includes('listening in it now'), { timeout: 10000, timeoutMsg: 'PR3 did not listen in Persian' });

  // Talking in Persian: the pack hears what the e2e microphone plays, sent at the pause;
  // PR3 then listens again, hears quiet, and the second tap ends it.
  await click('#settings-close');
  await click('#talk');
  await textIncludes('#log', 'سلام، امروز هوا چطوره؟', 15000);
  await idle();
  await browser().waitUntil(async () => (await callState()).hearing, { timeout: 10000, interval: 50, timeoutMsg: 'PR3 did not listen again in Persian' });
  await click('#talk');
  assert.deepEqual(await callState(), { inCall: false, hearing: false });

  // Removed, Persian is heard no more.
  await settings('voice');
  await click('#speech-pack button=Remove');
  await textIncludes('#remove-item-dialog', 'Remove the speech pack?');
  await click('#remove-item-action');
  await textIncludes('#speech-pack', '700 MB, downloaded only when you ask');
  await textIncludes('#voice-unavailable', 'PR3\'s speech pack, below, hears it.');
  await onlyEnglish();
  await textIncludes('#voice-language-list', 'Hears and speaks it on this device');
  await click('#settings-close');
});

// The call's language and voice are kept in the e2e build's WebKit storage, which
// outlives a run: each run starts and ends on the defaults.
async function forgetCallChoices() {
  await browser().execute(() => {
    localStorage.removeItem('pr3.callLanguage');
    localStorage.removeItem('pr3.callVoice');
  });
}

test('a call: the model downloaded in Settings, the call screen hears the user, answers in the chosen language and voice, and keeps the exchange in the chat', { timeout: 90000 }, async () => {
  await forgetCallChoices();
  try {
    // Before the model is here, the call button leads to it.
    await click('#call');
    assert.ok(await browser().$('#calls').isDisplayed(), 'the call button opens Calls in Settings');
    await textIncludes('#calls', '1.6 GB, downloaded only when you ask');
    await textIncludes('#calls', 'LFM Open License v1.0');
    await click('#calls-licence');
    await textIncludes('#licence-dialog', 'Commercial Use Limitation');
    await click('#licence-dialog button=Close');
    await click('#calls button=Download');
    await textIncludes('#calls', 'On this device · 1.6 GB');
    assert.equal((await browser().$$('#call-language option')).length, 19);
    await choose('#call-language', 'de');
    await choose('#call-voice', 'male');
    await click('#settings-close');

    // The scripted model can answer in a single frame. Observe the status changes
    // in order so we can check the animation even on a fast machine.
    await browser().execute(() => {
      const state = document.querySelector<HTMLElement>('#call-state')!;
      const watcher = new MutationObserver(records => {
        for (const record of records) for (const node of record.addedNodes) {
          if (node instanceof HTMLElement && node.querySelector('.matrix-rain[aria-hidden="true"]')) {
            state.dataset.waiting = node.textContent ?? '';
          }
          if (node.textContent === 'Speaking') {
            state.dataset.beforeSpeech = state.dataset.waiting ?? '';
            watcher.disconnect();
          }
        }
      });
      watcher.observe(state, { childList: true });
    });
    await click('#call');
    assert.ok(await browser().$('#call-screen').isDisplayed());
    await textIncludes('#call-name', 'PR3');
    await browser().waitUntil(async () => /^\d+:\d\d$/.test(await browser().$('#call-time').getText()), { timeout: 10000, timeoutMsg: 'The call did not connect' });
    await textIncludes('#log', 'What should I cook tonight?', 15000);
    await textIncludes('#log', 'Try a quick vegetable pasta. Said in de, male.');
    await textIncludes('#call-caption', 'Said in de, male.');
    await textIncludes('#call-state', 'Listening');
    assert.equal(await browser().$('#call-state').getAttribute('data-before-speech'), 'Thinking');
    assert.equal(await browser().$('#call-state .matrix-rain').isExisting(), false);
    // Typing waits until the call ends.
    assert.equal(await browser().$('#composer button[type=submit]').isEnabled(), false);

    // Silencing PR3 leaves the microphone on. The two toggles are independent.
    const pressed = async (id: string, on: boolean) => browser().waitUntil(
      async () => (await browser().$(id).getAttribute('aria-pressed')) === String(on),
      { timeout: 5000, timeoutMsg: id + ' did not reach ' + on },
    );
    await pressed('#call-mute-output', false);
    await click('#call-mute-output');
    await pressed('#call-mute-output', true);
    await pressed('#call-mute', false);
    await textIncludes('#call-state', 'Listening');
    await textIncludes('#call-caption', 'Said in de, male.');
    // Muted, PR3 hears nothing; the chat stays reachable while the call goes on.
    await click('#call-mute');
    assert.equal(await browser().$('#call-mute').getAttribute('aria-pressed'), 'true');
    await textIncludes('#call-state', 'Muted');
    await click('#call-minimize');
    assert.equal(await browser().$('#call-screen').isDisplayed(), false);
    await textIncludes('#call-return', 'Call with PR3');
    assert.equal(await browser().$('#new-thread').isEnabled(), false);
    await click('#call-return');
    assert.ok(await browser().$('#call-screen').isDisplayed());
    await pressed('#call-mute-output', true);
    await click('#call-mute-output');
    await pressed('#call-mute-output', false);
    await pressed('#call-mute', true);
    await click('#call-end');
    assert.equal(await browser().$('#call-screen').isDisplayed(), false);
    assert.equal(await browser().$('#call-return').isDisplayed(), false);
    await idle();

    // Removed, the call button leads to Settings again.
    await settings('voice');
    await click('#calls button=Remove');
    await textIncludes('#remove-item-dialog', 'Remove the call model?');
    await click('#remove-item-action');
    await textIncludes('#calls', '1.6 GB, downloaded only when you ask');
    await click('#settings-close');

    // The exchange is the conversation's, after a restart too.
    const kept = JSON.stringify(await currentTask());
    assert.ok(kept.includes('What should I cook tonight?') && kept.includes('Said in de, male.'), kept);
    await stop();
    await launch();
    await textIncludes('#log', 'Try a quick vegetable pasta. Said in de, male.', 15000);
  } finally {
    await forgetCallChoices();
  }
});

test('the user\'s languages: the switch listens in the next one on, and each language of a reply has its own voice', { timeout: 60000 }, async () => {
  await settings('voice');
  // The list starts with the language in use.
  await textIncludes('#voice-language-list', 'English');
  await onlyEnglish();
  await textIncludes('#voice-language-list', 'Hears and speaks it on this device');
  assert.deepEqual(await switchLabel(), { hidden: true, text: 'EN' });

  // Persian is spoken here but not heard, so it is no language to listen in.
  await choose('#voice-language-add', 'fa-IR');
  await textIncludes('#voice-language-list', 'Speaks it; this device cannot hear it yet');
  assert.equal((await switchLabel()).hidden, true);
  // Arabic is offered although this device has neither a recognizer nor a voice for it.
  assert.ok(await browser().execute(() => Array.from(document.querySelectorAll<HTMLOptionElement>('#voice-language-add option')).some(o => o.value === 'ar')));

  // With a second language to listen in, the switch goes from one to the other.
  await choose('#voice-language-add', 'de-DE');
  await browser().waitUntil(async () => !(await switchLabel()).hidden, { timeout: 10000, timeoutMsg: 'The language switch did not appear' });
  await click('#settings-close');
  await click('#voice-language-switch');
  await browser().waitUntil(async () => (await switchLabel()).text === 'DE', { timeout: 10000, timeoutMsg: 'The switch did not listen in German' });
  await click('#voice-language-switch');
  await browser().waitUntil(async () => (await switchLabel()).text === 'EN', { timeout: 10000, timeoutMsg: 'The switch did not go back to English' });

  // A reply in English and Persian is said by each language's voice.
  await settings('voice');
  const speaking = await browser().$('#voice-switch').getAttribute('aria-pressed') === 'true';
  if (!speaking) await click('#voice-switch');
  await click('#settings-close');
  await send('Say hello in Persian');
  await spokenIncludes('said: Here it is in Persian.');
  await spokenIncludes('said in fa-IR: سلام دوست من.');

  // Off, Persian has no voice of its own: the reply is said by the listening language's.
  await settings('voice');
  await turnLanguage('Persian', false);
  await click('#settings-close');
  await send('Say hello in Persian');
  await spokenIncludes('said: Here it is in Persian. سلام دوست من.');

  // Turning off the language PR3 listens in moves it to the next one on.
  await settings('voice');
  await turnLanguage('English', false);
  await browser().waitUntil(async () => (await browser().$('#voice-language select').getValue()) === 'de-DE', { timeout: 10000, timeoutMsg: 'PR3 did not listen in German' });
  assert.equal((await switchLabel()).hidden, true);
  await turnLanguage('English', true);
  await choose('#voice-language select', 'en-US');
  await browser().waitUntil(async () => (await switchLabel()).text === 'EN', { timeout: 10000, timeoutMsg: 'PR3 did not listen in English again' });
  if (!speaking) await click('#voice-switch');
  await onlyEnglish();
  await click('#settings-close');
});
