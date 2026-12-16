import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { personHome } from './person-home.js';

// The page itself, rendered with a synthetic hub. No API or device calls.
let vite;
let hub;
let home;
let render;
let Page;
const stored = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');

const rw = { read: true, write: true };
const lamp = (id, on, extra = {}) => ({
  id,
  native_name: id,
  label: {},
  online: true,
  points: [
    { key: 'on', kind: { type: 'binary' }, access: rw },
    { key: 'brightness', kind: { type: 'numeric', min: 0, max: 100 }, access: rw },
    { key: 'color_temp', unit: 'mired', kind: { type: 'numeric', min: 153, max: 500 }, access: rw },
    { key: 'color', kind: { type: 'text' }, access: rw },
  ],
  state: { on: { value: on, ts: 1 }, brightness: { value: 80, ts: 1 }, color_temp: { value: 250, ts: 1 }, color: { value: '#ffecbb', ts: 1 } },
  ...extra,
});

before(async () => {
  delete globalThis.localStorage;
  globalThis.document = { querySelector: () => null, documentElement: {} };
  vite = await createServer({ root: fileURLToPath(new URL('../../../', import.meta.url)), server: { middlewareMode: true, watch: null, hmr: false }, logLevel: 'error' });
  ({ render } = await vite.ssrLoadModule('svelte/server'));
  ({ hub } = await vite.ssrLoadModule('/src/lib/hub.svelte.js'));
  ({ home } = await vite.ssrLoadModule('/src/maison/lib/home.svelte.js'));
  Page = (await vite.ssrLoadModule('/src/maison/pages/MonEcran.svelte')).default;
});

after(async () => {
  await vite?.close();
  delete globalThis.document;
  if (stored) Object.defineProperty(globalThis, 'localStorage', stored);
});

const page = [
  { kind: 'buttons', items: [{ point: 'plug:tree/on', name: 'Tree', icon: 'pine' }, { page: 'salon', name: 'TV' }, { off: ['hue:a', 'hue:b'], name: 'All off' }] },
  { kind: 'light', title: 'Downstairs', name: 'Living room', lights: ['hue:a', 'hue:b'] },
];

function draw(devices) {
  hub.devices = Object.fromEntries(devices.map((d) => [d.id, d]));
  home.config = { people: { alex: { page } } };
  return render(Page, { props: { mine: personHome(home.config, 'alex'), name: 'Alex' } }).body.replace(/<!--.*?-->/g, '');
}
const tree = (on) => ({ id: 'plug:tree', native_name: 'plug', label: {}, online: true, points: [{ key: 'on', kind: { type: 'binary' }, access: rw }], state: { on: { value: on, ts: 1 } } });
const whites = (html) => [...html.matchAll(/<button[^>]*aria-pressed="(true|false)"[^>]*><i[^>]*><\/i>([^<]+)/g)].map((m) => [m[2].trim(), m[1]]);

test('their buttons come first, the whites always in sight, the house one link away', () => {
  const html = draw([tree(true), lamp('hue:a', false), lamp('hue:b', false)]);
  assert.ok(html.indexOf('Tree') < html.indexOf('Living room'));
  assert.match(html, /href="#\/salon"/);
  assert.match(html, /href="#\/accueil"/);
  // Off, the room still offers its whites.
  assert.equal(whites(html).length, 2);
  assert.ok(whites(html).every(([, now]) => now === 'false'));
});

test('« White » is lit only when every lamp of the room gives it', () => {
  const pressed = (...lamps) => whites(draw([tree(false), ...lamps])).map(([, now]) => now);
  assert.deepEqual(pressed(lamp('hue:a', true), lamp('hue:b', true)), ['true', 'false']);
  const green = lamp('hue:b', true);
  green.state.color_temp = { value: null, ts: 2 };
  assert.deepEqual(pressed(lamp('hue:a', true), green), ['false', 'false']);
  // A lamp that does not answer does not count.
  assert.deepEqual(pressed(lamp('hue:a', true), { ...green, online: false }), ['true', 'false']);
});

test('smoke is said on top of anyone page', () => {
  const smoke = { id: 'z2m:smoke', native_name: 'Kitchen', label: {}, online: true, points: [{ key: 'smoke', kind: { type: 'binary' }, access: { read: true } }], state: { smoke: { value: true, ts: 1 } } };
  const html = draw([tree(false), smoke]);
  assert.ok(html.indexOf('Kitchen') > 0 && html.indexOf('Kitchen') < html.indexOf('Tree'));
});
