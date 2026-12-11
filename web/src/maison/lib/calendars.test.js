import { test } from 'node:test';
import assert from 'node:assert/strict';
import { calendarPresent, entries, byMonth, monthName, span, ongoing, reminder, reminderText, weekends } from './calendars.js';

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

test('the Accueil’s reminder: a holiday or a quiet day, three weeks ahead at most', () => {
  const data = {
    today: '2026-12-11',
    calendars: [
      { name: 'Vacances', quiet: true, events: [{ name: 'Vacances de Noël', first: '2026-12-19', last: '2027-01-03' }] },
      { name: 'Anniversaires', quiet: false, events: [{ name: 'Mamie', first: '2026-12-12', last: '2026-12-12' }] },
    ],
    holidays: [{ name: 'Noël', day: '2026-12-25' }],
  };
  // By default: quiet calendars and holidays, not « Mamie ».
  assert.deepEqual(pick(reminder(data)), { name: 'Vacances de Noël', days: 8 });
  // home.json `reminders` names the calendars, `holidays` the holidays.
  assert.deepEqual(pick(reminder(data, ['Anniversaires'])), { name: 'Mamie', days: 1 });
  assert.deepEqual(pick(reminder(data, ['holidays'])), { name: 'Noël', days: 14 });
  assert.equal(reminder(data, false), null, 'none wanted');
  assert.equal(reminder(data, ['Vacances'], '2026-11-01'), null, 'more than three weeks ahead: silent');
  // Under way: today.
  assert.deepEqual(pick(reminder(data, null, '2026-12-28')), { name: 'Vacances de Noël', days: 0 });
  assert.equal(reminder(data, null, '2027-01-04'), null, 'over');
  assert.equal(reminder(null), null);
});

test('the reminder in words', () => {
  const t = (key, p) => `${key}|${JSON.stringify(p)}`;
  assert.match(reminderText({ name: 'Vacances', first: '2026-12-19', last: '2027-01-03', days: 8 }, t, 'fr'), /rappel_dans\|.*"count":8/);
  assert.match(reminderText({ name: 'Noël', first: '2026-12-25', last: '2026-12-25', days: 1, holiday: true }, t, 'fr'), /rappel_demain\|.*rappel_ferie/);
  assert.match(reminderText({ name: 'Vacances', first: '2026-12-19', last: '2027-01-03', days: 0 }, t, 'fr'), /rappel_jusqua\|.*"date":"3 janv\."/);
  assert.match(reminderText({ name: 'Congé', first: '2026-12-11', last: '2026-12-11', days: 0 }, t, 'fr'), /rappel_aujourdhui/);
  assert.equal(reminderText(null, t, 'fr'), '');
});

const pick = (r) => (r ? { name: r.name, days: r.days } : r);
test('an event of the house’s own calendar keeps its uid, to be removed', () => {
  const list = entries({
    today: '2026-12-11',
    calendars: [
      { instance: 'cal', id: 'maison', name: 'Maison', managed: true, events: [{ name: 'Congés', first: '2026-12-21', last: '2026-12-24', uid: '1-2@moli' }] },
      { instance: 'cal', id: 'vacances', name: 'Vacances', quiet: true, events: [{ name: 'Noël', first: '2026-12-19', last: '2027-01-03' }] },
    ],
    holidays: [],
  });
  assert.deepEqual(list.map((e) => [e.name, e.uid, e.instance]), [['Noël', null, 'cal'], ['Congés', '1-2@moli', 'cal']]);
});

test('an event quiet by itself makes a quiet line, its calendar or not', () => {
  const list = entries({
    today: '2026-12-11',
    calendars: [{ instance: 'cal', id: 'maison', name: 'Maison', managed: true, quiet: false, events: [
      { name: 'Congés', first: '2026-12-21', last: '2026-12-24', uid: 'a', quiet: true },
      { name: 'Visite', first: '2026-12-15', last: '2026-12-15', uid: 'b' },
    ] }],
    holidays: [],
  });
  assert.deepEqual(list.map((e) => [e.name, e.quiet]), [['Visite', false], ['Congés', true]]);
});

test('the weekends of a month, from today on', () => {
  assert.equal(weekends('2026-12', '2026-12-01', '2027-12-01'), '5-6, 12-13, 19-20, 26-27');
  assert.equal(weekends('2026-12', '2026-12-11', '2027-12-01'), '12-13, 19-20, 26-27', 'from today');
  assert.equal(weekends('2026-11', '2026-11-01', '2027-12-01'), '1, 7-8, 14-15, 21-22, 28-29', 'a month starting on a Sunday');
  assert.equal(weekends('2027-12', '2026-12-11', '2027-12-05'), '4-5', 'until the end of the twelve months');
  assert.equal(weekends('2026-12', '2026-12-28', '2027-12-01'), '');
});

test('every month of the twelve is there, even one with no event', () => {
  const months = byMonth([{ first: '2027-02-13', last: '2027-02-28', name: 'Hiver' }], '2026-12-11', '2027-03-10');
  assert.deepEqual(months.map((m) => [m.key, m.items.length]), [['2026-12', 0], ['2027-01', 0], ['2027-02', 1], ['2027-03', 0]]);
});
