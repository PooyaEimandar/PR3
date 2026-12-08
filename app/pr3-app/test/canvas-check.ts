// Plays tic-tac-toe against programs real models wrote (llama.rs's
// real_models_build_canvas_programs saves them): X takes the top row while O answers, a
// tap starts again, and X takes a diagonal from the far corner. A program passes if it
// starts without an error, draws a board that stays put until tapped, changes what is
// drawn on every move, shows that X won only once X has, and starts again on the next
// tap. What is drawn is compared as the calls since the canvas was last cleared whole.
// Each program runs in its own process, so one that hangs fails alone. With --moving it
// checks a game that moves by itself instead (checkMoving), for
// PR3_CANVAS_ASK="Make a snake game". With --start <file> it tries one program as the
// app's trial does (trying, below) and prints {"error": ...}, for llama.rs's measurement
// of repairs.
//   node test/canvas-check.ts ../../target/canvas-measure/*.js
import { spawnSync } from 'node:child_process';
import { readFileSync } from 'node:fs';
import { basename } from 'node:path';
import { fileURLToPath } from 'node:url';
import { describeError, runProgram } from './canvas-harness.ts';
import type { Run } from './canvas-harness.ts';
import { canvasWorkerSource } from '../src/canvas-app.ts';

interface Verdict { file: string; ok: boolean; why: string; layout?: string }

const WON = /\bx\b\W*(wins|won)|winner\W*(is\W*)?(player\W*)?x\b|player\W*x\W*(wins|won)/i;

// Where the board may be: the whole canvas, or a square at its top, middle or bottom.
function layouts(width: number, height: number): [string, (col: number, row: number) => [number, number]][] {
  const side = Math.min(width, height), left = (width - side) / 2;
  const square = (top: number) => (col: number, row: number): [number, number] =>
    [left + (col + 0.5) * side / 3, top + (row + 0.5) * side / 3];
  return [
    ['whole canvas', (col, row) => [(col + 0.5) * width / 3, (row + 0.5) * height / 3]],
    ['square at top', square(0)],
    ['square in middle', square((height - side) / 2)],
    ['square at bottom', square(height - side)],
  ];
}

// What is on the canvas now, and what it says, the latest status line included.
const picture = (run: Run) => run.canvas.picture.ops.join('\n');
const says = (run: Run) => [...run.canvas.picture.texts, ...run.statuses.slice(-1)].join(' | ');

async function play(code: string, layout: number): Promise<{ ok: boolean; why: string; layout: string }> {
  let run: Run | undefined;
  try {
    run = runProgram(code);
    await run.settle(150);
    const [name, at] = layouts(run.canvas.width, run.canvas.height)[layout]!;
    const fail = (why: string) => ({ ok: false, why, layout: name });
    if (run.errors.length) return fail(`start: ${run.errors[0]}`);
    if (run.drawn() === 0) return fail('drew nothing');
    // A board waits for its players.
    const still = picture(run);
    await run.settle(150);
    if (picture(run) !== still) return fail('changes without a tap');
    // X takes the top row; then, starting in the far corner, the diagonal.
    const games: [string, [number, number][]][] = [
      ['game 1', [[0, 0], [0, 1], [1, 0], [1, 1], [2, 0]]],
      ['game 2', [[2, 2], [1, 0], [1, 1], [2, 0], [0, 0]]],
    ];
    for (const [game, moves] of games) {
      for (const [n, [col, row]] of moves.entries()) {
        if (WON.test(says(run))) return fail(`${game}: says X won before move ${n + 1}: ${says(run).slice(-120)}`);
        const before = picture(run), said = run.statuses.length;
        run.tap(...at(col, row));
        await run.settle(60);
        if (run.errors.length) return fail(`${game}, move ${n + 1}: ${run.errors[0]}`);
        if (picture(run) === before && run.statuses.length === said) return fail(`${game}, move ${n + 1} changed nothing`);
      }
      await run.settle(200);
      if (!WON.test(says(run))) return fail(`${game}: no win shown: ${says(run).slice(-160)}`);
      const won = picture(run);
      run.tap(...at(1, 1));
      await run.settle(150);
      if (run.errors.length) return fail(`after ${game}: ${run.errors[0]}`);
      if (picture(run) === won || WON.test(run.canvas.picture.texts.join(' | '))) return fail(`a tap after ${game} did not start again`);
    }
    return { ok: true, why: '', layout: name };
  } catch (e) {
    return { ok: false, why: `load: ${String(e).split('\n')[0]}`, layout: '' };
  } finally { run?.stop(); }
}

/** Plays `code` with the board in each place it may be; the first failure if none works. */
export async function checkTicTacToe(code: string): Promise<{ ok: boolean; why: string; layout: string }> {
  let first: { ok: boolean; why: string; layout: string } | undefined;
  for (let layout = 0; layout < 4; layout++) {
    const result = await play(code, layout);
    if (result.ok) return result;
    first ??= result;
    if (result.why.startsWith('load') || result.why.startsWith('start') || result.why === 'drew nothing') break;
  }
  return first!;
}

/** For a game that moves by itself, such as a snake: it starts, moves, is not over
 * before anyone plays, and takes keys and taps without failing. */
export async function checkMoving(code: string): Promise<{ ok: boolean; why: string; layout: string }> {
  let run: Run | undefined;
  const fail = (why: string) => ({ ok: false, why, layout: '' });
  try {
    run = runProgram(code);
    await run.settle(100);
    if (run.errors.length) return fail(`start: ${run.errors[0]}`);
    if (run.drawn() === 0) return fail('drew nothing');
    const first = picture(run);
    await run.settle(600);
    if (picture(run) === first) return fail('nothing moves by itself');
    if (/game over|you lose|you died|crash/i.test(run.canvas.picture.texts.join(' '))) return fail('over within 0.7 s untouched');
    for (const key of ['ArrowRight', 'ArrowDown', 'ArrowLeft', ' ']) {
      run.send({ type: 'key', phase: 'down', key, code: key, keyCode: 0 });
      run.send({ type: 'key', phase: 'up', key, code: key, keyCode: 0 });
      await run.settle(150);
    }
    run.tap(run.canvas.width - 20, run.canvas.height / 2);
    await run.settle(150);
    run.tap(20, run.canvas.height / 2);
    await run.settle(300);
    if (run.errors.length) return fail(`playing: ${run.errors[0]}`);
    return { ok: true, why: '', layout: '' };
  } catch (e) {
    return fail(`load: ${String(e).split('\n')[0]}`);
  } finally { run?.stop(); }
}

/** What the app's trial reports for `code`: the first error it hits as it loads, starts
 * and runs for a second, or that it froze, which the app reports after 5 seconds. */
export async function trying(code: string): Promise<string | null> {
  const FROZE = 'It froze: it stopped answering for 5 seconds, as an endless loop does.';
  const timedOut = (text: string) => /Script execution timed out/.test(text);
  let run: Run | undefined;
  try {
    run = runProgram(code);
    await run.settle(1000);
    const error = run.errors[0];
    return error === undefined ? null : timedOut(error) ? FROZE : error;
  } catch (e) {
    const error = describeError(e, canvasWorkerSource(code).firstLine);
    return timedOut(error) ? FROZE : error;
  } finally { run?.stop(); }
}

async function one(file: string, moving: boolean): Promise<Verdict> {
  const code = readFileSync(file, 'utf8');
  return { file: basename(file), ...await (moving ? checkMoving(code) : checkTicTacToe(code)) };
}

const main = process.argv[1] === fileURLToPath(import.meta.url);
if (main && process.argv[2] === '--start') {
  console.log(JSON.stringify({ error: await trying(readFileSync(process.argv[3]!, 'utf8')) }));
  process.exit(0);
}
const moving = process.argv.includes('--moving');
if (main && process.argv[2] === '--one') {
  console.log(JSON.stringify(await one(process.argv[3]!, moving)));
  process.exit(0);
}
const files = main ? process.argv.slice(2).filter(arg => arg !== '--moving') : [];
let passed = 0;
for (const file of files) {
  const child = spawnSync(process.execPath, [fileURLToPath(import.meta.url), '--one', file, ...moving ? ['--moving'] : []], { encoding: 'utf8', timeout: 20000 });
  const verdict: Verdict = child.status === 0 && child.stdout.trim()
    ? JSON.parse(child.stdout.trim().split('\n').pop()!)
    : { file: basename(file), ok: false, why: child.error ? 'hung' : `crashed: ${child.stderr.split('\n')[0]}` };
  if (verdict.ok) passed++;
  console.log(`${verdict.ok ? 'PASS' : 'FAIL'} ${verdict.file}${verdict.layout ? ` (${verdict.layout})` : ''}${verdict.why ? `: ${verdict.why}` : ''}`);
}
if (main) console.log(`${passed}/${files.length} ${moving ? 'run' : 'playable'}`);
