import { test } from 'node:test';
import assert from 'node:assert/strict';
import { firstStepsShown, hasFavorites } from './first-steps.js';

const base = {
  connected: true,
  devices: [{ id: 'z2m:a' }, { id: 'z2m:b', room: 'Salon' }],
  hidden: () => false,
  roomOf: () => null,
  config: {},
};

test('first steps show for a house with nothing in a room and no favorites', () => {
  assert.equal(firstStepsShown(base), true);
});

test('first steps go with the first device in a room', () => {
  assert.equal(firstStepsShown({ ...base, roomOf: (d) => d.room ?? null }), false);
});

test('a hidden device in a room does not count', () => {
  assert.equal(firstStepsShown({ ...base, roomOf: (d) => d.room ?? null, hidden: (id) => id === 'z2m:b' }), true);
});

test('first steps go once the house chose favorites, even without rooms', () => {
  assert.equal(firstStepsShown({ ...base, config: { favorites: { switches: [{ id: 'z2m:a' }] } } }), false);
});

test('first steps stay hidden while not connected', () => {
  assert.equal(firstStepsShown({ ...base, connected: false }), false);
});

test('only non-empty favorite lists count', () => {
  assert.equal(hasFavorites({ favorites: { cameras: [], switches: [] } }), false);
  assert.equal(hasFavorites({ favorites: { cameras: [{ id: 'frigate:eye' }] } }), true);
  assert.equal(hasFavorites({ favorites: 'odd' }), false);
  assert.equal(hasFavorites(null), false);
});
