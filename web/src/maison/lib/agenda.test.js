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
  assert.deepEqual(span('semaine', '2026-12-04'), { from: '2026-11-30', days: 7 });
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

test('the day\'s timeline: overlapping events side by side, hours widened to fit', async () => {
  const { timed, lanes, hoursShown } = await import('./agenda.js');
  const list = timed([
    { name: 'A', all_day: false, hour: '09:00', endHour: '10:00' },
    { name: 'B', all_day: false, hour: '09:30', endHour: '11:00' },
    { name: 'C', all_day: false, hour: '10:00', endHour: '10:15' },
    { name: 'D', all_day: false, hour: '12:00', endHour: '13:00' },
    { name: 'Nuit', all_day: false, hour: null, endHour: '02:00' },
    { name: 'Jour', all_day: true },
  ]);
  assert.deepEqual(list.map((e) => [e.name, e.from, e.to]), [['A', 540, 600], ['B', 570, 660], ['C', 600, 630], ['D', 720, 780], ['Nuit', 0, 120]]);
  const laid = Object.fromEntries(lanes(list).map((e) => [e.name, [e.lane, e.lanes]]));
  // C starts when A ends: it takes A's lane back.
  assert.deepEqual(laid, { Nuit: [0, 1], A: [0, 2], B: [1, 2], C: [0, 2], D: [0, 1] });
  assert.deepEqual(hoursShown(list), { first: 0, last: 1200 });
  assert.deepEqual(hoursShown(timed([{ all_day: false, hour: '21:30', endHour: '23:10' }])), { first: 480, last: 1440 });
});

test('one person, several calendars: one chip, one colour', async () => {
  const { legend, people, PALETTE } = await import('./agenda.js');
  const shown = legend([
    { instance: 'a', id: 'perso', name: 'Alex', person: 'Alex' },
    { instance: 'a', id: 'pro', name: 'Alex (travail)', person: 'Alex', color: '#2f7dd1' },
    { instance: 'a', id: 'famille', name: 'Famille' },
  ]);
  assert.deepEqual(shown.map((c) => c.color), ['#2f7dd1', '#2f7dd1', PALETTE[2]]);
  assert.deepEqual(people(shown).map((p) => [p.name, p.keys]), [['Alex', ['a:perso', 'a:pro']], ['Famille', ['a:famille']]]);
});

test("one event in several people's calendars shows once, with everyone's colour", async () => {
  const { byDay, stripes } = await import('./agenda.js');
  const data = {
    calendars: [
      { instance: 'a', id: 'p1', name: 'Alex', person: 'Alex', color: '#111111' },
      { instance: 'a', id: 'p2', name: 'Sam', person: 'Sam', color: '#222222' },
    ],
    events: [
      { instance: 'a', calendar: 'p1', name: 'Spectacle ', all_day: false, start: '2026-12-09T18:00', end: '2026-12-09T19:00' },
      { instance: 'a', calendar: 'p2', name: 'spectacle', all_day: false, start: '2026-12-09T18:00', end: '2026-12-09T19:00' },
      { instance: 'a', calendar: 'p2', name: 'Spectacle', all_day: false, start: '2026-12-09T20:00', end: '2026-12-09T21:00' },
    ],
  };
  const day = byDay(data, ['2026-12-09']).get('2026-12-09');
  assert.equal(day.length, 2);
  assert.deepEqual([day[0].people, day[0].colors, day[0].calendars], [['Alex', 'Sam'], ['#111111', '#222222'], ['a:p1', 'a:p2']]);
  assert.deepEqual(day[1].people, ['Sam']);
  assert.match(stripes(['#111111', '#222222']), /repeating-linear-gradient\(135deg, .*#111111.* 0px 14px, .*#222222.* 14px 28px\)/);
});
