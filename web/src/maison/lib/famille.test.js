import { test } from 'node:test';
import assert from 'node:assert/strict';
import { byDay } from './agenda.js';
import { weekday, choresOf, stepsOf, countdowns, asAgenda, withFamily, ingredientsOf, momentOf, schedulesOn, holidayOn, piecesOf, hourOf } from './famille.js';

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
  // Several days: all day long, to the end of its last day.
  const ski = asAgenda([{ id: 's', name: 'Ski', day: '2027-02-13', last: '2027-02-20', start: null, end: null, people: [], quiet: true }], calendars);
  assert.deepEqual([ski[0].start, ski[0].end, ski[0].all_day], ['2027-02-13', '2027-02-21', true]);
});

test('a house without a declared calendar still sees its own events', () => {
  for (const none of [undefined, []]) {
    const calendars = withFamily(none, 'Famille');
    const events = asAgenda([{ id: 'a', name: 'Dentiste', day: '2026-12-23', start: '10:00', end: '11:00', people: ['Alex'] }], calendars);
    const shown = byDay({ calendars, events }, ['2026-12-23']).get('2026-12-23');
    assert.deepEqual(shown.map((e) => [e.name, e.hour, e.person, e.moli]), [['Dentiste', '10:00', 'Famille', 'a']]);
  }
  const declared = [{ instance: 'c', id: 'x', name: 'Alex' }];
  assert.equal(withFamily(declared, 'Famille'), declared);
});

test('a schedule: its weekdays, the first Wednesday of the month, never on holidays', () => {
  const b = {
    schedules: [
      { id: 'c', name: 'Crèche', person: 'Sam', start: '08:30', end: '17:00', days: [1, 2, 4, 5], monthly: [{ weekday: 3, nth: 1 }], school: false, off: ['2027-01-11'], changed: { '2027-01-12': { start: '08:30', end: '12:00' } } },
      { id: 'e', name: 'École', person: 'Alex', start: '08:45', end: '16:30', days: [1, 2, 4, 5], monthly: [{ weekday: 5, nth: -1 }], school: true, off: [], changed: {} },
    ],
  };
  const holidays = [{ name: 'Vacances de Noël', from: '2026-12-19', until: '2027-01-04' }];
  const names = (day, closed) => schedulesOn(b, day, holidays, closed).map((s) => `${s.name} ${s.start}-${s.end}`);
  // Wednesday 6 January 2027: the first of the month (school holidays over).
  assert.deepEqual(names('2027-01-06'), ['Crèche 08:30-17:00']);
  assert.deepEqual(names('2027-01-13'), []); // the second Wednesday
  assert.deepEqual(names('2027-01-08'), ['École 08:45-16:30', 'Crèche 08:30-17:00']);
  assert.deepEqual(names('2027-01-11'), ['École 08:45-16:30']); // a day off
  assert.deepEqual(names('2027-01-12'), ['École 08:45-16:30', 'Crèche 08:30-12:00']); // other hours
  assert.deepEqual(names('2026-12-21'), ['Crèche 08:30-17:00']); // school holidays
  assert.deepEqual(names('2026-12-21', new Set(['2026-12-21'])), []); // a public holiday
  assert.equal(holidayOn(holidays, '2027-01-03'), 'Vacances de Noël');
  assert.equal(holidayOn(holidays, '2027-01-04'), null);
});

test('the comings and goings of a day, the car shared', () => {
  const week = [1, 2, 3, 4, 5];
  const b = {
    schedules: [
      { id: 'e', name: 'École', person: 'Alex', start: '08:30', end: '17:00', days: week, travel: 10, rides: { 1: { drop: 'Kim', pick: 'Lou' } } },
      { id: 'c', name: 'Crèche', person: 'Sam', start: '08:30', end: '17:00', days: week, travel: 10, rides: { 1: { drop: 'Kim', pick: 'Lou' } } },
      { id: 't', name: 'Travail', person: 'Lou', start: '09:00', end: '17:00', days: week, travel: 15 },
      { id: 'm', name: 'Bureau', person: 'Kim', start: '09:00', end: '17:00', days: week, travel: 0 },
    ],
  };
  const show = (day) =>
    piecesOf(schedulesOn(b, day), ['Kim', 'Lou']).map((p) => `${p.kind} ${hourOf(p.from)}-${hourOf(p.to)} ${[...p.people].sort().join('+')}`);
  // Monday: Kim drives them there and comes back to work at home; Lou
  // leaves work at 16:45 to fetch them, and all go home.
  assert.deepEqual(show('2027-01-11'), [
    'ride 08:20-08:30 Alex+Kim+Sam',
    'place 08:30-17:00 Alex+Sam',
    'ride 08:30-08:40 Kim',
    'ride 08:45-09:00 Lou',
    'place 09:00-17:00 Kim+Lou',
    'ride 16:45-17:00 Lou',
    'ride 17:00-17:10 Alex+Lou+Sam',
  ]);
  // Tuesday: nobody chosen to drive; Lou's own trips.
  assert.deepEqual(show('2027-01-12'), [
    'ride 08:20-08:30 Alex+Sam',
    'place 08:30-17:00 Alex+Sam',
    'ride 08:45-09:00 Lou',
    'place 09:00-17:00 Kim+Lou',
    'ride 17:00-17:15 Lou',
    'ride 17:00-17:10 Alex+Sam',
  ]);
  // Side by side, never on top of each other.
  const pieces = piecesOf(schedulesOn(b, '2027-01-11'), ['Kim', 'Lou']);
  for (const a of pieces) for (const c of pieces) if (a !== c && a.lane === c.lane) assert.ok(a.to <= c.from || c.to <= a.from);
  // A day's other driver.
  b.schedules[0].changed = { '2027-01-11': { start: '08:30', end: '17:00', drop: 'Lou' } };
  assert.equal(schedulesOn(b, '2027-01-11')[0].drop, 'Lou');
});
