import { test } from 'node:test';
import assert from 'node:assert/strict';
import { BRICKS, brickOf, bricksOff, brickOn, withBricks, bricksState, pageShown } from './bricks.js';

const tabs = (...paths) => paths.map((path) => ({ path }));

test('give each page to one brick at most, and never the house itself', () => {
  const owned = BRICKS.flatMap((b) => b.tabs);
  assert.equal(new Set(owned).size, owned.length);
  for (const path of ['', 'pieces', 'systeme']) assert.equal(brickOf(path), null);
  assert.equal(brickOf('parc'), 'serveurs');
  assert.equal(brickOf('tableau'), 'tableau');
  assert.equal(brickOf('cellier'), 'cellier');
  assert.equal(brickOf('famille'), 'famille');
  assert.equal(brickOf('calendrier'), 'calendrier');
});

test('read the switched-off list, ignoring what is not a word', () => {
  assert.deepEqual([...bricksOff({ bricks: { off: ['plan', 3, null] } })], ['plan']);
  assert.equal(bricksOff({ bricks: { off: 'plan' } }).size, 0);
  assert.equal(bricksOff(null).size, 0);
  assert.equal(brickOn('plan', { bricks: { off: ['plan'] } }), false);
  assert.equal(brickOn('voix', { bricks: { off: ['plan'] } }), true);
});

test('take a switched-off brick out of the menu, every page of it', () => {
  const menu = tabs('', 'moli', 'infra', 'parc', 'pieces', 'plan');
  const left = withBricks(menu, { bricks: { off: ['serveurs', 'assistant'] } }).map((t) => t.path);
  assert.deepEqual(left, ['', 'pieces', 'plan']);
  assert.deepEqual(withBricks(menu, {}), menu);
});

test('tell the settings which bricks have something to show now', () => {
  const state = bricksState({ bricks: { off: ['plan'] } }, tabs('', 'plan', 'parc'));
  const of = (id) => state.find((b) => b.id === id);
  assert.deepEqual([of('plan').on, of('plan').present], [false, true]);
  assert.deepEqual([of('serveurs').on, of('serveurs').present], [true, true]);
  assert.deepEqual([of('impression').on, of('impression').present], [true, false]);
});

test('a home block follows its page: something to show and its brick on', () => {
  assert.equal(pageShown('salon', ['salon'], {}), true);
  assert.equal(pageShown('salon', [], {}), false);
  assert.equal(pageShown('salon', ['salon'], { bricks: { off: ['salon'] } }), false);
  assert.equal(pageShown('pieces', ['pieces'], { bricks: { off: ['salon'] } }), true);
});
