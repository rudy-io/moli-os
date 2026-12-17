import { test } from 'node:test';
import assert from 'node:assert/strict';
import { pointOf, canWrite, numericRange, quantize, writableChoices, powerPoint, knownDeviceKind, positionPoint, coverOrder, enumChoice, isValve, isZigbeeClimate, climateKeys, alarmPoint, weakensAlarm, isHeatSource } from './capabilities.js';

const point = (key, kind, write = true, semantic = 'other') => ({ key, kind, access: { read: true, write }, semantic });
const device = (...points) => ({ online: true, points });
const numeric = (min, max, step) => ({ type: 'numeric', min, max, step });

test('writability belongs to each point and disappears offline', () => {
  const d = device(point('target_temperature', numeric(5, 35, 0.5)), point('mode', { type: 'enum', values: ['chaud'] }, false));
  assert.equal(canWrite(d, 'target_temperature'), true);
  assert.equal(canWrite(d, 'mode'), false);
  assert.equal(canWrite(d, 'on'), false);
  assert.equal(canWrite({ ...d, online: false }, 'target_temperature'), false);
  assert.equal(canWrite(null, 'target_temperature'), false);
  assert.equal(pointOf(d, 'missing'), null);
});

test('numeric controls use advertised bounds and do not invent missing limits', () => {
  const d = device(point('target_temperature', numeric(10, 35, 0.1)));
  assert.deepEqual(numericRange(d, 'target_temperature'), { min: 10, max: 35, step: 0.1, stepBase: 10, first: 10, last: 35 });
  for (const kind of [numeric(null, 30, 1), numeric(10, Infinity, 1), numeric(10, 10, 1), numeric(30, 10, 1), numeric(10, 30, -1), numeric(-1e308, 1e308, 1)]) {
    assert.equal(numericRange(device(point('target_temperature', kind)), 'target_temperature'), null);
  }
  assert.deepEqual(numericRange(device(point('volume', numeric(0, 100, null))), 'volume', 1), { min: 0, max: 100, step: 1, stepBase: 0, first: 0, last: 100 });
});

test('a control can opt into legacy limits only where the device omits them', () => {
  const fallback = { min: 16, max: 30 };
  assert.deepEqual(numericRange(device(point('target_temperature', numeric(undefined, null, null))), 'target_temperature', 0.5, fallback), { min: 16, max: 30, step: 0.5, stepBase: 0, first: 16, last: 30 });
  assert.deepEqual(numericRange(device(point('target_temperature', numeric(5, undefined, 0.1))), 'target_temperature', 0.5, fallback), { min: 5, max: 30, step: 0.1, stepBase: 5, first: 5, last: 30 });
  assert.deepEqual(numericRange(device(point('target_temperature', numeric(undefined, 35, 1))), 'target_temperature', 0.5, fallback), { min: 16, max: 35, step: 1, stepBase: 0, first: 16, last: 35 });
  for (const kind of [numeric(NaN, 35, 1), numeric(10, Infinity, 1), numeric(30, 10, 1), numeric(5, 30, 0)]) {
    assert.equal(numericRange(device(point('target_temperature', kind)), 'target_temperature', 0.5, fallback), null);
  }
  assert.equal(numericRange(device(), 'target_temperature', 0.5, fallback), null);
  assert.equal(numericRange(device(point('target_temperature', { type: 'text' })), 'target_temperature', 0.5, fallback), null);
});

test('setpoints are finite, clamped and quantized relative to the minimum', () => {
  const range = { min: 10.2, max: 12.4, step: 0.5 };
  assert.equal(quantize(10.5, range), 10.7);
  assert.equal(quantize(-100, range), 10.2);
  assert.equal(quantize(100, range), 12.2);
  assert.equal(quantize(22.3, { min: 5, max: 35, step: 0.1 }), 22.3);
  for (const value of [NaN, Infinity, undefined, null, '22']) assert.equal(quantize(value, range), null);
  assert.equal(quantize(20, null), null);
});

test('partial numeric bounds keep their step origin separate from presentation fallbacks', () => {
  const rangeFor = (kind, fallback = { min: 16, max: 30 }) => numericRange(device(point('target_temperature', kind)), 'target_temperature', 0.5, fallback);
  for (const kind of [numeric(undefined, 30, 0.3), numeric(null, undefined, 0.3)]) {
    const range = rangeFor(kind);
    assert.deepEqual(range, { min: 16, max: 30, step: 0.3, stepBase: 0, first: 16.2, last: 30 });
    assert.equal(quantize(19.8, range), 19.8);
    assert.equal(quantize(19.8 + range.step, range), 20.1);
    assert.equal(quantize(0, range), 16.2);
    assert.equal(quantize(100, range), 30);
  }
  const declaredMin = rangeFor(numeric(16.1, undefined, 0.3));
  assert.deepEqual(declaredMin, { min: 16.1, max: 30, step: 0.3, stepBase: 16.1, first: 16.1, last: 29.9 });
  assert.equal(quantize(19.7, declaredMin), 19.7);
  assert.equal(quantize(19.7 + declaredMin.step, declaredMin), 20);
  assert.equal(quantize(100, declaredMin), 29.9);
  const negative = rangeFor(numeric(undefined, 1, 0.3), { min: -1, max: 1 });
  assert.equal(quantize(0, negative), 0);
  assert.equal(quantize(-10, negative), -0.9);
  assert.equal(quantize(10, negative), 0.9);
});

test('a presentation fallback with no selectable step cannot create a numeric control', () => {
  assert.equal(numericRange(device(point('target_temperature', numeric(null, 30, 100))), 'target_temperature', 0.5, { min: 16, max: 30 }), null);
});

test('only advertised writable enum choices become commands', () => {
  const d = device(point('mode', { type: 'enum', values: ['chaud', 'chaud', 'auto'] }), point('control', { type: 'enum', values: ['open'] }, false));
  assert.deepEqual(writableChoices(d, 'mode'), ['chaud', 'auto']);
  assert.deepEqual(writableChoices(d, 'control'), []);
  assert.deepEqual(writableChoices({ ...d, online: false }, 'mode'), []);
  assert.deepEqual(writableChoices(device(point('mode', { type: 'text' })), 'mode'), []);
});

test('read-only on/off state can be shown without offering a toggle', () => {
  const d = device(point('on', { type: 'binary' }, false, 'on_off'));
  assert.equal(powerPoint(d), null);
  assert.equal(powerPoint(d, false), 'on');
  assert.equal(powerPoint(device(point('state', { type: 'text' }, false))), null);
});

test('cover position and motor orders cannot become a generic power toggle', () => {
  const motor = point('state', { type: 'enum', values: ['OPEN', 'STOP', 'CLOSE'] });
  assert.equal(powerPoint(device(motor)), null);
  assert.equal(powerPoint(device({ ...motor, access: { read: true, write: false } }), false), null);
  assert.equal(powerPoint(device(point('opening', numeric(0, 100, 1), true, 'position'), point('on', { type: 'binary' }))), null);
  assert.equal(powerPoint(device(motor, { ...motor, key: 'other_motor' })), null);
  assert.equal(powerPoint(device(point('state', { type: 'enum', values: ['ON', 'OFF'] }))), 'state');
});

test('cover commands retain device spelling and reject ambiguous case matches', () => {
  assert.equal(enumChoice(['OPEN', 'STOP', 'CLOSE'], 'open'), 'OPEN');
  assert.equal(enumChoice(['open', 'stop', 'close'], 'close'), 'close');
  assert.equal(enumChoice(['OPEN', 'OPEN'], 'open'), 'OPEN');
  assert.equal(enumChoice(['OPEN', 'open'], 'open'), null);
  assert.equal(enumChoice([null, 42, 'STOP'], 'open'), null);
  assert.equal(enumChoice('OPEN', 'open'), null);
});

test('semantic position priority cannot be bypassed by a legacy fallback', () => {
  const semantic = point('opening', numeric(0, 100, 1), false, 'position');
  const legacy = point('percent_control', numeric(0, 100, 1));
  assert.equal(positionPoint(device(legacy, semantic), true), semantic);
  assert.equal(positionPoint(device(legacy), true), legacy);
  assert.equal(positionPoint(device(legacy)), null);
  assert.equal(positionPoint(device(legacy, semantic, { ...semantic, key: 'other_opening' }), true), null);
});

test('motor detection tolerates missing metadata and preserves the partial Tuya order fallback', () => {
  const legacy = point('control', { type: 'enum', values: ['open'] });
  assert.equal(coverOrder(device(legacy)), legacy);
  assert.equal(coverOrder(device(point('state', { type: 'enum', values: 'OPEN,CLOSE' }))), null);
  assert.equal(coverOrder(device(point('state', { type: 'enum', values: [null, 1, 'ON', 'OFF'] }))), null);
});

test('bridge display hints cannot depend on friendly names or write access', () => {
  assert.equal(knownDeviceKind({ model: 'Home Assistant light', native_name: 'A', points: [] }), 'light');
  assert.equal(knownDeviceKind({ model: 'Home Assistant switch', native_name: 'Lamp', points: [] }), 'plug');
  assert.equal(knownDeviceKind({ model: 'Home Assistant media_player', points: [] }), 'speaker');
  assert.equal(knownDeviceKind({ model: 'Home Assistant climate', points: [] }), 'climate');
  assert.equal(knownDeviceKind({ model: 'Home Assistant cover', points: [] }), 'cover');
  assert.equal(knownDeviceKind({ model: 'room', points: [] }), null);
});

test('a Zigbee thermostatic valve is recognised by its points, never by name or model', () => {
  const setpoint = point('occupied_heating_setpoint', numeric(4, 35, 0.5));
  const mode = point('system_mode', { type: 'enum', values: ['off', 'auto', 'heat'] });
  const valve = device(setpoint, mode, point('local_temperature', numeric(), false));
  assert.equal(isValve(valve), true);
  assert.equal(isValve({ ...valve, model: 'anything', native_name: 'Salon' }), true);
  assert.deepEqual(climateKeys(valve), { temperature: 'local_temperature', target: 'occupied_heating_setpoint', mode: 'system_mode' });
  // A split's contract, or a valve that states no mode (Z-Wave), is not matched.
  const split = device(point('target_temperature', numeric(16, 30, 0.5)), point('mode', { type: 'enum', values: ['chaud'] }));
  assert.equal(isValve(split), false);
  assert.deepEqual(climateKeys(split), { temperature: 'temperature', target: 'target_temperature', mode: 'mode' });
  assert.equal(isValve(device(setpoint)), false);
  assert.equal(isValve(device(mode)), false);
  assert.equal(isValve(null), false);
  // A Zigbee air-conditioner remote has a cooling setpoint too: not a valve (no « vanne ouverte »).
  const remote = device(setpoint, mode, point('occupied_cooling_setpoint', numeric(16, 30, 0.5)), point('local_temperature', numeric(), false));
  assert.equal(isValve(remote), false);
  // It stays a climate device: its own keys, the cooling setpoint unless it heats.
  assert.equal(isZigbeeClimate(remote), true);
  assert.equal(isZigbeeClimate(valve), false);
  assert.deepEqual(climateKeys(remote), { temperature: 'local_temperature', target: 'occupied_cooling_setpoint', mode: 'system_mode' });
  assert.deepEqual(climateKeys(remote, 'cool'), { temperature: 'local_temperature', target: 'occupied_cooling_setpoint', mode: 'system_mode' });
  assert.equal(climateKeys(device(setpoint, mode, point('occupied_cooling_setpoint', numeric(16, 30, 0.5))), 'heat').target, 'occupied_heating_setpoint');
  assert.equal(climateKeys(remote, 'heat').target, 'occupied_heating_setpoint');
});

test('a security panel is recognised by its arm mode, never by a power switch', () => {
  const standard = device(point('system_arm_type', { type: 'enum', values: ['disarmed', 'armed', 'home'] }));
  assert.equal(alarmPoint(standard)?.key, 'system_arm_type');
  // Another bridge may name it differently: the words make it a panel.
  assert.equal(alarmPoint(device(point('mode', { type: 'enum', values: ['disarmed', 'armed'] })))?.key, 'mode');
  assert.equal(alarmPoint(device(point('system_arm_type', { type: 'enum', values: ['on', 'off'] }))), null);
  assert.equal(alarmPoint(device(point('switch_1', { type: 'binary' }))), null);
  assert.equal(alarmPoint(device(point('system_arm_type', { type: 'text' }))), null);
  assert.equal(alarmPoint(null), null);
});

test('a setting that weakens the alarm asks the same confirmation as arming', () => {
  // A silenced siren, indoors or wireless, or a cut GSM link.
  assert.equal(weakensAlarm('inside_siren_en', false), true);
  assert.equal(weakensAlarm('wireless_siren_en', false), true);
  assert.equal(weakensAlarm('gsm_en', false), true);
  assert.equal(weakensAlarm('inside_siren_sound', 'OFF'), true);
  // Turning them back on, or changing anything else, never weakens.
  assert.equal(weakensAlarm('inside_siren_en', true), false);
  assert.equal(weakensAlarm('inside_siren_sound', 'ON'), false);
  assert.equal(weakensAlarm('gsm_en', 'GsmOff'), false);
  assert.equal(weakensAlarm('arm_delay', 0), false);
  assert.equal(weakensAlarm('alarm_sound_duration', 0), false);
  assert.equal(weakensAlarm('keyboard_tone_en', false), false);
});

test('a heat source is known by its points, not by its translated model', () => {
  const read = (key, kind) => point(key, kind, false);
  const source = device(
    read('on', { type: 'binary' }),
    read('demand', { type: 'binary' }),
    read('demanding', { type: 'text' }),
    read('runtime_today', numeric(0, null, 1)),
    read('starts_today', numeric(0, null, 1)),
  );
  assert.equal(isHeatSource(source), true);
  assert.equal(isHeatSource(device(point('on', { type: 'binary' }))), false);
  assert.equal(isHeatSource(device(read('heat_demand', { type: 'binary' }), read('runtime_today', numeric(0, null, 1)))), false);
  assert.equal(isHeatSource(null), false);
});
