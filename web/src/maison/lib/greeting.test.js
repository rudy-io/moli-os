import { test } from 'node:test';
import assert from 'node:assert/strict';
import { personOf, aheadFor, mayGreet, spoken, join } from './greeting.js';

const calendars = [
  { id: 'famille', name: 'Famille' },
  { id: 'alice', name: 'Alice' },
  { id: 'eloise-travail', name: 'Éloïse (travail)', person: 'Éloïse' },
  { id: 'bob', name: 'Bob' },
];

test('a recognised name is a calendar person, accents aside', () => {
  assert.equal(personOf('Eloise', calendars), 'Éloïse');
  assert.equal(personOf('alice', calendars), 'Alice');
  assert.equal(personOf('Mamie', calendars), null);
  assert.equal(personOf('Famille', calendars), null);
  assert.equal(personOf('', calendars), null);
});

test("what is ahead: one's own and the family's, not over, timed first", () => {
  const now = new Date(2026, 11, 12, 8, 50);
  const events = [
    { calendar: 'famille', name: 'Plateau de foot', all_day: false, start: '2026-12-12T09:30', end: '2026-12-12T11:30' },
    { calendar: 'famille', name: 'Plateau de foot', all_day: false, start: '2026-12-12T09:30', end: '2026-12-12T11:30' },
    { calendar: 'alice', name: 'Piscine', all_day: false, start: '2026-12-12T07:00', end: '2026-12-12T08:00' },
    { calendar: 'alice', name: 'Anniversaire', all_day: true, start: '2026-12-12', end: '2026-12-13' },
    { calendar: 'bob', name: 'Dentiste', all_day: false, start: '2026-12-12T10:00', end: '2026-12-12T11:00' },
    { calendar: 'alice', name: 'Demain', all_day: false, start: '2026-12-13T10:00', end: '2026-12-13T11:00' },
  ];
  assert.deepEqual(aheadFor('Alice', calendars, events, now), [
    { name: 'Plateau de foot', time: '09:30' },
    { name: 'Anniversaire', time: null },
  ]);
  assert.deepEqual(aheadFor('Bob', calendars, [], now), []);
});

test('once a day per person, never at night', () => {
  const morning = new Date(2026, 11, 12, 8, 0);
  assert.equal(mayGreet('Alice', {}, morning), true);
  const said = spoken('Alice', {}, morning);
  assert.equal(mayGreet('alice', said, new Date(2026, 11, 12, 17, 0)), false);
  assert.equal(mayGreet('Alice', said, new Date(2026, 11, 13, 8, 0)), true);
  assert.equal(mayGreet('Bob', said, new Date(2026, 11, 12, 22, 0)), false);
  assert.equal(mayGreet('Bob', said, new Date(2026, 11, 12, 5, 0)), false);
});

test('two people together: one greeting, nothing twice', () => {
  const one = join(null, 'Alice', [{ name: 'Foot', time: '09:30' }]);
  const two = join(one, 'Éloïse', [{ name: 'foot', time: '09:30' }, { name: 'Appeler la garde', time: '10:00' }]);
  assert.deepEqual(two, {
    names: ['Alice', 'Éloïse'],
    items: [
      { name: 'Foot', time: '09:30' },
      { name: 'Appeler la garde', time: '10:00' },
    ],
  });
  assert.deepEqual(join(two, 'Alice', []).names, ['Alice', 'Éloïse']);
});
