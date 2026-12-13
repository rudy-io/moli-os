import { test, before, after } from 'node:test';
import assert from 'node:assert/strict';
import { fileURLToPath } from 'node:url';
import { createServer } from 'vite';
import { accueilCards, accueilCard, homeNames, blocksOf, cardShown, registerCard } from './accueil-cards.js';
import { HOME_CARDS } from './home-cards.js';

// accueil.svelte.js uses runes: loaded through Vite, like the render tests.
let vite;
let BLOCKS;
let houseBlocks;

before(async () => {
  delete globalThis.localStorage;
  globalThis.document = { querySelector: () => null, documentElement: {} };
  vite = await createServer({
    root: fileURLToPath(new URL('../../../', import.meta.url)),
    server: { middlewareMode: true, watch: null, hmr: false },
    logLevel: 'error',
  });
  ({ BLOCKS, houseBlocks } = await vite.ssrLoadModule('/src/maison/lib/accueil.svelte.js'));
});

after(async () => {
  await vite?.close();
  delete globalThis.document;
});

test('the names home lists come from the registry, in the house order', () => {
  assert.deepEqual(homeNames(), ['warmth', 'lights', 'energy', 'charts', 'routines', 'climate', 'robot', 'doorbell', 'remote', 'outdoor']);
  assert.deepEqual(HOME_CARDS, homeNames());
});

test('a name of home stands for its blocks', () => {
  assert.deepEqual(blocksOf('lights'), ['lights', 'scenes', 'mood']);
  assert.deepEqual(blocksOf('outdoor'), ['outside']);
  assert.deepEqual(blocksOf('nothing'), []);
});

test('the blocks keep their place and size', () => {
  assert.deepEqual(BLOCKS, [
    { id: 'warmth', wide: true, first: true },
    { id: 'weather' },
    { id: 'lights', wide: true },
    { id: 'scenes', wide: true },
    { id: 'mood', wide: true },
    { id: 'energy' },
    { id: 'charts' },
    { id: 'routines' },
    { id: 'climate', wide: true },
    { id: 'robot' },
    { id: 'doorbell' },
    { id: 'remote', tiny: true },
    { id: 'outside', tiny: true },
  ]);
  assert.deepEqual(houseBlocks(['energy', 'lights', 'custom:x', 'outdoor'], ['x']), ['energy', 'weather', 'lights', 'scenes', 'mood', 'custom:x', 'outside']);
});

test('a card is shown when the house has what it reads', () => {
  const none = { cfg: { favorites: {} }, out: {}, mood: null, robots: [], bell: null, pageOn: () => false };
  const shown = accueilCards().filter((c) => cardShown(c.id, none)).map((c) => c.id);
  assert.deepEqual(shown, ['lights', 'scenes', 'routines']);
  const all = {
    cfg: { favorites: { warmth: 'a:t', climate: [{ id: 'c' }] }, charts: [{}] },
    out: { weather: 'm:w' },
    mood: { name: 'Salon' },
    robots: [{ id: 'r' }],
    bell: { id: 'cam' },
    pageOn: () => true,
  };
  assert.equal(accueilCards().filter((c) => cardShown(c.id, all)).length, accueilCards().length);
  assert.equal(cardShown('unknown', none), true, 'not the registry\'s to judge');
});

test('a card is declared once, with a plain id', () => {
  assert.throws(() => registerCard({ id: 'lights' }), /twice/);
  assert.throws(() => registerCard({ id: 'custom:x' }), /plain id/);
  assert.throws(() => registerCard({}), /plain id/);
  assert.equal(accueilCard('energy').home, 'energy');
  assert.equal(accueilCard('nope'), null);
});
