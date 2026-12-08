// The canvas worker's prelude: what a program can still reach, how input reaches it and
// how page-style programs are accommodated. The native workflow test runs the same
// prelude in the real webview worker.
import assert from 'node:assert/strict';
import { test } from 'node:test';
import { parseCanvasApp } from '../src/canvas-app.ts';
import { checkTicTacToe } from './canvas-check.ts';
import { runProgram } from './canvas-harness.ts';
import { trying } from './canvas-check.ts';

const board = `const ctx = canvas.getContext('2d');
const cells = Array(9).fill('');
canvas.addEventListener('pointerdown', e => {
  const cell = Math.floor(e.offsetY / 120) * 3 + Math.floor(e.offsetX / 120);
  cells[cell] = 'X'; alert('X at ' + cell); ctx.fillText('X', 0, 0);
});
ctx.fillRect(0, 0, 360, 360);
alert('ready');`;

test('a program gets its canvas, taps in canvas pixels and a status line', async () => {
  const run = runProgram(board);
  try {
    assert.deepEqual(run.errors, []);
    assert.deepEqual(run.statuses, ['ready']);
    assert.ok(run.drawn() > 0);
    run.tap(180, 180);
    run.tap(10, 350);
    assert.deepEqual(run.statuses, ['ready', 'X at 4', 'X at 6']);
    assert.deepEqual(run.texts, ['X', 'X']);
  } finally { run.stop(); }
});

test('what reaches beyond the worker is gone before the program runs', () => {
  const reach = { fetch() {}, XMLHttpRequest: class {}, WebSocket: class {}, importScripts() {}, indexedDB: {}, caches: {}, Worker: class {}, Notification: class {}, __TAURI_INTERNALS__: {} };
  const run = runProgram(`alert(['fetch', 'XMLHttpRequest', 'WebSocket', 'importScripts', 'indexedDB', 'caches', 'Worker', 'Notification', '__TAURI_INTERNALS__', 'postMessage']
    .filter(name => typeof self[name] !== 'undefined').join(',') || 'sealed');`, reach);
  try {
    assert.deepEqual(run.errors, []);
    assert.deepEqual(run.statuses, ['sealed']);
  } finally { run.stop(); }
});

test('each worker installs a program only once', () => {
  const run = runProgram("alert('ready');");
  try {
    run.send({ type: 'start', canvas: run.canvas });
    assert.deepEqual(run.errors, []);
    assert.deepEqual(run.statuses, ['ready']);
  } finally { run.stop(); }
});

test('a page-style program finds its canvas, and its labels show as status', async () => {
  const run = runProgram(`const status = document.getElementById('status');
const board = document.getElementById('board');
const ctx = board.getContext('2d');
board.onclick = e => { status.textContent = 'Clicked ' + e.offsetX + ',' + e.offsetY; };
document.addEventListener('keydown', e => { status.innerHTML = '<b>Key</b> ' + e.key; });
window.onload = () => { ctx.fillRect(0, 0, 10, 10); status.textContent = 'Loaded'; };`);
  try {
    assert.deepEqual(run.errors, []);
    assert.deepEqual(run.statuses, ['Loaded']);
    run.tap(12, 34);
    run.send({ type: 'key', phase: 'down', key: 'ArrowUp', code: 'ArrowUp', keyCode: 38 });
    assert.deepEqual(run.statuses, ['Loaded', 'Clicked 12,34', ' Key  ArrowUp']);
  } finally { run.stop(); }
});

test('timers wait while the program is out of view', async () => {
  const run = runProgram(`let frames = 0; const tick = () => { frames++; requestAnimationFrame(tick); }; tick();
setInterval(() => alert('frames ' + frames), 30);`);
  try {
    await run.settle(100);
    run.send({ type: 'pause', paused: true });
    const before = run.statuses.length;
    await run.settle(120);
    assert.equal(run.statuses.length, before);
    run.send({ type: 'pause', paused: false });
    await run.settle(100);
    assert.ok(run.statuses.length > before);
  } finally { run.stop(); }
});

test('a failure while starting is reported', () => {
  const run = runProgram('undefined.draw();');
  try { assert.match(run.errors[0] ?? '', /^TypeError: .* \(line 1\)$/); } finally { run.stop(); }
  assert.throws(() => runProgram('function ('), { name: 'SyntaxError' });
});

test('a trial reports what the app would: the first error and its line, or a freeze', async () => {
  assert.equal(await trying('const a = 1;\ndraw();'), 'ReferenceError: draw is not defined (line 2)');
  assert.match(await trying('let x = 1;\nfunction (') ?? '', /^SyntaxError: .* \(line 2\)$/);
  assert.match(await trying('setTimeout(() => undefined.x, 300);') ?? '', /^TypeError: .* \(line 1\)$/);
  assert.match(await trying('while (true) {}') ?? '', /^It froze/);
  assert.equal(await trying("canvas.getContext('2d').fillRect(0, 0, 9, 9);"), null);
});

test('only a well-formed stored result is run', () => {
  assert.deepEqual(parseCanvasApp(JSON.stringify({ version: 1, title: 'Snake', code: 'draw();' })), { title: 'Snake', code: 'draw();' });
  for (const bad of [
    { version: 2, title: 'Snake', code: 'draw();' },
    { version: 1, title: '', code: 'draw();' },
    { version: 1, title: 'x'.repeat(61), code: 'draw();' },
    { version: 1, title: 'Snake', code: ' ' },
    { version: 1, title: 'Snake', code: 'x'.repeat(32 * 1024 + 1) },
  ]) assert.equal(parseCanvasApp(JSON.stringify(bad)), null, JSON.stringify(bad));
  assert.equal(parseCanvasApp('not json'), null);
});

// What the real-model measurement relies on: a working board passes however it draws,
// and one that plays itself, as a 4B model's did, fails.
const ticTacToe = (onFrame: string) => `const ctx = canvas.getContext('2d');
const status = document.getElementById('status');
const lines = [[0,1,2],[3,4,5],[6,7,8],[0,3,6],[1,4,7],[2,5,8],[0,4,8],[2,4,6]];
let cells, turn, over;
function reset() { cells = Array(9).fill(''); turn = 'X'; over = false; status.textContent = 'X to play'; }
function place(i) {
  if (over || cells[i]) return;
  cells[i] = turn;
  if (lines.some(l => l.every(c => cells[c] === turn))) { over = true; status.textContent = 'Player ' + turn + ' wins'; return; }
  if (cells.every(Boolean)) { over = true; status.textContent = 'Draw'; return; }
  turn = turn === 'X' ? 'O' : 'X';
}
canvas.addEventListener('pointerdown', e => { if (over) reset(); else place(Math.floor(e.offsetY / 120) * 3 + Math.floor(e.offsetX / 120)); });
function frame() {
  ${onFrame}
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  ctx.beginPath();
  cells.forEach((v, i) => {
    const x = (i % 3) * 120 + 60, y = Math.floor(i / 3) * 120 + 60;
    if (v === 'X') { ctx.moveTo(x - 30, y - 30); ctx.lineTo(x + 30, y + 30); }
    if (v === 'O') ctx.arc(x, y, 30, 0, Math.PI * 2);
  });
  ctx.stroke();
  requestAnimationFrame(frame);
}
reset(); frame();`;

test('the tic-tac-toe check passes a working board and fails one that plays itself', async () => {
  assert.deepEqual(await checkTicTacToe(ticTacToe('')), { ok: true, why: '', layout: 'whole canvas' });
  const itself = await checkTicTacToe(ticTacToe('place(cells.indexOf(\'\'));'));
  assert.equal(itself.ok, false);
});
