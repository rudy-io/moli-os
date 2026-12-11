import { test } from 'node:test';
import assert from 'node:assert/strict';
import { homeFromQuery, readIdle, idleDue, homeAt, homeSchedule, sleepDue, anyTrue } from './screen-home.js';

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

test('the home may change with the hour', () => {
  const home = 'calendrier,10h:energie,18h30:calendrier';
  const at = (h, m) => homeAt(home, new Date(2026, 11, 11, h, m));
  assert.equal(at(7, 0), 'calendrier');
  assert.equal(at(10, 0), 'energie');
  assert.equal(at(18, 29), 'energie');
  assert.equal(at(18, 30), 'calendrier');
  // No page from midnight: the day before's last.
  assert.equal(homeAt('7h:calendrier,12h:energie', new Date(2026, 11, 11, 3, 0)), 'energie');
  assert.equal(homeAt('calendrier', new Date()), 'calendrier');
  assert.equal(homeAt('', new Date()), '');
  assert.equal(homeSchedule('25h:energie'), null);
  assert.equal(homeSchedule('10h:javascript:alert(1)'), null);
  assert.deepEqual(homeFromQuery('?accueil=calendrier,10h:energie'), { page: 'calendrier,10h:energie' });
});

test('the address may make the screen sleep when nobody is there', () => {
  assert.deepEqual(homeFromQuery('?veille=10&presence=z2m:0xab/occupancy'), { sleep: 10, presence: 'z2m:0xab/occupancy' });
  assert.deepEqual(homeFromQuery('?presence=../x'), { presence: '' });
  assert.deepEqual(homeFromQuery('?presence=a:1/occupancy,cam:2/person,../x&reveil=cam:2/person&sonnette=reolink:X1'), {
    presence: 'a:1/occupancy,cam:2/person',
    wake: 'cam:2/person',
    door: 'reolink:X1',
  });
  const devices = { 'a:1': { state: { occupancy: { value: false } } }, 'cam:2': { state: { person: { value: true } } } };
  assert.equal(anyTrue('a:1/occupancy,cam:2/person', devices), true);
  assert.equal(anyTrue('a:1/occupancy', devices), false);
  assert.equal(anyTrue('', devices), false);
  const base = { sleep: 10, seen: 0, touched: 0, now: 11 * 60_000, present: false, busy: false };
  assert.equal(sleepDue(base), true);
  assert.equal(sleepDue({ ...base, present: true }), false, 'someone there');
  assert.equal(sleepDue({ ...base, touched: 5 * 60_000 }), false, 'touched recently');
  assert.equal(sleepDue({ ...base, seen: 5 * 60_000 }), false, 'seen recently');
  assert.equal(sleepDue({ ...base, sleep: 0 }), false, 'never');
  assert.equal(sleepDue({ ...base, busy: true }), false, 'something open');
});

test('the photos come only from a server of the house', () => {
  assert.deepEqual(homeFromQuery('?photos=http://localhost:8091'), { photos: 'http://localhost:8091' });
  assert.deepEqual(homeFromQuery('?photos=http://192.168.0.20:8091'), { photos: 'http://192.168.0.20:8091' });
  assert.deepEqual(homeFromQuery('?photos=https://example.com'), { photos: '' });
  assert.deepEqual(homeFromQuery('?photos=http://192.168.0.20.example.com'), { photos: '' });
});
