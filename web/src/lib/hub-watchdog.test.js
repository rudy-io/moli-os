import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

// The live link falls silent with no error (a wall tablet back from sleep):
// the page reopens it instead of showing a frozen house.

let vite, hub, now = 1_000_000;
const sources = [], ticks = [], seen = {}, kept = new Map();
let healthy = false, reloads = 0;
const keys = ['document', 'EventSource', 'fetch', 'setInterval', 'addEventListener', 'sessionStorage', 'location'];
const original = new Map(keys.map((key) => [key, Object.getOwnPropertyDescriptor(globalThis, key)]));
const realNow = Date.now;
before(async () => {
  globalThis.document = {
    querySelector: () => null,
    documentElement: {},
    visibilityState: 'visible',
    addEventListener: (type, handler) => (seen[type] = handler),
  };
  globalThis.addEventListener = (type, handler) => (seen[type] = handler);
  globalThis.EventSource = class {
    listeners = new Map();
    readyState = 1;
    closed = false;
    constructor() {
      sources.push(this);
    }
    addEventListener(type, handler) {
      this.listeners.set(type, handler);
    }
    emit(type, data = {}) {
      this.listeners.get(type)({ data: JSON.stringify(data) });
    }
    close() {
      this.closed = true;
      this.readyState = 2;
    }
  };
  globalThis.fetch = async (url) => ({ ok: healthy && url === '/api/health', json: async () => ({}) });
  globalThis.sessionStorage = { getItem: (k) => kept.get(k) ?? null, setItem: (k, v) => kept.set(k, v) };
  globalThis.location = { reload: () => (reloads += 1) };
  globalThis.setInterval = (fn) => ticks.push(fn);
  vite = await createServer({ root: fileURLToPath(new URL('../../', import.meta.url)), server: { middlewareMode: true, watch: null, hmr: false }, logLevel: 'error' });
  const module = await vite.ssrLoadModule('/src/lib/hub.svelte.js');
  hub = module.hub;
  Date.now = () => now;
  module.connect();
});
after(async () => {
  Date.now = realNow;
  await vite?.close();
  for (const [key, descriptor] of original) {
    if (descriptor) Object.defineProperty(globalThis, key, descriptor);
    else delete globalThis[key];
  }
});
const tick = () => ticks.forEach((fn) => fn());
const last = () => sources.at(-1);

test('silence is not judged before the hub has pinged, then a silent link is reopened', () => {
  assert.equal(sources.length, 1);
  last().emit('snapshot', { devices: [], drivers: [] });
  assert.equal(hub.connected, true);
  now += 120_000;
  tick();
  assert.equal(sources.length, 1, 'a hub that never pings is left alone');

  last().emit('ping');
  now += 30_000;
  tick();
  assert.equal(sources.length, 1, '30 s is a quiet house, not a dead link');
  now += 20_000;
  tick();
  assert.equal(sources.length, 2, 'past 45 s the link is reopened');
  assert.equal(sources[0].closed, true);
  assert.equal(hub.connected, false);
  last().emit('snapshot', { devices: [], drivers: [] });
  assert.equal(hub.connected, true);
});

test('the old link cannot speak for the new one', () => {
  const old = sources[0];
  now += 40_000;
  old.emit('ping');
  tick();
  assert.equal(sources.length, 2);
  now += 10_000;
  tick();
  assert.equal(sources.length, 3, 'a ping on the closed link did not count');
  old.onerror();
  assert.equal(sources.length, 3);
});

test('back on screen after 20 s of silence, the link is reopened at once', () => {
  last().emit('ping');
  now += 10_000;
  seen.visibilitychange();
  assert.equal(sources.length, 3);
  now += 15_000;
  seen.visibilitychange();
  assert.equal(sources.length, 4);
});

test('a link the browser gave up on (502, 503) is reopened after a while', () => {
  const s = last();
  s.readyState = 0;
  s.onerror();
  assert.equal(hub.connected, false);
  const realTimeout = globalThis.setTimeout;
  globalThis.setTimeout = (fn) => (seen.retry = fn);
  try {
    s.readyState = 2;
    s.onerror();
  } finally {
    globalThis.setTimeout = realTimeout;
  }
  assert.ok(seen.retry);
  seen.retry();
  assert.equal(sources.length, 5);
});

test('a link that never says its first word is reopened, pings or not', () => {
  const before = sources.length;
  now += 15_000;
  tick();
  assert.equal(sources.length, before, '15 s: the snapshot may still be on its way');
  now += 10_000;
  tick();
  assert.equal(sources.length, before + 1);
  assert.equal(sources.at(-2).closed, true);
});

test('links that stay mute on a hub that answers: the page is reloaded, once', async () => {
  const settle = () => new Promise((r) => setImmediate(r));
  for (let i = 0; i < 3; i += 1) {
    now += 25_000;
    tick();
  }
  await settle();
  assert.equal(reloads, 0, 'a hub that answers nothing is down, not the page');
  healthy = true;
  tick();
  await settle();
  now += 25_000;
  tick();
  assert.equal(reloads, 1);
  now += 25_000;
  tick();
  assert.equal(reloads, 1, 'not again within ten minutes');
  last().emit('snapshot', { devices: [], drivers: [] });
  now += 11 * 60_000;
  tick();
  assert.equal(reloads, 1, 'a link that spoke clears the count');
});
