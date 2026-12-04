import { test, before, beforeEach, after } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';

// The « Calendrier » card of Système: shown with a calendar driver only.
let vite;
let render;
let hub;
let words;
let Card;
const storage = Object.getOwnPropertyDescriptor(globalThis, 'localStorage');
const document = Object.getOwnPropertyDescriptor(globalThis, 'document');

before(async () => {
  delete globalThis.localStorage;
  globalThis.document = { querySelector: () => null, documentElement: {} };
  vite = await createServer({
    root: fileURLToPath(new URL('../../../', import.meta.url)),
    server: { middlewareMode: true, watch: null, hmr: false },
    logLevel: 'error',
  });
  ({ render } = await vite.ssrLoadModule('svelte/server'));
  ({ hub } = await vite.ssrLoadModule('/src/lib/hub.svelte.js'));
  words = await vite.ssrLoadModule('/src/lib/i18n.svelte.js');
  Card = (await vite.ssrLoadModule('/src/maison/ui/CalendarCard.svelte')).default;
});

beforeEach(async () => {
  await words.setLanguage('fr');
  hub.drivers = [];
});

after(async () => {
  await vite?.close();
  delete globalThis.document;
  if (document) Object.defineProperty(globalThis, 'document', document);
  if (storage) Object.defineProperty(globalThis, 'localStorage', storage);
});

test('a house without a calendar driver has no calendar card', () => {
  hub.drivers = [{ instance: 'z2m', kind: 'z2m', integration: 'z2m' }];
  assert.doesNotMatch(render(Card).body, /aria-label="Calendrier"/);
});

test('a house with a calendar driver has the card', () => {
  hub.drivers = [{ instance: 'calendrier', kind: 'calendar', integration: 'calendar' }];
  const body = render(Card).body;
  assert.match(body, /aria-label="Calendrier"/);
  assert.match(body, /jours fériés, sur douze mois/);
});
