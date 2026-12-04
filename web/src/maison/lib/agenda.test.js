import { test } from 'node:test';
import assert from 'node:assert/strict';
import { addDays, monday, span, step, legend, covers, byDay, daysOf, waiting, readHiddenCalendars, PALETTE } from './agenda.js';

const data = {
  today: '2026-12-04',
  calendars: [
    { instance: 'agenda', id: 'famille', name: 'Famille', online: true, address: true, read: true },
    { instance: 'agenda', id: 'ecole', name: 'École', color: '#112233', online: false, read: true },
    { instance: 'agenda', id: 'travail', name: 'Travail', online: true, address: false, read: false },
  ],
  events: [
    { instance: 'agenda', calendar: 'famille', name: 'Judo', location: 'Gymnase', all_day: false, start: '2026-12-09T17:00', end: '2026-12-09T18:00' },
    { instance: 'agenda', calendar: 'ecole', name: 'Vacances', all_day: true, start: '2026-12-19', end: '2027-01-04' },
    { instance: 'agenda', calendar: 'famille', name: 'Réveillon', all_day: false, start: '2026-12-31T20:00', end: '2027-01-01T02:00' },
    { instance: 'agenda', calendar: 'famille', name: 'Soirée', all_day: false, start: '2026-12-09T20:00', end: '2026-12-10T00:00' },
  ],
  holidays: [{ day: '2026-12-25', name: 'Noël' }],
};

test('days move across months and years', () => {
  assert.equal(addDays('2026-12-31', 1), '2027-01-01');
  assert.equal(addDays('2027-03-01', -1), '2027-02-28');
  // Summer time does not shift a day.
  assert.equal(addDays('2027-03-27', 2), '2027-03-29');
  assert.equal(monday('2026-12-06'), '2026-11-30');
  assert.equal(monday('2026-11-30'), '2026-11-30');
});

test('each view asks for its days', () => {
  assert.deepEqual(span('jour', '2026-12-04'), { from: '2026-12-04', days: 1 });
  assert.deepEqual(span('semaine', '2026-12-04'), { from: '2026-12-04', days: 7 });
  // December 2026: from Monday 30 November, five weeks to Sunday 3 January.
  assert.deepEqual(span('mois', '2026-12-17'), { from: '2026-11-30', days: 35 });
  // February 2027 starts on a Monday: four weeks.
  assert.deepEqual(span('mois', '2027-02-10'), { from: '2027-02-01', days: 28 });
  assert.equal(step('mois', '2026-12-17', 1), '2027-01-01');
  assert.equal(step('semaine', '2026-12-04', -1), '2026-11-27');
  assert.equal(step('jour', '2026-12-31', 1), '2027-01-01');
});

test('each calendar has its colour, its own or the palette\'s', () => {
  const l = legend(data.calendars);
  assert.equal(l[0].color, PALETTE[0]);
  assert.equal(l[1].color, '#112233');
  assert.equal(l[2].key, 'agenda:travail');
  assert.deepEqual(waiting(data.calendars).map((c) => c.id), ['travail']);
});

test('an event covers the days it touches, not the one where it ends at midnight', () => {
  assert.deepEqual(covers(data.events[1]), ['2026-12-19', '2027-01-03']);
  assert.deepEqual(covers(data.events[2]), ['2026-12-31', '2027-01-01']);
  assert.deepEqual(covers(data.events[3]), ['2026-12-09', '2026-12-09']);
});

test('the days hold their events, day events first, then by hour', () => {
  const days = daysOf('2026-12-09', 1);
  const shown = byDay(data, days, new Set(), '2026-12-09T18:30').get('2026-12-09');
  assert.deepEqual(shown.map((e) => [e.name, e.hour, e.over]), [['Judo', '17:00', true], ['Soirée', '20:00', false]]);
  assert.equal(shown[0].color, PALETTE[0]);
  assert.equal(shown[0].calendarName, 'Famille');
  assert.equal(shown[0].endHour, '18:00');

  const newYear = byDay(data, ['2026-12-31', '2027-01-01']);
  assert.deepEqual(newYear.get('2026-12-31').map((e) => [e.name, e.allDay, e.hour]), [['Vacances', true, null], ['Réveillon', false, '20:00']]);
  // The next day it continues: shown with the day events, ending at 02:00.
  const after = newYear.get('2027-01-01').find((e) => e.name === 'Réveillon');
  assert.deepEqual([after.allDay, after.continues, after.endHour], [true, true, '02:00']);

  const hidden = byDay(data, ['2026-12-21'], new Set(['agenda:ecole'])).get('2026-12-21');
  assert.deepEqual(hidden, [], 'a hidden calendar shows nothing');
});

test('the hidden calendars read whatever was saved', () => {
  assert.deepEqual([...readHiddenCalendars('["a:b"]')], ['a:b']);
  assert.deepEqual([...readHiddenCalendars('pas du json')], []);
  assert.deepEqual([...readHiddenCalendars(null)], []);
});
