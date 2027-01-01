// Native WKWebView/WebKitGTK/WebView2 -> production Tauri IPC -> Host -> SQLite.
// Model/native-device adapters are fixtures; there is no command mocking here.
import assert from 'node:assert/strict';
import { afterEach, beforeEach, test } from 'node:test';
import { execFileSync, spawn, type ChildProcess } from 'node:child_process';
import { once } from 'node:events';
import { createServer } from 'node:net';
import { createServer as createHttpServer, type ServerResponse } from 'node:http';
import { createHash } from 'node:crypto';
import { mkdtemp, writeFile, readFile, readdir, mkdir, open, rm, type FileHandle } from 'node:fs/promises';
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
  interrupted: boolean;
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
  // Until it has started, the app takes no input: a file attached now would be lost.
  await browser().waitUntil(() => browser().execute(() => document.readyState === 'complete' && !document.body.inert),
    { timeout: 15000, timeoutMsg: 'PR3 did not finish starting' });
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
  // A new fixture has no speech pack. Inheriting a previous language can
  // disable the microphone long before a test presses Hold to talk.
  const inherited = await browser().execute(() =>
    ['pr3.voiceLanguage', 'pr3.callLanguage', 'pr3.callVoice'].filter(key => localStorage.getItem(key) !== null)
  );
  assert.deepEqual(inherited, [], 'A new workflow inherited voice preferences');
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

async function savedFiles() {
  if (await browser().$('#settings').isDisplayed()) await click('#settings-close');
  if (!(await browser().$('#tasks').isDisplayed())) await click('#tasks-button');
  if (!(await browser().$('#saved-files').isDisplayed())) await click('#task-detail [aria-label="Back"]');
  if (!(await browser().$('#documents').isDisplayed())) await click('#saved-files > summary');
  await browser().$('#documents input[type=file]').waitForDisplayed();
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
  await textIncludes('#storage', 'Saved data is locked and unchanged');
  await settingsAnimationDone();
  await browser().saveScreenshot(resolve(artifacts, 'storage-locked.png'));
  await browser().$('#storage [aria-label="Recovery code"]').setValue('PR3-' + '0000-'.repeat(15) + '0000');
  await click('#storage button=Recover access');
  await textIncludes('#storage form [role=status]', 'locked or damaged');
  assert.deepEqual(await readFile(resolve(dir, 'memory.sqlite')), before);
  await browser().$('#storage [aria-label="Recovery code"]').setValue(code);
  await click('#storage button=Recover access');
  await textIncludes('#storage form [role=status]', 'Close and reopen PR3');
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
  await savedFiles();
  await textIncludes('#documents h2', 'Files');
  await stop(); await launch(); await settings('theme');
  await browser().waitUntil(async () => browser().$('#theme-picker input[value=dark]').isSelected());
  assert.equal(await browser().$('html').getAttribute('data-palette'), 'dark');
  await click('#theme-picker input[value=system] + span');
  // The system reports its own appearance a moment after PR3 stops choosing one, and
  // the page follows then. Both are read at once, or the change can fall in between.
  await browser().waitUntil(() => browser().execute(() => document.documentElement.dataset.palette ===
    (matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'white')), { timeoutMsg: 'PR3 did not follow the system appearance' });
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

async function reloadDuringAnswer() {
  await send('Slow request', false);
  await fixtureReached('slow-request-started');
  const id = (await currentTask()).id;
  await browser().execute(() => {
    document.documentElement.dataset.beforeReload = 'yes';
    setTimeout(() => location.reload(), 50);
  });
  await browser().waitUntil(() => browser().execute(() =>
    !document.documentElement.dataset.beforeReload && !!document.querySelector('#log .matrix-rain')
  ));
  assert.equal((await currentTask()).id, id);
}

// Each workflow runs in a separate app with a synthetic chat. When the
// window is occluded, wait for the real native turn to settle in the
// background, then simulate the user returning to this chat. Keep all
// completion, cancellation and rendering checks on the production path.
async function returnToRestoredChat() {
  if (!await browser().execute(() => document.hidden)) return;
  await browser().waitUntil(async () => !(await currentTask()).running, {
    timeout: 10000, timeoutMsg: 'The native answer did not settle in the background',
  });
  await browser().execute(() => {
    if (!document.hidden) return;
    Object.defineProperty(document, 'hidden', { configurable: true, value: false });
    Object.defineProperty(document, 'visibilityState', { configurable: true, value: 'visible' });
    document.dispatchEvent(new Event('visibilitychange'));
  });
}

test('Restored answer finishes in the same thread after a webview reload', { timeout: 60000 }, async () => {
  await reloadDuringAnswer();
  await writeFile(resolve(dir, 'finish-slow-request'), '');
  await returnToRestoredChat();
  await textIncludes('#log', 'Finished in background.');
  await idle();
  assert.equal((await browser().$$('#log .msg.user')).length, 1);
  assert.equal((await browser().$$('#log .msg.assistant')).length, 1);
});

test('Restored answer can still be stopped after a webview reload', { timeout: 60000 }, async () => {
  await reloadDuringAnswer();
  await click('#stop-task');
  await returnToRestoredChat();
  await idle();
  assert.equal((await currentTask()).retryable, true);
});

test('Interrupted answer restores only an editable draft after process loss', { timeout: 60000 }, async () => {
  await send('Slow request', false);
  await fixtureReached('slow-request-started');
  await stop(); await launch();
  await textIncludes('#log', 'PR3 closed before it finished');
  const task = await currentTask();
  assert.equal(task.interrupted, true);
  assert.equal(task.retryable, false);
  const input = browser().$('#text');
  await input.setValue('My draft');
  await click('#log button=Edit last request');
  assert.equal(await input.getValue(), 'My draft');
  await input.clearValue();
  await click('#log button=Edit last request');
  assert.equal(await input.getValue(), 'Slow request');
  assert.equal((await currentTask()).running, false);
  assert.equal((await browser().$$('#log .msg.user')).length, 1);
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

test('the log says what PR3 did and when it was cut off, never what was said', { timeout: 60000 }, async () => {
  const latest = async () => {
    await settings('storage');
    await click('#storage .item summary');
    await textIncludes('#storage .event-log', 'opened on');
    return await browser().$('#storage .event-log').getText();
  };
  await send('My word is marzipan');
  assert.match(await latest(), /model asked, on this device[\s\S]*model answered after \d+ ms/);
  await stop(); // The app has no time to say goodbye.
  await launch();
  const log = await latest();
  assert.equal(log.match(/opened on/g)?.length, 2);
  assert.match(log, /used_mb=\d+/);
  const kept = await readFile(resolve(dir, 'log/pr3.log'), 'utf8');
  for (const text of [log, kept]) assert.doesNotMatch(text, /marzipan|My word|pr3-native-e2e/);
  await browser().saveScreenshot(resolve(artifacts, 'log.png'));
  await click('#storage button=Delete log');
  await textIncludes('#storage .event-log', 'Nothing yet.');
});

async function attachPermit() {
  await browser().execute(() => {
    const field = document.querySelector<HTMLInputElement>('#attachment-picker')!;
    const data = new DataTransfer();
    data.items.add(new File(['Permit filing fee: 23 euros.'], 'permit.txt'));
    field.files = data.files;
    field.dispatchEvent(new Event('change', {bubbles: true}));
  });
  await textIncludes('#attachments', 'permit.txt');
}

test('Attach offers files and folders outside Settings', { timeout: 45000 }, async () => {
  await click('#attach-file');
  await textIncludes('#select-file', 'Select file');
  await textIncludes('#select-folder', 'Select folder');
  await click('#text');
  assert.equal(await browser().$('#attach-options').isDisplayed(), false);
  assert.equal(await browser().$('[data-tab=documents]').isExisting(), false);
  await attachPermit();
  await click('#attach-file');
  assert.equal(await browser().$('#select-folder').isEnabled(), false);
});

test('desktop folder embeddings are opt-in and apply to a new selection', { timeout: 160000 }, async () => {
  await settings('models');
  const panel = '#folder-embedding-settings';
  await textIncludes(panel, 'Folder search · Native');
  await click(panel + ' summary');
  await textIncludes(panel, 'Qwen3-VL-Embedding-2B');
  if (!process.env.PR3_VL_HOME) return;
  await click(panel + ' input');
  await textIncludes(panel, 'Qwen + native', 100000);
  await click('#settings-close');
  const folder = resolve(dir, 'selection');
  await mkdir(folder, {recursive: true});
  await writeFile(resolve(folder, 'note.txt'), 'A jar of sourdough starter is in the fridge.');
  await send('/dir');
  await textIncludes('#attachments', 'selection · Qwen', 25000);
  await click('#attachments .file-chip');
  await settings('models');
  await textIncludes(panel, 'Qwen + native');
  await click(panel + ' summary');
  await click(panel + ' input');
  await textIncludes(panel, 'Folder search · Native');
});

test('folder search is confined to the current conversation', { timeout: 60000 }, async () => {
  await send('/dir');
  assert.equal(await browser().$('#attachments .file-chip').isExisting(), false);
  const folder = resolve(dir, 'selection');
  await mkdir(folder);
  await writeFile(resolve(folder, 'garden.txt'), 'Plant the tulips in the fall.');
  await click('#attach-file');
  await click('#select-folder');
  await textIncludes('#attachments', 'selection');
  assert.equal(await browser().$('#research-online').isEnabled(), false);
  await send('Where are my tulips?');
  await textIncludes('#log', 'garden.txt');
  await textIncludes('#attachments', 'selection');
  await send('When do I plant them?');
  await textIncludes('#attachments', 'selection');
  assert.deepEqual(await invoke('list_documents'), []);
  await click('#attachments .file-chip');
  assert.equal(await browser().$('#research-online').isEnabled(), true);
  await send('/dir');
  await textIncludes('#attachments', 'selection');
  await click('#tasks-button'); await click('#new-thread');
  await browser().$('#attachments .file-chip').waitForExist({ reverse: true });
  assert.deepEqual(await invoke('list_documents'), []);
});

test('file drops follow the open chat or Files picker without sending a message', { timeout: 60000 }, async () => {
  const drop = (name: string) => browser().execute((filename: string) => {
    const data = new DataTransfer();
    data.items.add(new File(['Guide for ' + filename], filename, {type: 'text/plain'}));
    const event = new DragEvent('drop', { bubbles: true, cancelable: true, dataTransfer: data });
    document.body.dispatchEvent(event);
    return event.defaultPrevented;
  }, name);
  assert.equal(await drop('first.txt'), true);
  await textIncludes('#attachments', 'first.txt');
  await savedFiles();
  await browser().$('#documents input[type=file]').waitForEnabled();
  assert.equal(await drop('second.txt'), true);
  await textIncludes('#documents', 'Added second.txt');
  assert.equal((await invoke('list_documents')).length, 2);
  await click('#tasks-button');
  assert.doesNotMatch(await browser().$('#attachments').getText(), /second\.txt/);
  assert.equal((await browser().$$('#log .msg.user')).length, 0);
});

test('composer attachments and search-result removal use the selected file', { timeout: 60000 }, async () => {
  await addDocument('other.txt', 'Other application fee: 90 euros.');
  await click('#tasks-button');
  await attachPermit();
  assert.equal(await browser().$('#research-online').isEnabled(), false);
  await send('What is the permit filing fee?');
  await textIncludes('#log', '23 euros');
  assert.equal(await browser().$('#attachments .file-chip').isExisting(), false);
  await savedFiles();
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

test('Deep work is switched on in the composer, shows its steps and time, and Stop ends it', { timeout: 60000 }, async () => {
  const pressed = async () => browser().$('#deep-work').getAttribute('aria-pressed');
  await browser().$('#deep-work').waitForDisplayed({ timeout: 10000 });
  assert.equal(await pressed(), 'false', 'off until the user turns it on');
  await click('#deep-work');
  assert.equal(await pressed(), 'true');

  await send('Dig deep', false);
  await browser().waitUntil(async () => /^Step 1 · Thinking · [\d,]+ tokens · 0:0[1-9]$/.test(await browser().$('#log .working-label').getText()),
    { timeout: 10000, timeoutMsg: 'Expected the step, what it does, its tokens and a running clock' });
  await announced('Deep work, step 1');
  assert.equal(await browser().$('#deep-work').isEnabled(), false, 'a running turn keeps what it began with');
  await browser().saveScreenshot(resolve(artifacts, `${scenario}-deep-work.png`));
  await click('#stop-task'); await idle();
  await textIncludes('#log', 'Stopped by you');
  assert.equal((await currentTask()).retryable, true);

  assert.equal(await pressed(), 'true', 'stays on until it is switched off');
  await writeFile(resolve(dir, 'deep-go-on'), 'think no longer');
  await send('Dig deep');
  await textIncludes('#log', 'Dug it out: 42.');
  await click('#deep-work');
  assert.equal(await pressed(), 'false');
  await send('Say something short.');
  await textIncludes('#log', 'We can continue with: Say something short.');
});

async function chooseAbility(id: string) {
  await browser().execute((id) => {
    const select = document.querySelector<HTMLSelectElement>('#ability');
    if (!select || select.disabled) throw new Error('The ability picker is not available');
    select.value = id;
    select.dispatchEvent(new Event('change', { bubbles: true }));
  }, id);
}

// Programming (docs RFC-004, Sec. 5) with PR3's own tools, copy, box and check; only the
// model is scripted. The box is macOS's own.
test('Programming works on a copy, and the user applies, undoes or discards the changes', { timeout: 180000, skip: process.platform !== 'darwin' }, async () => {
  const mine = resolve(dir, 'project');
  const code = (word: string) => `pub fn greeting() -> &'static str {\n    "${word}"\n}\n`;
  const saved = () => readFile(resolve(mine, 'src/lib.rs'), 'utf8');
  await mkdir(resolve(mine, 'src'), { recursive: true });
  await mkdir(resolve(mine, 'tests'));
  await writeFile(resolve(mine, 'Cargo.toml'), '[package]\nname = "greeting"\nversion = "0.1.0"\nedition = "2024"\n');
  await writeFile(resolve(mine, 'src/lib.rs'), code('Helo'));
  await writeFile(resolve(mine, 'tests/greeting.rs'), '#[test]\nfn greets() {\n    if greeting::greeting() == "Wait" {\n        std::thread::sleep(std::time::Duration::from_secs(120));\n    }\n    assert_eq!(greeting::greeting(), "Hello");\n}\n');
  await writeFile(resolve(mine, '.env'), 'TOKEN=not-for-pr3\n');
  const guide = 'Work on the project.\n';
  const revision = '0123456789abcdef0123456789abcdef01234567';
  const server = createHttpServer((_, response) => { response.end(guide); });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const address = server.address();
  assert.ok(address && typeof address !== 'string');
  const card = '#log .project-changes';
  const shot = async (name: string) => { await browser().saveScreenshot(resolve(artifacts, `project-${name}.png`)); };
  const result = async () => (await browser().$$('#log .runtime-result').map(r => r.getText())).at(-1) ?? '';
  try {
    await stop();
    await writeFile(resolve(dir, 'offered-abilities.json'), JSON.stringify({
      home: `http://127.0.0.1:${address.port}`,
      offered: { programming: {
        name: 'Programming', about: 'Changes a program and tests it.', version: 1, needs: { device: 'mac' },
        permissions: ['workspace.read', 'workspace.write', 'program.run'],
        tools: ['list_files', 'search_files', 'read_file', 'replace_text', 'write_file', 'delete_file', 'run_check'], check: 'run_check',
        guide: { revision, file: 'programming.md', size: guide.length, sha256: createHash('sha256').update(guide).digest('hex') },
      } },
    }));
    await launch();
    await settings('abilities');
    await textIncludes('#abilities', 'Mac only');
    await press('#abilities button', 'Download');
    await textIncludes('#abilities', 'Version 1 on this device');
    await click('#settings-close');
    await chooseAbility('programming');

    // Without a folder nothing is sent: PR3 asks for one and keeps the draft.
    await browser().$('#text').setValue('Set the greeting to Hello');
    await click('#composer button[type=submit]');
    await textIncludes('#project-folder', 'project');
    assert.equal(await browser().$('#text').getValue(), 'Set the greeting to Hello');
    await shot('chosen');
    await click('#composer button[type=submit]');
    await browser().$(card).waitForDisplayed({ timeout: 90000 });
    await idle();
    assert.match(await result(), /Checked: the project’s check passed/);
    await textIncludes('#log', 'Changed'); // the steps are told in words
    await textIncludes(card, '1 file changed in PR3’s copy');
    await textIncludes(card, 'Not given to PR3 (1)');
    assert.equal(await saved(), code('Helo'), 'the folder waits for the user');
    await click(`${card} .project-change summary`);
    await textIncludes(`${card} .project-diff`, '"Hello"');
    await shot('changes');

    await press(`${card} button`, 'Apply to my folder');
    await textIncludes(card, 'PR3’s changes are in your folder.');
    assert.equal(await saved(), code('Hello'));
    await press(`${card} button`, 'Undo');
    await textIncludes(card, '1 file changed in PR3’s copy');
    assert.equal(await saved(), code('Helo'));

    // The chat keeps its copy and its changes over a restart.
    await stop(); await launch();
    await textIncludes(card, '1 file changed in PR3’s copy');
    await textIncludes('#project-folder', 'project');
    await press(`${card} button`, 'Apply to my folder');
    await textIncludes(card, 'PR3’s changes are in your folder.');
    assert.equal(await saved(), code('Hello'));

    // A check that fails is told by PR3's own record, whatever the model claims.
    await browser().$('#text').setValue('Set the greeting to Bye');
    await click('#composer button[type=submit]');
    await textIncludes(card, '1 file changed in PR3’s copy', 90000);
    await idle();
    assert.match(await result(), /the project’s check failed/);
    await shot('failed');
    await press(`${card} button`, 'Discard');
    await browser().$('#remove-item-dialog').waitForDisplayed();
    await click('#remove-item-action');
    await browser().waitUntil(async () => !(await browser().$(card).isExisting()) || (await browser().$(card).getText()).includes('are in your folder'), { timeout: 10000, timeoutMsg: 'The changes are still shown' });
    assert.equal(await saved(), code('Hello'));

    // Stop ends the project's program as well, not only PR3's answer.
    const running = () => execFileSync('/bin/ps', ['-axo', 'command'], { encoding: 'utf8' }).split('\n').filter(c => /\/greeting-[0-9a-f]+$/.test(c.trim()) && c.includes(dir)).length;
    await browser().$('#text').setValue('Set the greeting to Wait');
    await click('#composer button[type=submit]');
    await browser().waitUntil(async () => running() > 0, { timeout: 90000, interval: 100, timeoutMsg: 'The project\'s test did not start' });
    await click('#stop-task');
    await idle();
    await browser().waitUntil(async () => running() === 0, { timeout: 5000, timeoutMsg: 'The project\'s test is still running' });
    await textIncludes(card, '1 file changed in PR3’s copy');
    await shot('stopped');

    // And it ends with PR3, even when PR3 is killed.
    await browser().$('#text').setValue('Set the greeting to Wait once more, to Wait');
    await click('#composer button[type=submit]');
    await browser().waitUntil(async () => running() > 0, { timeout: 90000, interval: 100, timeoutMsg: 'The project\'s test did not start again' });
    await stop();
    for (let n = 0; n < 50 && running() > 0; n++) await pause(100);
    assert.equal(running(), 0, 'The project\'s test outlived PR3');
    await launch();
    await textIncludes(card, '1 file changed in PR3’s copy');

    // A file the user changed in the meantime is never written over.
    await browser().$('#text').setValue('Set the greeting to Servus');
    await click('#composer button[type=submit]');
    await textIncludes(card, '1 file changed in PR3’s copy', 90000);
    await idle();
    await writeFile(resolve(mine, 'src/lib.rs'), code('Mine'));
    await press(`${card} button`, 'Apply to my folder');
    await textIncludes(card, 'Nothing was written.');
    assert.equal(await saved(), code('Mine'));
    await shot('conflict');

    // With its chat, PR3's copy goes as well.
    assert.equal((await readdir(resolve(dir, 'copy'))).length, 1);
    await taskDetail();
    await press('#task-detail .danger', 'Delete');
    await browser().$('#delete-dialog').waitForDisplayed();
    await press('#delete-dialog button', 'Delete');
    await browser().waitUntil(async () => (await readdir(resolve(dir, 'copy'))).length === 0, { timeout: 10000, timeoutMsg: 'The copy is still there' });
    assert.equal(await saved(), code('Mine'));
  } finally {
    server.close();
  }
});

// An ability (docs RFC-004) from a real server on this computer: added, stopped, resumed,
// used, updated, killed in the middle and removed, with PR3's base as it was.
test('An ability is added, used, updated and removed, and survives a stop and a crash', { timeout: 120000 }, async () => {
  const revision = '0123456789abcdef0123456789abcdef01234567';
  const guides = { 1: 'Change the note, then call check_note.\n'.repeat(40), 2: 'Change the note. Check it with check_note before you answer.\n'.repeat(40) };
  const asked: { url: string; from: number }[] = [];
  let stall = 0; // Bytes the next answer sends before it goes silent.
  let silent: ServerResponse | undefined;
  const server = createHttpServer((request, response) => {
    const body = Object.entries(guides).find(([v]) => request.url === `/${revision}/ability/notes-${v}.md`)?.[1];
    const from = Number(/^bytes=(\d+)-$/.exec(request.headers.range ?? '')?.[1] ?? 0);
    asked.push({ url: request.url ?? '', from });
    if (body === undefined) { response.writeHead(404).end(); return; }
    const rest = body.slice(from);
    response.writeHead(from ? 206 : 200, {
      'content-length': rest.length, ...(from && { 'content-range': `bytes ${from}-${body.length - 1}/${body.length}` }),
    });
    if (stall) { response.write(rest.slice(0, stall)); stall = 0; silent = response; } else response.end(rest);
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  const address = server.address();
  assert.ok(address && typeof address !== 'string');
  const offer = (version: 1 | 2) => writeFile(resolve(dir, 'offered-abilities.json'), JSON.stringify({
    home: `http://127.0.0.1:${address.port}`,
    offered: { notes: {
      name: 'Notes', about: 'Changes a note and checks it.', version,
      permissions: ['workspace.read', 'workspace.write', ...(version === 2 ? ['program.run'] : [])],
      tools: ['change_note', 'check_note'], check: 'check_note',
      guide: { revision, file: `notes-${version}.md`, size: guides[version].length,
        sha256: createHash('sha256').update(guides[version]).digest('hex') },
    } },
  }));
  const choose = chooseAbility;
  // It works on a folder; the fixture answers the system's dialog with this one.
  await mkdir(resolve(dir, 'project'));
  await writeFile(resolve(dir, 'project', 'note.txt'), 'bread\n');
  const chosen = () => browser().$('#ability').getValue();
  const shot = async (name: string) => { await settingsAnimationDone(); await browser().saveScreenshot(resolve(artifacts, `ability-${name}.png`)); };
  const files = async () => (await readdir(resolve(dir, 'ability', 'notes')).catch(() => [])).sort();
  try {
    // PR3 offers none: nothing about abilities shows.
    await send('Remember that my cat is called Miso.');
    await click('#settings-button');
    assert.equal(await browser().$('[data-tab="abilities"]').isDisplayed(), false);
    assert.equal(await browser().$('#ability-picker').isDisplayed(), false);

    await stop(); await offer(1); await launch();
    assert.equal(await browser().$('#ability-picker').isDisplayed(), false, 'offered, but not on this device');
    await settings('abilities');
    await textIncludes('#abilities', 'Changes a note and checks it.');
    await textIncludes('#abilities', 'Change files in its own copy of that folder');
    await textIncludes('#abilities', '2 KB download');
    assert.equal(asked.length, 0, 'nothing is fetched before the user asks');
    await shot('offered');

    stall = 300;
    await press('#abilities button', 'Download');
    await textIncludes('#abilities', 'Downloading');
    await focusIs('#abilities button', 'Stop');
    await shot('downloading');
    await press('#abilities button', 'Stop');
    silent?.destroy();
    await textIncludes('#abilities', 'Resume');
    assert.equal((await browser().$('#abilities').getText()).includes('Stopped:'), false, 'the user stopped it');
    await press('#abilities button', 'Resume');
    await textIncludes('#abilities', 'Version 1 on this device');
    await announced('Notes is ready.');
    assert.deepEqual(asked.map(a => a.from), [0, 300]);
    await shot('installed');
    await click('#settings-close');

    // Chosen for this chat; it goes with none of the other choices.
    await browser().$('#ability-picker').waitForDisplayed();
    assert.equal(await chosen(), '', 'never chosen by itself');
    await click('#deep-work');
    await choose('notes');
    assert.equal(await browser().$('#deep-work').getAttribute('aria-pressed'), 'false');
    for (const other of ['#deep-work', '#attach-file', '#research-online']) assert.equal(await browser().$(other).isEnabled(), false, other);
    await shot('composer');
    await click('#tasks-button'); await click('#new-thread');
    assert.equal(await chosen(), '', 'a new thread starts without one');
    await choose('notes');
    await textIncludes('#project-folder', 'Choose folder');
    await click('#project-folder');
    await textIncludes('#project-folder', 'project');
    await send('Change my note');
    await textIncludes('#log', 'Used Notes, version 1.');
    await textIncludes('#log .runtime-result', 'Checked: check_note passed');
    await shot('answer');
    // The narrowest window: nothing is cut off, and there is room to start writing.
    await browser().setWindowSize(360, 700);
    await browser().waitUntil(() => browser().execute(() => innerWidth <= 380), { timeout: 5000, timeoutMsg: 'The window did not become narrow' });
    for (const id of ['notes', '']) {
      await choose(id);
      const narrow = await browser().execute(() => {
        const box = (selector: string) => document.querySelector(selector)?.getBoundingClientRect() ?? new DOMRect();
        const send = box('#composer button[type=submit]'), picker = box('#ability-picker');
        return { page: document.documentElement.scrollWidth - innerWidth, line: Math.abs(send.bottom - picker.bottom), text: box('#text').width, picker: picker.height };
      });
      await shot(id ? 'narrow' : 'narrow-none');
      assert.ok(narrow.page <= 0 && narrow.line < 8 && narrow.text >= 200 && narrow.picker >= 40, JSON.stringify(narrow));
    }
    await choose('notes');
    await browser().setWindowSize(760, 780);
    await send('Change it again and skip the check');
    const results = async () => browser().$$('#log .runtime-result').map(r => r.getText());
    assert.match((await results()).at(-1) ?? '', /Not checked: check_note did not run/);

    // The chat keeps its ability and its records over a restart, here with a new version.
    await stop(); await offer(2); await launch();
    const kept = () => browser().waitUntil(async () => (await chosen()) === 'notes', { timeout: 10000, timeoutMsg: 'The chat lost its ability' });
    await kept();
    await browser().execute(() => { document.documentElement.dataset.beforeReload = 'yes'; setTimeout(() => location.reload(), 50); });
    await browser().waitUntil(() => browser().execute(() => !document.documentElement.dataset.beforeReload));
    await kept();
    assert.match((await results()).at(-1) ?? '', /Not checked: check_note did not run/);
    await settings('abilities');
    await textIncludes('#abilities', 'Version 2 available');
    await textIncludes('#abilities', 'New: Run programs on this device, without network access');
    await shot('update');

    // The app dies in the middle of the update: version 1 works, and the rest follows.
    stall = 500;
    await press('#abilities button', 'Allow and update');
    await textIncludes('#abilities', 'Downloading');
    await stop();
    silent?.destroy();
    await launch();
    await settings('abilities');
    await textIncludes('#abilities', 'Version 1 on this device');
    await click('#settings-close');
    await send('Change my note');
    assert.match((await results()).at(-1) ?? '', /Checked: check_note passed/);
    await settings('abilities');
    await press('#abilities button', 'Resume');
    await textIncludes('#abilities', 'Version 2 on this device');
    assert.equal(asked.at(-1)?.from, 500);
    assert.equal((await files()).length, 2, 'the old guide is gone');

    // The chat still has it with the new version, and a new thread does not.
    await click('#settings-close');
    await browser().waitUntil(async () => (await chosen()) === 'notes', { timeout: 10000, timeoutMsg: 'The updated ability is not chosen again' });
    const used = (await currentTask()).id;
    await click('#tasks-button'); await click('#new-thread');
    assert.equal(await chosen(), '');
    await settings('abilities');

    // Without it: PR3 as it was.
    await press('#abilities button', 'Remove');
    await browser().$('#remove-item-dialog').waitForDisplayed();
    await shot('remove');
    await click('#remove-item-action');
    await textIncludes('#abilities', '2 KB download');
    assert.deepEqual(await files(), []);
    await click('#settings-close');
    assert.equal(await browser().$('#ability-picker').isDisplayed(), false);
    await send('Say something short.');
    await textIncludes('#log', 'We can continue with: Say something short.');
    assert.equal(await browser().$('#project-folder').isDisplayed(), false);
    // The chat that used it is still whole, and goes on without it.
    await click('#tasks-button'); await click(`#history-list [data-task="${used}"]`);
    await browser().waitUntil(() => browser().execute(() => document.body.innerText.includes('Used Notes, version 1.')), { timeout: 10000, timeoutMsg: 'The old chat lost its record' });
    await press('button', 'Follow up');
    await send('And without it?');
    await textIncludes('#log', 'We can continue with: And without it?');
    await settings('memory');
    await textIncludes('#memory', 'Miso');
  } finally {
    silent?.destroy();
    server.close();
  }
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
  assert.equal(await browser().$$('#memory h3').length, 0);
  await stop(); await launch();
  assert.deepEqual(await invoke('list_memories'), []);
});

// File selection is a fixture; change -> FileReader -> real import IPC -> encrypted
// library is the production path. OS picker UI is covered by device testing.
async function searchFiles(query: string) {
  await savedFiles();
  await browser().$('[aria-label="Search documents"]').setValue(query);
  await click('#documents button=Search');
}
async function selectFile(name: string) {
  await searchFiles(name);
  await click(`[aria-label="Select ${name}"]`);
}

async function addDocument(name: string, contents: string | Uint8Array) {
  await savedFiles();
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
  const actions = '#log .msg.assistant .message-actions';
  const prompt = 'Hello. ' + 'Here is another sentence. '.repeat(48) + 'End of the long message.';
  await send(prompt);
  await textIncludes('#log .msg.assistant', 'End of the long message.');
  await browser().$(footer).waitForExist();
  const elapsed = await browser().$(footer).getText();
  assert.match(elapsed, /^Answered in \d+(?:\.\d+)? (?:ms|s)$/);
  assert.equal(await browser().$('#log .msg.user .response-time').isExisting(), false);
  assert.equal(await browser().$(actions + ' [aria-label="Copy message"]').isExisting(), true);
  assert.equal(await browser().$(actions + ' [aria-label="Read aloud"]').isExisting(), true);
  assert.equal(await browser().$('#log .msg.user .message-actions').isExisting(), false);
  assert.equal(await browser().$('dialog[open]').isExisting(), false);
  await stop(); await launch();
  await browser().$(footer).waitForExist();
  assert.equal(await browser().$(footer).getText(), elapsed);
  assert.equal((await browser().$$(actions + ' button')).length, 2);
});

test('read aloud streams the call voice, interrupts a spoken reply and leaves future replies enabled', {
  skip: !process.env.PR3_E2E_REAL_CALL, timeout: 90000,
}, async () => {
  // Observe the real PCM at the speaker boundary but keep the test silent.
  await browser().execute(() => {
    const start = AudioBufferSourceNode.prototype.start;
    const readers = new Set<BaseAudioContext>();
    AudioBufferSourceNode.prototype.start = function (when?: number) {
      this.disconnect();
      if (this.buffer?.sampleRate === 24000 && this.buffer.getChannelData(0).some(x => Math.abs(x) > 0.01)) {
        readers.add(this.context);
        document.body.dataset.readers = String(readers.size);
        if ([...readers].some(c => c !== this.context && c.state !== 'closed')) {
          document.body.dataset.overlap = 'yes';
        }
      }
      start.call(this, when);
    };
  });
  await send('The train leaves in the morning. The station is near the river.');
  await settings('voice');
  if (await browser().$('#voice-switch').getAttribute('aria-pressed') !== 'true') await click('#voice-switch');
  await click('#settings-close');
  await send('The next bus leaves this afternoon. There are several stops before it reaches the city.');
  const streams = (n: number) => browser().$(`body[data-readers="${n}"]`).waitForExist({ timeout: 30000 });
  await streams(1);
  const play = '#log .message-actions [aria-label="Read aloud"]';
  const stopReading = '#log .message-actions [aria-label="Stop reading"]';
  await browser().$$(play)[0]!.click();
  await streams(2);
  await click(stopReading);
  await browser().$(stopReading).waitForExist({ reverse: true });
  await send('The train arrived.');
  await streams(3);
  assert.equal(await browser().$('body[data-overlap]').isExisting(), false);
  assert.equal(await browser().$('#call-screen').isDisplayed(), false);
});

test('without the call model a speaker tap replaces automatic device speech with the selected message', {
  skip: !!process.env.PR3_E2E_REAL_CALL, timeout: 30000,
}, async () => {
  await send('The train leaves tomorrow.');
  await settings('voice');
  if (await browser().$('#voice-switch').getAttribute('aria-pressed') !== 'true') await click('#voice-switch');
  await click('#settings-close');
  await send('Tell me three things');
  await spokenIncludes('said: Calls work both ways. You can talk while I answer. Say goodbye when you are done.');
  await browser().$$('#log .message-actions [aria-label="Read aloud"]')[0]!.click();
  await spokenIncludes('[stopped]');
  await spokenIncludes('said: We can continue with: The train leaves tomorrow.');
  await click('#log .message-actions [aria-label="Stop reading"]');
  await spokenIncludes('[stopped]', 2);
});

test('multi-chunk PDF can be stopped and retried with searchable OCR page numbers', { timeout: 90000 }, async () => {
  const fixture = (await readFile(resolve('../../crate/pr3-pdf/tests/mixed.pdf'))).toString('base64');
  const attach = () => browser().execute((encoded: string) => {
    const pdf = atob(encoded);
    const trailer = pdf.lastIndexOf('startxref');
    const bytes = Uint8Array.from(pdf, c => c.charCodeAt(0));
    const field = document.querySelector<HTMLInputElement>('#attachment-picker')!;
    const data = new DataTransfer();
    // Keep xref offsets intact while exercising a phone-sized upload.
    data.items.add(new File([bytes.slice(0, trailer), ' '.repeat(17 * 1024 * 1024),
      bytes.slice(trailer)], 'scan.pdf', {type: 'application/pdf'}));
    field.files = data.files;
    field.dispatchEvent(new Event('change', {bubbles: true}));
    return document.querySelector('#attach-status')!.textContent;
  }, fixture);
  assert.equal(await attach(), 'Preparing data');
  await click('#stop-task');
  await idle();
  assert.equal((await invoke('list_documents')).length, 0);
  await attach();
  await textIncludes('#attachments', 'scan.pdf', 60000);
  await idle();
  assert.equal((await invoke('list_documents')).length, 1);
  await searchFiles('Asset');
  await textIncludes('#documents .document-passage', 'page 3');
  await textIncludes('#documents .document-passage', 'Amount');
});

test('native PDF and Word imports retain page and table citations across restart', { timeout: 90000 }, async () => {
  await addDocument('archive.pdf', await readFile(resolve('test/fixtures/documents/archive.pdf')));
  await addDocument('inventory.docx', await readFile(resolve('test/fixtures/documents/inventory.docx')));
  await stop(); await launch(); await savedFiles();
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
  await textIncludes('#log .msg.assistant', 'The permit code is JN-371.');
  await textIncludes('#log .msg.assistant .chat-source summary', 'View source 1');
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
  await click('#tasks-button');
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
  assert.equal(citations.length, 2, 'both the original and the follow-up should cite the sources');
  const citation = citations[citations.length - 1]!;
  await citation.click();
  await textIncludes('#log .chat-source[open] .source-body', 'Beta price is 40.');
  await citation.click();
  await savedFiles();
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

test('sending locks the chosen sources before checking for task commands', async () => {
  await sources();
  const state = await browser().execute(() => {
    const send = document.querySelector<HTMLButtonElement>('#composer button[type=submit]')!;
    const online = document.querySelector<HTMLInputElement>('#research-online')!;
    const field = document.querySelector<HTMLTextAreaElement>('#text')!;
    field.value = 'Hello';
    send.click();
    online.click();
    field.value = 'Next draft';
    send.click();
    return [online.checked, send.disabled, field.value];
  });
  assert.deepEqual(state, [false, true, 'Next draft']);
  await textIncludes('#log', 'We can continue with: Hello');
  await idle();
  assert.equal((await browser().$$('#log .msg.user')).length, 1);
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
  await textIncludes('#web', 'Search sends your topic');
  assert.equal(await browser().$('#web .settings-help').getProperty('open'), false);
  await click('#web .settings-help summary');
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
  await textIncludes('#web', 'Without a key, only local files');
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
  await textIncludes('#web', 'Without a key, only local files');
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
  await stop(); await launch(); await savedFiles();
  await selectFile('first.pdf'); await selectFile('copy.pdf');
  await browser().$('[aria-label="Search documents"]').setValue('What are these?');
  await click('#documents button=Ask PR3'); await idle();
  const titles = await browser().$('#log .msg.assistant').getText();
  assert.match(titles, /first\.pdf/); assert.match(titles, /copy\.pdf/);
  assert.match(titles, /Cardholder dispute form/); assert.doesNotMatch(titles, /revision\.pdf|charge slip/);
  await send('Are these identical?'); await textIncludes('#log', 'byte-for-byte duplicates');
  await send('What should I attach?'); await textIncludes('#log', 'Attach the charge slip and the marked statement.');
  assert.match(await browser().$('#log').getText(), /page 2/);
  await savedFiles();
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
async function microphone(kind: 'pointerdown' | 'pointerup' | 'pointercancel', pointerId = 1) {
  // Synthetic events can hit a hidden control before native speech discovery.
  // Begin the hold only once a user could press the button.
  if (kind === 'pointerdown') await browser().$('#talk').waitForClickable({ timeout: 10000 });
  await browser().execute((kind, pointerId) => {
    document.querySelector('#talk')!.dispatchEvent(new PointerEvent(kind, {
      pointerId, isPrimary: true, pointerType: 'touch', bubbles: true, cancelable: true,
    }));
  }, kind, pointerId);
}

test('removing a workbook while recording cannot send its question to chat', async () => {
  await browser().execute(() => {
    const field = document.querySelector<HTMLInputElement>('#attachment-picker')!;
    const data = new DataTransfer();
    data.items.add(new File(['fixture'], 'private.xlsx'));
    field.files = data.files;
    field.dispatchEvent(new Event('change', { bubbles: true }));
  });
  await browser().$('#workbook-attachment button').waitForDisplayed();
  await microphone('pointerdown');
  await spokenIncludes('[listening]');
  await say('Confidential worksheet question');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()) === 'Confidential worksheet question');
  await click('#workbook-attachment button');
  await microphone('pointerup');
  await idle();
  assert.equal(await browser().$('#text').getValue(), '');
  assert.equal((await invoke('list_tasks')).length, 0);
  assert.equal((await browser().$$('#log .msg.user')).length, 0);
});

test('hold to talk waits through pauses, sends once on release and leaves the microphone closed', { timeout: 45000 }, async () => {
  await browser().$('#text').setValue('unsent draft');
  await microphone('pointerdown');
  await spokenIncludes('[listening]');
  await say('Tell me three things');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()) === 'Tell me three things');
  await browser().pause(1550);
  assert.equal((await browser().$$('#log .msg.user')).length, 0);
  assert.equal(await browser().$('#talk').getAttribute('aria-pressed'), 'true', 'the hold ended during the pause');
  await microphone('pointerup', 2);
  assert.equal(await browser().$('#talk').getAttribute('aria-pressed'), 'true', 'a different pointer ended the hold');
  await microphone('pointerup');
  await microphone('pointerup');
  await textIncludes('#log', 'Say goodbye when you are done.');
  await idle();
  assert.equal(await browser().$('#text').getValue(), 'unsent draft');
  assert.equal((await browser().$$('#log .msg.user')).length, 1);
  assert.equal((await spokenLines()).filter(line => line === '[listening]').length, 1);
  assert.ok(!(await spokenLines()).includes('[call]'));
  assert.equal(await browser().$('#talk').getAttribute('aria-pressed'), 'false');
});

test('cancel drops a voice note and a keyboard hold can use chat tools immediately afterwards', async () => {
  await microphone('pointerdown');
  await spokenIncludes('[listening]');
  await say('discard this');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()) === 'discard this');
  await microphone('pointercancel');
  await idle();
  assert.equal((await browser().$$('#log .msg.user')).length, 0);
  const key = (kind: string) => browser().execute((kind) => {
    const mic = document.querySelector<HTMLButtonElement>('#talk')!;
    mic.focus();
    mic.dispatchEvent(new KeyboardEvent(kind, { key: ' ', bubbles: true }));
  }, kind);
  await key('keydown');
  await spokenIncludes('[listening]', 2);
  await say('121 + 34');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()) === '121 + 34');
  await key('keyup');
  await textIncludes('#log', '155');
  await idle();
  assert.equal((await browser().$$('#log .msg.user')).length, 1);
});

// Picks `value` in a select as a user does: the change event follows.
async function choose(selector: string, value: string) {
  await browser().execute((selector, value) => {
    const select = document.querySelector<HTMLSelectElement>(selector)!;
    select.value = value;
    select.dispatchEvent(new Event('change'));
  }, selector, value);
}
// Adds or removes a voice language in the list Settings opens for that. The row stays
// where it is, with the focus, and offers the opposite.
async function changeLanguage(action: 'Add' | 'Remove', tag: string) {
  const list = await browser().$('#voice-language-edit');
  if (await list.getAttribute('open') === null) await click('#voice-language-edit > summary');
  const button = `#voice-language-choices [data-tag="${tag}"] button`;
  await browser().waitUntil(async () => await browser().$(button).isExisting() && await browser().$(button).getText() === action,
    { timeout: 10000, timeoutMsg: `Expected ${action} beside ${tag}` });
  // WebDriver's scroll helper waits for animation frames. An occluded
  // WKWebView can suspend those frames, stalling every language change.
  await browser().execute(selector => {
    document.querySelector(selector)?.scrollIntoView({ block: 'center', behavior: 'instant' });
  }, button);
  await click(button);
  const opposite = action === 'Add' ? 'Remove' : 'Add';
  await browser().waitUntil(() => browser().execute((selector, label) => {
    const button = document.querySelector(selector);
    return button?.textContent === label && document.activeElement === button;
  }, button, opposite), { timeout: 10000, timeoutMsg: `Expected ${opposite} beside ${tag}` });
}
// Remove other voice languages and select English through Settings.
async function onlyEnglish() {
  await browser().execute(() => {
    for (const button of document.querySelectorAll<HTMLButtonElement>('#voice-language-choices button')) {
      const label = button.getAttribute('aria-label') ?? '';
      if (label.startsWith('Remove') && !label.includes('English')) button.click();
    }
  });
  await browser().waitUntil(() => browser().execute(() => {
    const kept = Array.from(document.querySelectorAll('#voice-language-choices button')).filter(b => b.textContent === 'Remove');
    return kept.length === 1 && kept[0]!.getAttribute('aria-label')!.includes('English');
  }), { timeout: 10000, timeoutMsg: 'Expected English alone among the voice languages' });
  await choose('#voice-language select', 'en-US');
  await defaultLanguage('en-US');
}
async function defaultLanguage(tag: string) {
  await browser().waitUntil(async () => (await browser().$('#voice-language select').getValue()) === tag,
    { timeout: 10000, timeoutMsg: 'The default language did not become ' + tag });
}
// The languages to choose the default from.
async function defaultChoices(): Promise<string[]> {
  return browser().execute(() => Array.from(document.querySelectorAll<HTMLOptionElement>('#voice-language select option')).map(o => o.value));
}
async function switchLabel(): Promise<{ hidden: boolean; text: string }> {
  return browser().execute(() => {
    const button = document.querySelector<HTMLButtonElement>('#voice-language-switch')!;
    return { hidden: button.hasAttribute('hidden'), text: button.textContent ?? '' };
  });
}

test('the speech pack: downloaded when asked, it hears Urdu, which this device does not, until removed', { timeout: 60000 }, async () => {
  await settings('voice');
  await onlyEnglish();
  assert.equal(await browser().$('#speech-pack').isDisplayed(), false, 'English needs no speech pack');

  // Urdu is spoken here but not heard; the pack, not here yet, would hear it.
  await changeLanguage('Add', 'ur-PK');
  assert.deepEqual(await defaultChoices(), ['en-US', 'ur-PK']);
  await choose('#voice-language select', 'ur-PK');
  await textIncludes('#voice-language-note', 'Download the speech pack below');
  await textIncludes('#speech-pack', '34 MB download');

  // Once downloaded, it hears Urdu, and PR3 can listen in it.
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
  await textIncludes('#speech-pack', '34 MB download');
  await click('#speech-pack button=Download');
  await textIncludes('#speech-pack', 'On this device · 34 MB');
  await browser().waitUntil(async () => !(await browser().$('#voice-language-note').isDisplayed()), { timeout: 10000, timeoutMsg: 'PR3 did not listen in Urdu' });
  await defaultLanguage('ur-PK');

  // The on-device pack flushes speech when the user releases the mic.
  await click('#settings-close');
  await microphone('pointerdown');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()).includes('سلام'), { timeout: 15000 });
  await microphone('pointerup');
  await textIncludes('#log', 'سلام، آج موسم کیسا ہے؟', 15000);
  await idle();
  assert.equal(await browser().$('#talk').getAttribute('aria-pressed'), 'false');

  // Another language it hears takes a file of its own, and only that is fetched.
  await settings('voice');
  await changeLanguage('Add', 'ar');
  await textIncludes('#speech-pack', 'On this device · 34 MB. 31 MB more for Arabic');
  await click('#speech-pack button=Download');
  await textIncludes('#speech-pack', 'On this device · 65 MB');
  assert.deepEqual(await defaultChoices(), ['en-US', 'ur-PK', 'ar']);
  await changeLanguage('Remove', 'ar');
  assert.deepEqual(await defaultChoices(), ['en-US', 'ur-PK']);

  // Removed, Urdu is heard no more.
  await click('#speech-pack button=Remove');
  await textIncludes('#remove-item-dialog', 'Remove the speech pack?');
  await click('#remove-item-action');
  await textIncludes('#speech-pack', '34 MB download');
  await textIncludes('#voice-language-note', 'Download the speech pack below');
  await onlyEnglish();
  assert.equal(await browser().$('#speech-pack').isDisplayed(), false);
  // The last language stays.
  assert.equal(await browser().$('#voice-language-choices [data-tag="en-US"] button').isEnabled(), false);
  await click('#settings-close');
});

async function scriptedCall(heard: string) {
  await writeFile(resolve(dir, 'call-heard.txt'), heard);
  await click('#call');
  await click('#calls button=Download');
  await textIncludes('#calls', 'On this device · 1.6 GB');
  await click('#settings-close');
  await click('#call');
}

// The call starts in Listening and publishes the caption before playback ends.
// Check both in one WebView snapshot so only the return to Listening can pass.
async function completedCallReply(expected: string) {
  await browser().waitUntil(() => browser().execute((expected: string) => {
    const screen = document.querySelector('#call-screen:not([hidden])');
    const caption = screen?.querySelector<HTMLElement>('#call-caption');
    const state = screen?.querySelector<HTMLElement>('#call-state');
    return caption?.checkVisibility() && caption.innerText.includes(expected) && state?.innerText === 'Listening';
  }, expected), { timeout: 15000, timeoutMsg: `Expected the call to finish speaking "${expected}" and resume listening` });
}

test('a reloaded WebView releases the old microphone and can call again', { timeout: 60000 }, async () => {
  await scriptedCall('Hi, how are you?');
  await textIncludes('#call-state', 'Listening', 15000);
  await browser().execute(() => {
    document.documentElement.dataset.beforeReload = 'yes';
    setTimeout(() => location.reload(), 50);
  });
  await browser().waitUntil(() => browser().execute(() =>
    !document.documentElement.dataset.beforeReload && !!document.querySelector('#call:enabled')
  ));
  await click('#call');
  await textIncludes('#call-state', 'Listening', 15000);
  await click('#call-end');
  await idle();
});

test('document search from a released note carries its verified sources into a call', { timeout: 60000 }, async () => {
  await addDocument('alpha.md', 'Alpha price is 25.');
  await addDocument('beta.md', 'Beta price is 40.');
  await click('#tasks-button');
  await microphone('pointerdown');
  await spokenIncludes('[listening]');
  await say('Compare these documents');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()) === 'Compare these documents');
  await microphone('pointerup');
  await textIncludes('#log', 'Research findings');
  await idle();
  const id = (await currentTask()).id;
  await scriptedCall('Continue with the saved sources');
  await completedCallReply('Beta price is 40.');
  assert.doesNotMatch(await browser().$('#call-caption').getText(), /document:|research:|INVENTED|sent your files/);
  await click('#call-end');
  await idle();
  assert.equal((await currentTask()).id, id);
  const citations = await browser().$('#log').$$('summary=View source 2');
  assert.equal(citations.length, 2);
  await citations[1]!.click();
  await textIncludes('#log .chat-source[open] .source-body', 'Beta price is 40.');
});

test('social speech gets one compact response in a note and a call, with follow-ups in the same chat', {timeout: 60000}, async () => {
  await microphone('pointerdown');
  await spokenIncludes('[listening]');
  await say('Hi, how are you?');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()) === 'Hi, how are you?');
  await microphone('pointerup');
  await textIncludes('#log', 'Short spoken reply to Hi, how are you?');
  await idle();
  const id = (await currentTask()).id;
  await scriptedCall('How are you doing today?');
  await completedCallReply('Short spoken reply to How are you doing today?');
  await click('#call-end');
  await idle();
  await send('121 + 34');
  await textIncludes('#log', '155');
  assert.equal((await currentTask()).id, id);
  assert.equal((await browser().$$('#log .msg.user')).length, 3);
  assert.equal((await browser().$$('#log .msg.assistant')).length, 3);
});

test('a hands-free turn uses the same calculator and thread as a released note', async () => {
  await microphone('pointerdown');
  await spokenIncludes('[listening]');
  await say('121 + 34');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()) === '121 + 34');
  await microphone('pointerup');
  await textIncludes('#log', '155');
  await idle();
  const id = (await currentTask())!.id;
  await scriptedCall('241 + 68');
  await completedCallReply('309');
  await click('#call-end');
  await idle();
  const task = await currentTask();
  assert.equal(task!.id, id);
  const history = JSON.stringify(task);
  assert.ok(history.includes('155') && history.includes('309'), history);
  assert.equal((await browser().$$('#log .msg.user')).length, 2);
  assert.equal((await browser().$$('#log .msg.assistant')).length, 2);
});

test('memories saved through either voice input are marked as spoken', async () => {
  await microphone('pointerdown');
  await spokenIncludes('[listening]');
  await say('Remember that my bicycle is purple.');
  await browser().waitUntil(async () => (await browser().$('#text').getValue()).includes('purple'));
  await microphone('pointerup');
  await textIncludes('#log', 'Saved to memory');
  await idle();
  await scriptedCall('Remember that I enjoy hiking.');
  await completedCallReply('Saved to memory');
  await click('#call-end');
  await idle();
  const saved = await invoke('list_memories') as {source: string; spoken: boolean}[];
  assert.equal(saved.length, 2);
  assert.ok(saved.every(m => m.spoken && m.source.startsWith('Remember that')), JSON.stringify(saved));
});

test('a call: the model downloaded in Settings, the call screen hears the user, answers in the chosen language and voice, and keeps the exchange in the chat', { timeout: 90000 }, async () => {
  // Before the model is here, the call button leads to it.
  await click('#call');
  assert.ok(await browser().$('#calls').isDisplayed(), 'the call button opens Calls in Settings');
  await textIncludes('#calls', '1.6 GB download');
  assert.doesNotMatch(await browser().$('#voice').getText(), /licen[cs]e|commercial use/i);
  await settings('licences');
  await textIncludes('#licences', 'CC BY-SA 4.0');
  await textIncludes('#licences', 'Robert Knight');
  await click('#licences > button:nth-of-type(1)');
  await textIncludes('#licence-dialog', 'Grant of Copyright License');
  await click('#licence-dialog button=Close');
  await click('#licences > button:nth-of-type(2)');
  await textIncludes('#licence-dialog', 'Commercial Use Limitation');
  await click('#licence-dialog button=Close');
  await click('#licences > button:nth-of-type(3)');
  await textIncludes('#licence-dialog', 'Silero Team');
  await click('#licence-dialog button=Close');
  await settings('voice');
  await click('#calls button=Download');
  await textIncludes('#calls', 'On this device · 1.6 GB');
  await choose('#call-voice', 'male');
  // Calls are in the default language. This device neither hears nor speaks Arabic, but
  // calls do, and hear it better with the speech pack.
  await onlyEnglish();
  await changeLanguage('Add', 'ar');
  await choose('#voice-language select', 'ar');
  await textIncludes('#speech-pack', '33 MB download');
  await changeLanguage('Remove', 'ar');
  await defaultLanguage('en-US');
  assert.equal(await browser().$('#speech-pack').isDisplayed(), false);
  // Calls do not speak Urdu, and Settings says what they do instead.
  await changeLanguage('Add', 'ur-PK');
  await choose('#voice-language select', 'ur-PK');
  await textIncludes('#voice-language-note', 'Calls do not speak Urdu');
  await changeLanguage('Add', 'de-DE');
  await choose('#voice-language select', 'de-DE');
  // Added, but its files are not downloaded.
  await changeLanguage('Add', 'ar');
  await textIncludes('#speech-pack', 'MB download');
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
          const light = document.querySelector('.call-wave')!;
          state.dataset.light = getComputedStyle(light).animationName;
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
  await textIncludes('#log', 'Try a quick vegetable pasta.');
  await completedCallReply('Try a quick vegetable pasta.');
  assert.equal(await browser().$('#call-state').getAttribute('data-before-speech'), 'Thinking');
  assert.equal((await readFile(resolve(dir, 'call-voice.txt'), 'utf8')), 'de, male');
  const motion = await browser().execute(() => matchMedia('(prefers-reduced-motion: no-preference)').matches);
  assert.equal(await browser().$('#call-state').getAttribute('data-light'), motion ? 'call-light' : 'none');
  assert.equal(await browser().execute(() => getComputedStyle(document.querySelector('.call-wave')!).animationName), 'none');
  assert.equal(await browser().$('#call-state .matrix-rain').isExisting(), false);
  // Typing waits until the call ends.
  assert.equal(await browser().$('#composer button[type=submit]').isEnabled(), false);

  // Desktop has no earpiece. Playback mute leaves the microphone and captions on.
  const micMuted = async (on: boolean) => browser().waitUntil(
    async () => (await browser().$('#call-mute').getAttribute('aria-pressed')) === String(on),
    { timeout: 5000, timeoutMsg: 'Microphone mute did not reach ' + on },
  );
  assert.equal((await browser().$$('#call-output option')).length, 2);
  await textIncludes('#call-output-label', 'Speaker');
  await choose('#call-output', 'mute');
  await textIncludes('#call-output-label', 'Mute');
  await micMuted(false);
  await textIncludes('#call-state', 'Listening');
  await textIncludes('#call-caption', 'Try a quick vegetable pasta.');
  // Muted, PR3 hears nothing; the chat stays reachable while the call goes on.
  await click('#call-mute');
  await micMuted(true);
  await textIncludes('#call-mute-label', 'Unmute mic');
  await textIncludes('#call-state', 'Mic muted');
  await click('#call-minimize');
  assert.equal(await browser().$('#call-screen').isDisplayed(), false);
  await textIncludes('#call-return', 'Call with PR3');
  assert.equal(await browser().$('#new-thread').isEnabled(), false);
  await click('#call-return');
  assert.ok(await browser().$('#call-screen').isDisplayed());
  await textIncludes('#call-output-label', 'Mute');
  await choose('#call-output', 'speaker');
  await textIncludes('#call-output-label', 'Speaker');
  await micMuted(true);
  await click('#call-mute');
  await micMuted(false);
  await textIncludes('#call-mute-label', 'Mute mic');
  await textIncludes('#call-state', 'Listening');

  // Another language, picked in the call: only those of the user's whose files are here.
  const offered = () => browser().execute(() => Array.from(document.querySelectorAll<HTMLOptionElement>('#call-language option')).map(o => [o.value, o.disabled]));
  assert.equal(await browser().$('#call-language-label').getText(), 'German');
  assert.deepEqual(await offered(), [['en', false], ['de', false]]);
  // Downloaded during the call, Arabic joins them, and Urdu, which calls do not speak, is named.
  await click('#call-minimize');
  await settings('voice');
  await click('#speech-pack button=Download');
  await textIncludes('#speech-pack', 'On this device', 15000);
  await click('#settings-close');
  await click('#call-return');
  assert.deepEqual(await offered(), [['en', false], ['de', false], ['ar', false], ['ur-PK', true]]);
  await choose('#call-language', 'ar');
  await browser().waitUntil(async () => (await readFile(resolve(dir, 'call-voice.txt'), 'utf8')) === 'ar, male',
    { timeout: 10000, timeoutMsg: 'The call did not go on in Arabic' });
  await browser().$('#call-language').waitForEnabled();
  assert.equal(await browser().$('#call-language-label').getText(), 'Arabic');
  // The same call goes on, and the chat model is asked in Arabic.
  await writeFile(resolve(dir, 'call-again'), '');
  await completedCallReply('جرّب معكرونة بالخضار.');
  await textIncludes('#call-state', 'Listening');
  await click('#call-end');
  assert.equal(await browser().$('#call-screen').isDisplayed(), false);
  assert.equal(await browser().$('#call-return').isDisplayed(), false);
  await idle();
  // It is the default from then on, in Settings and for the next call.
  await settings('voice');
  await defaultLanguage('ar');
  assert.ok((await defaultChoices()).includes('ar'));
  await click('#settings-close');
  await click('#call');
  await browser().$('#call-language').waitForEnabled();
  assert.equal(await browser().$('#call-language-label').getText(), 'Arabic');
  await click('#call-end');
  await browser().$('#call').waitForEnabled();
  await settings('voice');
  await onlyEnglish();
  await click('#speech-pack button=Remove');
  await textIncludes('#remove-item-dialog', 'Remove the speech pack?');
  await click('#remove-item-action');
  await browser().$('#speech-pack').waitForDisplayed({ reverse: true });
  await click('#settings-close');

  // Removed, the call button leads to Settings again.
  await settings('voice');
  await click('#calls button=Remove');
  await textIncludes('#remove-item-dialog', 'Remove the call model?');
  await click('#remove-item-action');
  await textIncludes('#calls', '1.6 GB download');
  await click('#settings-close');

  // The exchange is the conversation's, after a restart too.
  const kept = JSON.stringify(await currentTask());
  assert.ok(kept.includes('What should I cook tonight?') && kept.includes('Try a quick vegetable pasta.'), kept);
  await stop();
  await launch();
  await textIncludes('#log', 'Try a quick vegetable pasta.', 15000);
});

test('the user\'s languages: the switch listens in the next one on, and each language of a reply has its own voice', { timeout: 60000 }, async () => {
  await settings('voice');
  await onlyEnglish();
  await browser().waitUntil(async () => {
    const { hidden, text } = await switchLabel();
    return hidden && text === 'EN';
  }, { timeout: 10000, timeoutMsg: 'One language needs no switch' });

  // Urdu is spoken here but not heard, so it is no language to listen in.
  await changeLanguage('Add', 'ur-PK');
  assert.equal((await switchLabel()).hidden, true);
  // Arabic is offered although this device has neither a recognizer nor a voice for it.
  // Kurdish is not: the speech pack hears it, but the chat models do not list it.
  const choices = () => browser().execute(() => Array.from(document.querySelectorAll<HTMLElement>('#voice-language-choices [data-tag]')).map(row => row.dataset.tag));
  const offered = await choices();
  assert.ok(offered.includes('ar') && offered.includes('ur-PK'), offered.join());
  // One the user has is not offered again under its bare code.
  assert.ok(!offered.includes('en') && !offered.includes('ur'), offered.join());
  assert.ok(!offered.includes('ku'), offered.join());
  // Persian is left out for now, though the pack hears it.
  assert.ok(!offered.includes('fa'), offered.join());

  // With a second language to listen in, the switch goes from one to the other.
  await changeLanguage('Add', 'de-DE');
  await browser().waitUntil(async () => !(await switchLabel()).hidden, { timeout: 10000, timeoutMsg: 'The language switch did not appear' });
  await click('#settings-close');
  await click('#voice-language-switch');
  await browser().waitUntil(async () => (await switchLabel()).text === 'DE', { timeout: 10000, timeoutMsg: 'The switch did not listen in German' });
  await click('#voice-language-switch');
  await browser().waitUntil(async () => (await switchLabel()).text === 'EN', { timeout: 10000, timeoutMsg: 'The switch did not go back to English' });

  // A reply in English and Urdu is said by each language's voice.
  await settings('voice');
  const speaking = await browser().$('#voice-switch').getAttribute('aria-pressed') === 'true';
  if (!speaking) await click('#voice-switch');
  await click('#settings-close');
  await send('Say hello in Urdu');
  await spokenIncludes('said: Here it is in Urdu.');
  await spokenIncludes('said in ur-PK: سلام میرے دوست.');

  // Removed, Urdu has no voice of its own: the reply is said by the default language's.
  await settings('voice');
  await changeLanguage('Remove', 'ur-PK');
  await click('#settings-close');
  await send('Say hello in Urdu');
  await spokenIncludes('said: Here it is in Urdu. سلام میرے دوست.');

  // Removing the default language makes the next one the default.
  await settings('voice');
  await changeLanguage('Remove', 'en-US');
  await defaultLanguage('de-DE');
  assert.equal((await switchLabel()).hidden, true);
  await changeLanguage('Add', 'en-US');
  await choose('#voice-language select', 'en-US');
  await browser().waitUntil(async () => (await switchLabel()).text === 'EN', { timeout: 10000, timeoutMsg: 'PR3 did not listen in English again' });
  if (!speaking) await click('#voice-switch');
  await click('#settings-close');

  // A language kept from a version that offered it leaves the list, the default with it.
  await browser().execute(() => {
    localStorage.setItem('pr3.voiceLanguages', JSON.stringify([{ tag: 'fa-IR' }, { tag: 'de-DE' }]));
    localStorage.setItem('pr3.voiceLanguage', 'fa-IR');
  });
  const restarted = async () => {
    await browser().refresh();
    await browser().waitUntil(() => browser().execute(() => document.readyState === 'complete' && !document.body.inert),
      { timeout: 15000, timeoutMsg: 'PR3 did not finish starting' });
    await settings('voice');
    await defaultLanguage('de-DE');
  };
  await restarted();
  assert.deepEqual(await defaultChoices(), ['de-DE']);

  // A device that fails to list its languages opens the list to none the models do not know.
  await writeFile(resolve(dir, 'languages-fail'), '');
  await restarted();
  await browser().waitUntil(async () => (await choices()).includes('ar'), { timeout: 10000, timeoutMsg: 'The speech pack\'s languages are not offered' });
  const unlisted = await choices();
  assert.ok(!unlisted.includes('en-US') && unlisted.includes('de-DE'), unlisted.join());
  for (const tag of ['am', 'ckb', 'fa', 'kmr', 'ku', 'ky', 'mn', 'tk']) assert.ok(!unlisted.includes(tag), tag);
  await rm(resolve(dir, 'languages-fail'));
  await restarted();
  await changeLanguage('Add', 'en-US');
  await onlyEnglish();
  await click('#settings-close');
});

test('phone calls have three audio choices and reset both controls for each call', { timeout: 60000 }, async () => {
  // The fixture accepts both routes. Exercise the mobile picker in the desktop webview.
  await browser().execute(() => { document.body.classList.add('android'); });
  await click('#call');
  await click('#calls button=Download');
  await textIncludes('#calls', 'On this device · 1.6 GB');
  await click('#settings-close');
  const unavailable = resolve(dir, 'call-mic-unavailable');
  await attachPermit();
  await writeFile(unavailable, 'disconnected');
  await click('#call');
  await textIncludes('.msg.error', 'call microphone disconnected');
  await browser().$('#call').waitForEnabled();
  assert.ok(await browser().$('#attachments .file-chip').isEnabled());
  await rm(unavailable);
  for (let i = 0; i < 2; i++) {
    await click('#call');
    await browser().$('#call-mute').waitForEnabled();
    if (i === 0) {
      await click('#call-minimize');
      assert.equal(await browser().$('#attachments .file-chip').isEnabled(), false);
      await textIncludes('#attachments', 'permit.txt');
      await click('#call-return');
    }
    assert.equal((await browser().$$('#call-output option')).length, 3);
    await textIncludes('#call-output-label', 'In phone');
    await textIncludes('#call-mute-label', 'Mute mic');
    assert.equal(await browser().$('#call-mute-output').isExisting(), false);
    assert.ok(await browser().execute(() => {
      const picker = document.querySelector('#call-output')!;
      return ['.call-output svg', '#call-output-label'].every(selector => {
        const box = document.querySelector(selector)!.getBoundingClientRect();
        return document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2) === picker;
      });
    }), 'Both the audio icon and its label open the native picker');
    assert.equal(await browser().$('#call-mute').getAttribute('aria-pressed'), 'false');
    await choose('#call-output', 'speaker');
    await textIncludes('#call-output-label', 'Speaker');
    await choose('#call-output', 'mute');
    await textIncludes('#call-output-label', 'Mute');
    assert.equal(await browser().$('#call-mute').getAttribute('aria-pressed'), 'false');
    await choose('#call-output', 'phone');
    await textIncludes('#call-output-label', 'In phone');
    await click('#call-mute');
    await browser().waitUntil(async () => (await browser().$('#call-mute').getAttribute('aria-pressed')) === 'true');
    await textIncludes('#call-mute-label', 'Unmute mic');
    await textIncludes('#call-output-label', 'In phone');
    await choose('#call-output', 'mute');
    await textIncludes('#call-output-label', 'Mute');
    await choose('#call-output', 'speaker');
    await textIncludes('#call-output-label', 'Speaker');
    assert.equal(await browser().$('#call-mute').getAttribute('aria-pressed'), 'true');
    await textIncludes('#call-mute-label', 'Unmute mic');
    await click('#call-end');
    await browser().$('#call').waitForEnabled();
    if (i === 0) {
      await browser().$('#attachments .file-chip').waitForEnabled();
      await click('#attachments .file-chip');
      assert.equal(await browser().$('#attachments .file-chip').isExisting(), false);
    }
  }
});
