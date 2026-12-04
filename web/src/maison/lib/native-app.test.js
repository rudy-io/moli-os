import { test } from 'node:test';
import assert from 'node:assert/strict';
import { appInfo, updateApp } from './native-app.js';

test('outside the app, nothing', () => {
  assert.equal(appInfo({}), null);
  assert.equal(appInfo({ MoliNative: { appVersion: '' } }), null);
  assert.equal(updateApp({}), false);
});

test('the version, and an update only when Play has one', () => {
  assert.deepEqual(appInfo({ MoliNative: { appVersion: '1.0.471901', appUpdate: null } }), {
    version: '1.0.471901',
    update: null,
    canUpdate: false,
  });
  let asked = 0;
  const win = { MoliNative: { appVersion: '1.0.471901', appUpdate: 472010, updateApp: () => asked++ } };
  assert.deepEqual(appInfo(win), { version: '1.0.471901', update: 472010, canUpdate: true });
  assert.equal(updateApp(win), true);
  assert.equal(asked, 1);
  assert.equal(appInfo({ MoliNative: { appVersion: '1.0.1', appUpdate: 'x' } }).update, null);
});
