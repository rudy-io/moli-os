import { test } from 'node:test';
import assert from 'node:assert/strict';
import { calendarPresent, entries, byMonth, monthName, span, ongoing } from './calendars.js';

const data = {
  today: '2026-12-04',
  until: '2027-12-04',
  calendars: [
    { id: 'vacances', name: 'Vacances scolaires', quiet: true, read: true, events: [{ name: 'Vacances de Noël', first: '2026-12-19', last: '2027-01-03' }], more: false },
    { id: 'conges', name: 'Congés', quiet: false, read: true, events: [{ name: 'Congés', first: '2026-12-01', last: '2026-12-07' }], more: false },
    { id: 'absent', name: 'Absent', quiet: true, read: false, problem: 'introuvable', events: [], more: false },
  ],
  holidays: [
    { day: '2026-12-25', name: 'Noël' },
    { day: '2027-01-01', name: "Jour de l'an" },
  ],
};

test('the card shows only with a calendar driver', () => {
  assert.equal(calendarPresent([{ kind: 'calendar' }, { kind: 'z2m' }]), true);
  assert.equal(calendarPresent([{ kind: 'z2m' }]), false);
  assert.equal(calendarPresent(undefined), false);
});

test('events and holidays come in date order, each with its calendar', () => {
  const items = entries(data);
  assert.deepEqual(
    items.map((i) => [i.first, i.name]),
    [
      ['2026-12-01', 'Congés'],
      ['2026-12-19', 'Vacances de Noël'],
      ['2026-12-25', 'Noël'],
      ['2027-01-01', "Jour de l'an"],
    ],
  );
  const [leave, school, christmas] = items;
  assert.equal(leave.index, 1);
  assert.equal(leave.quiet, false);
  assert.equal(school.index, 0);
  assert.equal(school.quiet, true, 'an event of a quiet calendar makes the day quiet');
  assert.equal(christmas.holiday, true);
  assert.equal(christmas.quiet, true, 'a holiday is a quiet day');
  assert.deepEqual(entries(null), []);
  assert.deepEqual(entries({}), []);
});

test('the lines are grouped by the month they start in', () => {
  const months = byMonth(entries(data));
  assert.deepEqual(
    months.map((m) => [m.key, m.items.length]),
    [
      ['2026-12', 3],
      ['2027-01', 1],
    ],
  );
  assert.equal(monthName('2026-12', 'fr'), 'décembre 2026');
});

test('a span reads as one day or from one day to another', () => {
  assert.equal(span({ first: '2026-12-25', last: '2026-12-25' }, 'fr'), '25 déc.');
  assert.equal(span({ first: '2026-12-19', last: '2027-01-03' }, 'fr'), '19 déc. → 3 janv.');
});

test('a line begun before today and not over is happening', () => {
  assert.equal(ongoing({ first: '2026-12-01', last: '2026-12-07' }, '2026-12-04'), true);
  assert.equal(ongoing({ first: '2026-12-19', last: '2027-01-03' }, '2026-12-04'), false);
  assert.equal(ongoing({ first: '2026-12-04', last: '2026-12-04' }, '2026-12-04'), true);
  assert.equal(ongoing({ first: '2026-12-04', last: '2026-12-04' }, null), false);
});
