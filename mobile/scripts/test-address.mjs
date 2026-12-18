// Run by Node as it is (types stripped): src/address.ts has no dependency.
import assert from 'node:assert/strict';
import test from 'node:test';
import { atHome, pick, readLocal, wifiName } from '../src/address.ts';

const AWAY = 'https://maison.example.org';
const LOCAL = { base: 'http://192.168.1.20:8790', wifi: 'Maison' };
const yes = async () => true;
const on = (name) => async () => name;

test('the local address is used on the house\'s Wi-Fi only', async () => {
  assert.equal(await pick(AWAY, LOCAL, on('Maison'), yes), LOCAL.base);
  assert.equal(await pick(AWAY, LOCAL, on('Café'), yes), AWAY);
  assert.equal(await pick(AWAY, LOCAL, on('maison'), yes), AWAY);
  assert.equal(await pick(AWAY, LOCAL, on(null), yes), AWAY);
  assert.equal(await pick(AWAY, null, on('Maison'), yes), AWAY);
});

test('another Wi-Fi never sees a request to the local address', async () => {
  for (const wifi of [on('Café'), on(null), async () => { throw new Error('no permission'); }]) {
    let asked = 0;
    assert.equal(await pick(AWAY, LOCAL, wifi, async () => { asked += 1; return true; }), AWAY);
    assert.equal(asked, 0);
  }
});

test('nobody at the local address: the other one', async () => {
  assert.equal(await pick(AWAY, LOCAL, on('Maison'), async () => false), AWAY);
  assert.equal(await pick(AWAY, LOCAL, on('Maison'), async () => { throw new Error('down'); }), AWAY);
});

test('a Wi-Fi name the system hides is no name', () => {
  assert.equal(wifiName('"Maison"'), 'Maison');
  assert.equal(wifiName(' Maison '), 'Maison');
  for (const raw of ['<unknown ssid>', '"<unknown ssid>"', '', null, undefined, 3]) assert.equal(wifiName(raw), null);
  assert.equal(atHome(LOCAL, null), false);
});

test('only a whole local address is kept', () => {
  assert.deepEqual(readLocal(JSON.stringify(LOCAL)), LOCAL);
  for (const raw of [null, '', 'x', '{}', 'null', '{"base":"http://a.local"}', '{"base":"","wifi":"x"}', '{"base":1,"wifi":"x"}']) {
    assert.equal(readLocal(raw), null);
  }
});
