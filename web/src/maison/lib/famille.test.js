import { test } from 'node:test';
import assert from 'node:assert/strict';
import { weekday, choresOf, stepsOf, countdowns, asAgenda, ingredientsOf, momentOf } from './famille.js';

const book = {
  chores: [
    { id: 'a', name: 'Mettre la table', person: 'Alex', days: [], stars: 1 },
    { id: 'b', name: 'Sortir le chien', person: 'Alex', days: [3], stars: 2 },
    { id: 'c', name: 'Ranger', person: 'Sam', days: [], stars: 1 },
  ],
  done: [{ chore: 'a', person: 'Alex', day: '2026-12-09', stars: 1 }],
  routines: [{ id: 'r', name: 'Matin', person: 'Alex', when: 'matin', steps: [{ name: 'Dents' }, { name: 'Habits' }] }],
  steps: [{ routine: 'r', step: 1, day: '2026-12-09' }],
  countdowns: [
    { id: 'n', name: 'Noël', day: '2026-12-25' },
    { id: 'p', name: 'Passé', day: '2026-12-01' },
    { id: 'v', name: 'Vacances', day: '2026-12-19' },
  ],
};

test('the days of the week, Monday first', () => {
  assert.equal(weekday('2026-12-07'), 1);
  assert.equal(weekday('2026-12-09'), 3);
  assert.equal(weekday('2026-12-13'), 7);
});

test('a person\'s chores of a day, done or not', () => {
  const wed = choresOf(book, 'Alex', '2026-12-09');
  assert.deepEqual(wed.map((c) => [c.id, c.done]), [['a', true], ['b', false]]);
  assert.deepEqual(choresOf(book, 'Alex', '2026-12-10').map((c) => c.id), ['a']);
});

test('steps ticked, countdowns to come, moments', () => {
  assert.deepEqual(stepsOf(book, book.routines[0], '2026-12-09').map((s) => s.done), [false, true]);
  assert.deepEqual(countdowns(book, '2026-12-09').map((c) => [c.name, c.left]), [['Vacances', 10], ['Noël', 16]]);
  assert.equal(momentOf(7), 'matin');
  assert.equal(momentOf(20), 'soir');
  assert.deepEqual(ingredientsOf(' pâtes, tomates ;; basilic\n'), ['pâtes', 'tomates', 'basilic']);
});

test('the family\'s own events go in their people\'s calendars', () => {
  const calendars = [
    { instance: 'agenda', id: 'famille', name: 'Famille', person: 'Famille' },
    { instance: 'agenda', id: 'p1', name: 'Alex (perso)', person: 'Alex' },
    { instance: 'agenda', id: 'p2', name: 'Sam', person: 'Sam' },
  ];
  const events = [
    { id: 'x', name: 'Spectacle', day: '2026-12-18', start: '17:00', end: null, people: ['alex', 'Sam'] },
    { id: 'y', name: 'Sortie', day: '2026-12-19', start: null, end: null, people: [] },
    { id: 'z', name: 'Piscine', day: '2026-12-20', start: '10:00', end: '11:30', people: ['Personne'] },
  ];
  const got = asAgenda(events, calendars);
  assert.deepEqual(got.map((e) => [e.calendar, e.start, e.end, e.all_day]), [
    ['p1', '2026-12-18T17:00', '2026-12-18T18:00', false],
    ['p2', '2026-12-18T17:00', '2026-12-18T18:00', false],
    ['famille', '2026-12-19', '2026-12-20', true],
    ['famille', '2026-12-20T10:00', '2026-12-20T11:30', false],
  ]);
  assert.equal(got[0].moli, 'x');
});
