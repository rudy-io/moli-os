import { test } from 'node:test';
import assert from 'node:assert/strict';
import { appLabel, listedApps, appName, nowPlaying, remotePlace } from './tv.js';

const t = (key) => ({ 'salon.app.chaines': 'Chaînes TV', 'salon.app.menu': 'Menu de la télé', 'salon.une_application': 'une application' })[key] ?? key;

test('a known package is a brand or a translated word', () => {
  assert.equal(appLabel('com.netflix.ninja', t), 'Netflix');
  assert.equal(appLabel('org.droidtv.playtv', t), 'Chaînes TV');
  assert.equal(appLabel('org.droidtv.tvsystemui', t), 'Menu de la télé', 'a Philips menu is not « une application »');
  assert.equal(appLabel('com.example.unknown', t), undefined);
});

test('the TV’s own list gives each app once', () => {
  const listed = listedApps('Molotov=tv.molotov.app\nNetflix=com.netflix.ninja\nMolotov bis=tv.molotov.app\nbroken');
  assert.deepEqual(listed, [
    { id: 'tv.molotov.app', name: 'Molotov' },
    { id: 'com.netflix.ninja', name: 'Netflix' },
  ]);
  assert.equal(listedApps(''), null);
  assert.equal(listedApps(undefined), null);
});

test('the app on screen is named from the list, the known packages, or plainly', () => {
  const listed = listedApps('Molotov TV=tv.molotov.app');
  assert.equal(appName('tv.molotov.app', listed, t), 'Molotov TV');
  assert.equal(appName('com.netflix.ninja', listed, t), 'Netflix');
  assert.equal(appName('com.example.unknown', null, t), 'une application');
  assert.equal(appName(null, listed, t), null);
});

test('what plays: the app and the title, paused or not', () => {
  assert.deepEqual(nowPlaying({ on: true, title: 'Stranger Things', castApp: 'Netflix' }), {
    line: 'Netflix · Stranger Things',
    paused: false,
  });
  // Cast names no app: the app on screen.
  assert.deepEqual(nowPlaying({ on: true, title: 'Le journal', app: 'Molotov', paused: true }), {
    line: 'Molotov · Le journal',
    paused: true,
  });
  // An app without a title.
  assert.equal(nowPlaying({ on: true, app: 'YouTube' }).line, 'YouTube');
  // Nothing said, or the TV off: nothing.
  assert.equal(nowPlaying({ on: true }), null);
  assert.equal(nowPlaying({ on: true, title: '  ' }), null);
  assert.equal(nowPlaying({ on: false, title: 'Stranger Things', castApp: 'Netflix' }), null);
});

test('the remote says where its TV is once the house has more than one', () => {
  // One TV (or the Salon's alone): nothing added.
  assert.equal(remotePlace(['tele:salon'], 'tele:salon', 'Salon', 'TV'), null);
  assert.equal(remotePlace([], 'cast:salon', 'Salon', 'TV'), null);
  assert.equal(remotePlace(['tele:salon', 'box:cuisine'], null, 'Salon', 'TV'), null);
  // Two: its room, else its name.
  assert.equal(remotePlace(['tele:salon', 'box:cuisine'], 'tele:salon', 'Salon', 'TV'), 'Salon');
  assert.equal(remotePlace(['box:cuisine'], 'cast:salon', null, 'TV du salon'), 'TV du salon');
  assert.equal(remotePlace(['tele:salon', 'box:cuisine'], 'tele:salon', ' ', null), null);
});
