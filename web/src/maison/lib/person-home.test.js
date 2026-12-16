import { test } from 'node:test';
import assert from 'node:assert/strict';
import { cutPoint, personHome, personTabs, shownPerson } from './person-home.js';
import { kelvinOf, levelFor, percentOf } from './lamp-looks.js';

const config = {
  people: {
    alex: {
      name: 'Alex',
      menu: ['cameras', 'salon'],
      page: [
        { kind: 'buttons', items: [{ point: 'plug:tree/on', name: 'Tree' }, { page: 'salon', name: 'TV' }, { off: ['hue:a'], name: 'Off' }, { point: 'scenes:house/scene', value: 'calm' }, { name: 'nothing' }, null] },
        { kind: 'light', name: 'Living room', lights: ['hue:a', 'z2m:b'] },
        { kind: 'lights', items: [{ id: 'hue:c' }, {}] },
        { kind: 'climate' },
        { kind: 'climate', id: 'ac:1' },
        { kind: 'warmth' },
        { kind: 'aquarium' },
      ],
    },
    sam: { page: [] },
    kim: 'all',
  },
};

test('a person with a page gets it, what it cannot draw left out', () => {
  const mine = personHome(config, 'alex');
  assert.deepEqual(mine.blocks.map((b) => b.kind), ['buttons', 'light', 'lights', 'climate', 'warmth']);
  assert.deepEqual(mine.blocks[0].items.map((b) => b.does), ['switch', 'open', 'off', 'set']);
  assert.equal(mine.blocks[0].items[0].id, 'plug:tree');
  assert.equal(mine.blocks[2].items.length, 1);
  assert.equal(mine.blocks[3].id, 'ac:1');
});

test('anyone else keeps the house Accueil', () => {
  for (const id of ['sam', 'kim', 'nobody', 'toString', null, undefined]) assert.equal(personHome(config, id), null, String(id));
  assert.equal(personHome({}, 'alex'), null);
  assert.equal(personHome(null, 'alex'), null);
});

test('the address says whose page is shown', () => {
  assert.equal(shownPerson(config, '', 'alex').id, 'alex');
  assert.equal(shownPerson(config, '', 'sam'), null);
  assert.equal(shownPerson(config, '', undefined), null);
  assert.equal(shownPerson(config, 'accueil', 'alex'), null);
  assert.equal(shownPerson(config, 'ecran/alex', 'sam').id, 'alex');
  assert.equal(shownPerson(config, 'ecran/nobody', 'alex'), null);
  assert.equal(shownPerson(config, 'ecran', 'alex'), null);
});

test('the menu is theirs on their pages, the house one elsewhere', () => {
  const tabs = ['', 'moli', 'salon', 'pieces', 'cameras'].map((path) => ({ path }));
  const mine = personHome(config, 'alex');
  const paths = (page) => personTabs(tabs, mine, page)?.map((tab) => tab.path) ?? null;
  assert.deepEqual(paths(''), ['', 'cameras', 'salon']);
  assert.deepEqual(paths('salon'), ['', 'cameras', 'salon']);
  assert.equal(paths('accueil'), null);
  assert.equal(paths('pieces'), null);
  // A tab the house has nothing for is not invented.
  assert.deepEqual(personTabs(tabs.slice(0, 3), mine, '').map((tab) => tab.path), ['', 'salon']);
  assert.equal(personTabs(tabs, null, ''), null);
  assert.equal(personTabs(tabs, { ...mine, menu: null }, ''), null);
});

test('a point is cut at its last slash', () => {
  assert.deepEqual(cutPoint('tv:a/b/power'), { id: 'tv:a/b', key: 'power' });
  for (const bad of ['power', '/power', 'tv:a/', null, undefined]) assert.equal(cutPoint(bad), null);
});

test('a level and a white read on each lamp own scale', () => {
  const lamp = (max, temp) => ({ points: [{ key: 'brightness', kind: { min: 0, max }, access: { write: true } }, { key: 'color_temp', ...temp, access: { write: true } }] });
  const hue = lamp(100, { unit: 'mired', kind: { min: 153, max: 500 } });
  const zigbee = lamp(254, { unit: 'K', kind: { min: 2000, max: 6500 } });
  assert.equal(levelFor(hue, 40), 40);
  assert.equal(levelFor(zigbee, 100), 254);
  assert.equal(percentOf(zigbee, 127), 50);
  assert.equal(percentOf(hue, null), null);
  const showing = (d, color_temp, color) => ({ ...d, state: { color_temp, color } });
  assert.equal(kelvinOf(showing(hue, { value: 250, ts: 1000 }, { value: '#ffecbb', ts: 1000 })), 4000);
  assert.equal(kelvinOf(showing(zigbee, { value: 2700, ts: 1000 })), 2700);
  // In colour, a lamp says no white, or still says the one it had before.
  assert.equal(kelvinOf(showing(hue, { value: null, ts: 1000 }, { value: '#ff7a00', ts: 1000 })), null);
  assert.equal(kelvinOf(showing(zigbee, { value: 4000, ts: 1000 }, { value: '#ff4400', ts: 90_000 })), null);
  assert.equal(kelvinOf(null), null);
});
