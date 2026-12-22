import { test } from 'node:test';
import assert from 'node:assert/strict';
import { WindMap } from './windmap.js';

/** A page's animation frames, by hand: asked for, taken back, run. */
function frames() {
  let next = 1;
  const waiting = new Map();
  globalThis.requestAnimationFrame = (fn) => (waiting.set(next, fn), next++);
  globalThis.cancelAnimationFrame = (id) => waiting.delete(id);
  return {
    waiting,
    run() {
      const now = [...waiting.values()];
      waiting.clear();
      now.forEach((fn) => fn(0));
    },
  };
}

test('a hidden page then shown again keeps one loop, not one more each time', () => {
  const page = frames();
  const wm = new WindMap({}, {}, null);
  wm.start();
  page.run();
  // The screen sleeps and wakes: no frame runs in between.
  for (let i = 0; i < 5; i++) {
    wm.stop();
    wm.start();
  }
  assert.equal(page.waiting.size, 1);
  page.run();
  page.run();
  assert.equal(page.waiting.size, 1);
});

test('stopped, nothing is left waiting', () => {
  const page = frames();
  const wm = new WindMap({}, {}, null);
  wm.start();
  wm.stop();
  assert.equal(page.waiting.size, 0);
  page.run();
  assert.equal(page.waiting.size, 0);
});

/** A canvas that only remembers its pixels, and how often one was computed. */
function canvases() {
  const count = { images: 0 };
  globalThis.window ??= { devicePixelRatio: 1 };
  globalThis.OffscreenCanvas = class {
    constructor(w, h) {
      Object.assign(this, { width: w, height: h });
    }
    getContext() {
      return {
        fillRect() {},
        createImageData: (w, h) => (count.images++, { data: new Uint8ClampedArray(w * h * 4) }),
        putImageData: (img) => (this.pixels = img.data),
      };
    }
  };
  const box = () => ({ getContext: () => ({ drawImage() {} }) });
  return { count, box };
}

const flat = (n, v) => Array.from({ length: n }, () => v);
const weather = () => ({
  km: [400, 300],
  area: { west: 0, east: 4, north: 45, south: 42 },
  weather: { hours: ['a', 'b', 'c'], grid: [2, 2], cloud: flat(12, 60), rain: flat(12, 0), u: flat(12, 5), v: flat(12, 5) },
});
const hills = () => ({ at: (lon, lat) => 300 * Math.sin(lon * 3) + 200 * Math.cos(lat * 5) });

test('coming back to the page computes no pixel again', () => {
  const { count, box } = canvases();
  const data = weather();
  const land = hills();
  const show = (hour) => {
    const wm = new WindMap(box(), box(), data, { quiet: true });
    wm.hour = hour;
    wm.resize(120, 90);
    wm.setLand(land);
    return wm;
  };
  const first = show(0.5);
  assert.equal(count.images, 2); // the clouds once, the land once
  const again = show(0.6);
  assert.equal(count.images, 2);
  assert.equal(again.base, first.base);
  again.setHour(1.2); // time has passed: the clouds, not the land
  assert.equal(count.images, 3);
});

test('new weather, another land or another size is drawn anew', () => {
  const { count, box } = canvases();
  const wm = new WindMap(box(), box(), weather(), { quiet: true });
  wm.resize(120, 90);
  wm.setLand(hills());
  assert.equal(count.images, 2);
  wm.setData(weather());
  assert.equal(count.images, 3); // the same land under other clouds
  wm.setLand(hills());
  assert.equal(count.images, 4);
  wm.resize(90, 90);
  assert.equal(count.images, 6);
});
