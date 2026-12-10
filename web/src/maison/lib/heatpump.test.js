import { test } from 'node:test';
import assert from 'node:assert/strict';
import { phaseOf, cop, dayCop, deltaT, stepped, followsRoom, dailyTotal, periodCop } from './heatpump.js';

test('what the heat pump does', () => {
  assert.equal(phaseOf({ power_state: false, frequency: 40 }), 'off');
  assert.equal(phaseOf({ power_state: true, defrost: 'Defrosting', frequency: 40 }), 'defrost');
  assert.equal(phaseOf({ power_state: true, defrost: 'Normal', frequency: 0, operating_mode: 'Heating' }), 'idle');
  assert.equal(phaseOf({ power_state: true, frequency: 52, operating_mode: 'Heating' }), 'heating');
  assert.equal(phaseOf({ power_state: true, frequency: 52, operating_mode: 'Hot Water' }), 'hot_water');
  assert.equal(phaseOf({ power_state: true, frequency: 52, operating_mode: 'Cooling' }), 'cooling');
  assert.equal(phaseOf({}), null);
});

test('the COP, only while running and measured', () => {
  assert.equal(cop(5000, 1600), 3.1);
  assert.equal(cop(5000, 1600, false), null);
  assert.equal(cop(0, 65), null);
  assert.equal(cop(5000, 30), null, 'a standby draw is no COP');
  assert.equal(dayCop(38.02, 12.46), 3.1);
  assert.equal(dayCop(10, 0), null);
});

test('water drop, set point steps, mode', () => {
  assert.equal(deltaT(34.5, 31.5), 3);
  assert.equal(deltaT(null, 31.5), null);
  const kind = { min: 10, max: 30, step: 0.5 };
  assert.equal(stepped(20, kind, 1), 20.5);
  assert.equal(stepped(10, kind, -1), 10);
  assert.equal(stepped(29.8, kind, 1), 30);
  assert.equal(followsRoom('Heating Room Temp'), true);
  assert.equal(followsRoom('Heating Flow Temp'), false);
});

test('a "yesterday" counter added up over a long window', () => {
  const H = 3_600_000;
  // Hours kept for ever: 10 kWh a day for two days, then 20 for one.
  const hourly = { from: 0, to: 72 * H, buckets: [
    { ts: 0, avg: 10, min: 10, max: 10, count: 48 },
    { ts: 48 * H, avg: 20, min: 20, max: 20, count: 24 },
  ] };
  assert.deepEqual(dailyTotal(hourly), { kwh: 40, days: 3 });
  // Raw changes, starting from the value held before the window.
  const raw = { from: 0, to: 48 * H, before: [-5 * H, 6], raw: [[24 * H, 9]] };
  assert.deepEqual(dailyTotal(raw), { kwh: 15, days: 2 });
  // Buckets of changes (not hours): no total rather than a wrong one.
  assert.equal(dailyTotal({ from: 0, to: 10 * H, buckets: [{ ts: 1234, avg: 5, min: 5, max: 5, count: 30 }] }), null);
  assert.equal(dailyTotal({ from: 0, to: H, raw: [] }), null);
  assert.equal(dailyTotal(null), null);
  const p = periodCop({ kwh: 8972, days: 365 }, { kwh: 2855, days: 360 });
  assert.equal(p.cop, 3.14);
  assert.equal(p.days, 360);
  assert.equal(periodCop({ kwh: 10, days: 1 }, { kwh: 0, days: 1 }), null);
  assert.equal(periodCop(null, { kwh: 3, days: 1 }), null);
});
