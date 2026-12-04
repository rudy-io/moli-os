import { test } from 'node:test';
import assert from 'node:assert/strict';
import { homeFromQuery, readIdle, idleDue } from './screen-home.js';

test('the address may set the home page and the delay', () => {
  assert.deepEqual(homeFromQuery('?accueil=calendrier&retour=5'), { page: 'calendrier', idle: 5 });
  assert.deepEqual(homeFromQuery('?accueil='), { page: '' });
  assert.deepEqual(homeFromQuery('?accueil=accueil'), { page: '' });
  assert.equal(homeFromQuery(''), null);
  assert.equal(homeFromQuery('?autre=1'), null);
  // Not a page: ignored, never put in the address bar.
  assert.equal(homeFromQuery('?accueil=javascript:alert(1)'), null);
  assert.deepEqual(homeFromQuery('?retour=beaucoup'), { idle: 0 });
});

test('a saved delay reads as minutes or never', () => {
  assert.equal(readIdle('5'), 5);
  assert.equal(readIdle(null), 0);
  assert.equal(readIdle('-3'), 0);
  assert.equal(readIdle('2.5'), 0);
});

test('back home only when left alone long enough elsewhere', () => {
  const base = { idle: 5, touched: 0, now: 6 * 60_000, route: 'plan', home: 'calendrier', busy: false };
  assert.equal(idleDue(base), true);
  assert.equal(idleDue({ ...base, now: 4 * 60_000 }), false, 'touched recently');
  assert.equal(idleDue({ ...base, route: 'calendrier' }), false, 'already home');
  assert.equal(idleDue({ ...base, route: 'calendrier/x' }), true, 'a sub-page of home is not home');
  assert.equal(idleDue({ ...base, busy: true }), false, 'something open');
  assert.equal(idleDue({ ...base, idle: 0 }), false, 'never');
  assert.equal(idleDue({ ...base, home: '', route: '' }), false, 'the house\'s home');
  assert.equal(idleDue({ ...base, home: '', route: 'plan' }), true);
});
