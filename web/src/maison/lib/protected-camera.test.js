import { test, before, after, beforeEach } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

// Which cameras the dashboard shows locked: the same answer as the server's
// (`Hub::image_protection`), from a synthetic hub.
let vite;
let hub;
let home;
let protectedCamera;
const stored = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');

before(async () => {
  delete globalThis.localStorage;
  globalThis.document = { querySelector: () => null, documentElement: {} };
  vite = await createServer({ root: fileURLToPath(new URL('../../../', import.meta.url)), server: { middlewareMode: true, watch: null, hmr: false }, logLevel: 'error' });
  ({ hub } = await vite.ssrLoadModule('/src/lib/hub.svelte.js'));
  ({ home, protectedCamera } = await vite.ssrLoadModule('/src/maison/lib/home.svelte.js'));
});

after(async () => {
  await vite?.close();
  delete globalThis.document;
  if (stored) Object.defineProperty(globalThis, 'localStorage', stored);
});

beforeEach(() => {
  home.config = { rooms: [{ name: 'Nursery', aliases: ['Baby room'] }] };
});

const locked = (guard, camera) => {
  hub.guard = { protected_rooms: [], ...guard };
  hub.devices = { 'cam:one': { id: 'cam:one', label: {}, camera: true, points: [], state: {}, ...camera } };
  return protectedCamera('cam:one');
};

test('a camera in no room is locked only in a house that protects those', () => {
  assert.equal(locked({ protect_unassigned: true }, {}), true);
  assert.equal(locked({ protect_unassigned: false }, {}), false);
  assert.equal(locked({ protect_unassigned: true }, { native_room: 'Garden' }), false);
});

test('a camera named in protected_devices is locked wherever it is', () => {
  assert.equal(locked({ protected_devices: ['cam:one'] }, { label: { room: 'Garden' } }), true);
  assert.equal(locked({ protected_devices: ['cam:two'] }, { label: { room: 'Garden' } }), false);
});

test('each of its rooms counts, by any of their names', () => {
  const guard = { protected_rooms: ['nursery'] };
  assert.equal(locked(guard, { label: { room: 'Nursery' } }), true);
  assert.equal(locked(guard, { native_room: 'Baby room' }), true);
  // Relabelled elsewhere, its own room still protects it.
  assert.equal(locked(guard, { label: { room: 'Garden' }, native_room: 'Nursery' }), true);
  assert.equal(locked(guard, { label: { room: 'Garden' } }), false);
});

test('an unknown camera, or a guard not heard yet, locks nothing', () => {
  locked({ protect_unassigned: true }, {});
  assert.equal(protectedCamera('cam:gone'), false);
  hub.guard = null;
  assert.equal(protectedCamera('cam:one'), false);
});
