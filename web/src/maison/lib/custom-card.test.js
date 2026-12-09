import { test } from 'node:test';
import assert from 'node:assert/strict';
import { itemTile, contactOpen, splitPoint } from './custom-card.js';

const spec = (key, kind, write = false) => ({ key, kind, access: { read: !write, write }, semantic: 'other' });
const cycle = { ...spec('impulse', { type: 'enum', values: ['cycle'] }, true), semantic: 'control' };
const shelly = { id: 'porte:1', points: [cycle] };
const relay = { id: 'z2m:portail', points: [spec('state_l1', { type: 'binary' }, true), spec('countdown_l1', { type: 'numeric' }, true)] };
const door = { id: 'z2m:porte', points: [spec('contact', { type: 'binary' }), spec('battery', { type: 'numeric' })] };

test('a point gets the tile its kind asks for', () => {
  assert.equal(itemTile({ point: 'porte:1/impulse' }, shelly, 'impulse'), 'impulse');
  assert.equal(itemTile({ point: 'z2m:portail/state_l1' }, relay, 'plug'), 'switch');
  assert.equal(itemTile({ point: 'z2m:porte/contact' }, door, 'sensor'), 'binary');
  assert.equal(itemTile({ point: 'z2m:porte/battery' }, door, 'sensor'), 'measure');
  assert.equal(itemTile({ point: 'z2m:porte/nope' }, door, 'sensor'), 'missing', 'a point the device lost');
});

test('a device keeps its own tile; what is gone says so', () => {
  assert.equal(itemTile({ device: 'hue:1' }, { id: 'hue:1', points: [] }, 'light'), 'light');
  assert.equal(itemTile({ device: 'porte:1' }, shelly, 'impulse'), 'impulse-device');
  assert.equal(itemTile({ device: 'z2m:porte' }, door, 'sensor'), 'device');
  assert.equal(itemTile({ camera: 'frigate:garage' }, { id: 'frigate:garage', points: [] }, 'camera'), 'camera');
  assert.equal(itemTile({ point: 'x:y/z', missing: true }, null, 'unknown'), 'missing');
  assert.equal(itemTile({ device: 'x:y' }, undefined, 'unknown'), 'missing', 'not yet in the hub');
});

test('a contact says open the way its driver means it', () => {
  assert.equal(contactOpen('contact', false), true);
  assert.equal(contactOpen('contact', true), false);
  assert.equal(contactOpen('doorcontact_state', true), true);
  assert.equal(contactOpen('contact', null), null);
});

test('a point splits at its last slash', () => {
  assert.deepEqual(splitPoint('z2m:0x1/state_l1'), ['z2m:0x1', 'state_l1']);
  assert.deepEqual(splitPoint('nope'), [null, null]);
});
