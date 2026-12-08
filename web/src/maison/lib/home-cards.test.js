import { test } from 'node:test';
import assert from 'node:assert/strict';
import { homeList, homeSlots, HOME_CARDS, cardsOnTop, customCard } from './home-cards.js';

test('without a list, the Accueil stays as it was', () => {
  assert.equal(homeList(undefined), null);
  assert.equal(homeList({ lights: false }), null);
  assert.deepEqual(homeSlots(undefined), ['lights', { side: ['energy', 'charts', 'routines'] }, 'climate', 'robot', 'doorbell', 'remote', 'outdoor']);
});

test('a list shows its cards only, in its order', () => {
  assert.deepEqual(homeSlots(['doorbell', 'energy', 'outdoor']), ['doorbell', { side: ['energy'] }, 'outdoor']);
  assert.ok(!homeSlots(['energy']).includes('lights'), 'the lights card can go');
});

test('the side column goes where its first card is, its cards in the list order', () => {
  assert.deepEqual(homeSlots(['routines', 'lights', 'energy']), [{ side: ['routines', 'energy'] }, 'lights']);
});

test('unknown names, repeats and non-names are left out', () => {
  assert.deepEqual(homeList(['energy', 'lumieres', 'energy', 3, null, 'remote']), ['energy', 'remote']);
  assert.deepEqual(homeSlots([]), [], 'an empty list: nothing but the alerts above');
});

test('every card has a name', () => {
  assert.equal(new Set(HOME_CARDS).size, HOME_CARDS.length);
});

test('the house’s own cards sit under the shortcuts, or where `home` puts them', () => {
  const cards = [{ id: 'entrees-sorties' }, { id: 'jardin' }];
  assert.deepEqual(cardsOnTop(undefined, cards), cards, 'no list: under the shortcuts');
  assert.deepEqual(cardsOnTop(['energy'], cards), [], 'a list: only where it says');
  const slots = homeSlots(['custom:jardin', 'energy', 'custom:inconnue'], ['entrees-sorties', 'jardin']);
  assert.deepEqual(slots, ['custom:jardin', { side: ['energy'] }], 'an unknown card is left out');
  assert.equal(customCard(slots[0], cards), cards[1]);
  assert.equal(customCard('lights', cards), null);
});
