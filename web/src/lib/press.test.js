import { test } from 'node:test';
import assert from 'node:assert/strict';
import { watchPress } from './press.js';

function setup(disabled = false) {
  const marks = new Set();
  const el = { disabled, getAttribute: () => null, setAttribute: (k) => marks.add(k), removeAttribute: (k) => marks.delete(k) };
  const on = {};
  const waiting = [];
  const stop = watchPress(
    { addEventListener: (n, f) => (on[n] = f), removeEventListener: (n) => delete on[n] },
    (f) => waiting.push(f),
  );
  const send = (type, timeStamp, pointerId = 1) => on[type]({ type, timeStamp, pointerId, target: { closest: () => el } });
  return { on, send, waiting, stop, pressed: () => marks.has('data-pressed') };
}

test('a button is marked as the finger lands, and a quick tap still shows', () => {
  const s = setup();
  s.send('pointerdown', 0);
  assert.equal(s.pressed(), true);
  s.send('pointerup', 30);
  assert.equal(s.pressed(), true);
  s.waiting.shift()();
  assert.equal(s.pressed(), false);
});

test('a long press ends when it lifts, a scroll at once', () => {
  const s = setup();
  s.send('pointerdown', 0);
  s.send('pointerup', 400);
  assert.equal(s.pressed(), false);
  s.send('pointerdown', 500);
  s.send('pointercancel', 510);
  assert.equal(s.pressed(), false);
});

test('a second tap keeps its mark when the first one runs out', () => {
  const s = setup();
  s.send('pointerdown', 0);
  s.send('pointerup', 20);
  s.send('pointerdown', 50, 2);
  s.waiting.shift()();
  assert.equal(s.pressed(), true);
});

test('a disabled button shows nothing, and stopping removes the listeners', () => {
  const s = setup(true);
  s.send('pointerdown', 0);
  assert.equal(s.pressed(), false);
  s.stop();
  assert.deepEqual(Object.keys(s.on), []);
});
