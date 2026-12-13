import { test } from 'node:test';
import assert from 'node:assert/strict';
import { choosePhotoLayout } from './photo-layout.js';

test('no photo, nothing to lay out', () => {
  assert.deepEqual(choosePhotoLayout([]), { kind: 'empty', frames: [], coverage: 0 });
});

test('two portraits side by side, nothing cropped, inside the frame', () => {
  const l = choosePhotoLayout([{ width: 3, height: 4 }, { width: 3, height: 4 }]);
  assert.equal(l.kind, 'pair-columns');
  for (const f of l.frames) {
    assert.ok(Math.abs(f.w / f.h - 3 / 4) < 1e-9);
    assert.ok(f.x >= 0 && f.y >= 0 && f.x + f.w <= 1120.001 && f.y + f.h <= 992.001);
  }
});

test('three photos: one each, at most three', () => {
  const l = choosePhotoLayout([{ width: 4, height: 3 }, { width: 3, height: 4 }, { width: 1, height: 1 }, { width: 2, height: 1 }]);
  assert.equal(l.frames.length, 3);
  assert.ok(l.coverage > 0.5);
});
