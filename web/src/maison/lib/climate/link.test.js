import { test } from 'node:test';
import assert from 'node:assert/strict';
import { climateLink, roomTemperature, splitPoint, STALE_MS } from './link.js';

test('a point splits on its last slash, a device id has an instance', () => {
  assert.deepEqual(splitPoint('zigbee:sensor1/temperature'), ['zigbee:sensor1', 'temperature']);
  assert.deepEqual(splitPoint('tele:192.168.1.x/power'), ['tele:192.168.1.x', 'power']);
  assert.equal(splitPoint('temperature'), null);
  assert.equal(splitPoint('noinstance/temperature'), null);
  assert.equal(splitPoint('zigbee:x/'), null);
  assert.equal(splitPoint(42), null);
});

test('the link comes from the favorite of the same unit only', () => {
  const config = {
    favorites: {
      climate: [
        { id: 'daikin:a', name: 'Salon', sensor: 'zigbee:e/temperature', setpoint: 'maison:cible/value' },
        { id: 'daikin:b', name: 'Chambre' },
      ],
    },
  };
  assert.deepEqual(climateLink(config, 'daikin:a'), {
    sensor: ['zigbee:e', 'temperature'],
    setpoint: ['maison:cible', 'value'],
  });
  assert.deepEqual(climateLink(config, 'daikin:b'), { sensor: null, setpoint: null });
  assert.deepEqual(climateLink(config, 'daikin:z'), { sensor: null, setpoint: null });
  assert.deepEqual(climateLink(null, 'daikin:a'), { sensor: null, setpoint: null });
});

test("the room's thermometer wins while fresh, else the unit's own reading", () => {
  const now = 10 * STALE_MS;
  assert.deepEqual(roomTemperature({ sensorValue: 21.9, sensorTs: now - 60_000, unitValue: 26, now }), { value: 21.9, fromSensor: true });
  assert.deepEqual(roomTemperature({ sensorValue: 21.9, sensorTs: now - STALE_MS - 1, unitValue: 26, now }), { value: 26, fromSensor: false });
  assert.deepEqual(roomTemperature({ sensorValue: null, unitValue: 26, now }), { value: 26, fromSensor: false });
  assert.deepEqual(roomTemperature({ sensorValue: null, unitValue: null, now }), { value: null, fromSensor: false });
});
