import test from 'node:test';
import assert from 'node:assert/strict';
import { ACTION_MS, MascotActions } from './animation.js';
import { drawMascot } from './renderer.js';

const event = (overrides = {}) => ({ type: 'mascot_action', action: 'wave', id: 'a', ts: 12345, ...overrides });

test('only fresh, typed and bounded commands start an action', () => {
  for (const change of [
    { id: '' },
    { id: 'a'.repeat(97) },
    { id: 'a.b' },
    { id: 'a b' },
    { id: 'a/b' },
    { id: 1 },
    { action: 'constructor' },
    { action: 'other' },
    { type: 'snapshot' },
    { ts: 0 },
    { ts: 99999 },
    { ts: NaN },
  ]) {
    const model = new MascotActions();
    assert.equal(model.accept(event(change), 5, 12345), false);
    assert.equal(model.view(6).active, false);
  }
});

test('each action uses the monotonic clock, ends at its specified duration and has no queued replay', () => {
  assert.deepEqual(ACTION_MS, { flip: 1400, wave: 1800, dance: 2400 });
  for (const [action, duration] of Object.entries(ACTION_MS)) {
    const model = new MascotActions();
    assert.equal(model.accept(event({ action }), 200, 12345), true);
    assert.equal(model.view(200 + duration / 2).progress, 0.5);
    assert.equal(model.accept(event({ action }), 250, 12346), false);
    assert.equal(model.view(200 + duration).active, false);
  }
});

test('latest action replaces the previous one; reconnect drops the pose and rejects a duplicate', () => {
  const model = new MascotActions();
  model.accept(event(), 0, 12345);
  model.accept(event({ id: 'b', action: 'dance' }), 99, 12345);
  assert.equal(model.view(100).action, 'dance');
  model.reset();
  assert.equal(model.view(200).active, false);
  assert.equal(model.accept(event({ id: 'b' }), 200, 12345), false);
  for (let n = 0; n < 200; n++) model.accept(event({ id: 'n' + n }), n, 12345);
  assert.equal(model.seen.size, 128);
});

// Record the ink in screen coordinates, including the hat and every stepped edge.
function trace(options) {
  let matrix = [1, 0, 0, 1, 0, 0],
    stack = [],
    ink = [];
  const point = (x, y) =>
    ink.push([matrix[0] * x + matrix[2] * y + matrix[4], matrix[1] * x + matrix[3] * y + matrix[5]]);
  const ctx = {
    save() {
      stack.push([...matrix]);
    },
    restore() {
      matrix = stack.pop();
    },
    clearRect() {},
    beginPath() {},
    closePath() {},
    fill() {},
    moveTo: point,
    lineTo: point,
    fillRect(x, y, w, h) {
      point(x, y);
      point(x + w, y);
      point(x + w, y + h);
      point(x, y + h);
    },
    translate(x, y) {
      matrix[4] += matrix[0] * x + matrix[2] * y;
      matrix[5] += matrix[1] * x + matrix[3] * y;
    },
    scale(x, y) {
      matrix[0] *= x;
      matrix[1] *= x;
      matrix[2] *= y;
      matrix[3] *= y;
    },
    rotate(angle) {
      const [a, b, c, d, e, f] = matrix,
        s = Math.sin(angle),
        cos = Math.cos(angle);
      matrix = [a * cos + c * s, b * cos + d * s, c * cos - a * s, d * cos - b * s, e, f];
    },
  };
  drawMascot(ctx, options);
  assert.equal(stack.length, 0);
  return ink;
}

test('the full character stays inside square and landscape canvases through the flip', () => {
  for (const [width, height] of [
    [96, 96],
    [1000, 620],
    [560, 520],
  ]) {
    for (const outfit of ['classic', 'christmas']) {
      for (let n = 0; n <= 50; n++) {
        const ink = trace({ width, height, scene: false, outfit, action: 'flip', progress: n / 50 });
        assert.ok(ink.every(([x, y]) => x >= 0 && y >= 0 && x <= width && y <= height));
      }
    }
  }
});

test('only speaking with audio energy opens the mouth, also during a gesture', () => {
  const sample = { width: 300, height: 300, action: 'wave', progress: 0.5, phase: 'speaking', level: 0 };
  assert.notDeepEqual(trace(sample), trace({ ...sample, level: 0.9 }));
  assert.deepEqual(trace(sample), trace({ ...sample, phase: 'listening', level: 0.9 }));
  assert.deepEqual(
    trace({ ...sample, reducedMotion: true, time: 1 }),
    trace({ ...sample, reducedMotion: true, time: 10 }),
  );
});
