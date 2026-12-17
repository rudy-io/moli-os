/** Point contracts shared by controls; these are UI hints, not authorization. */
export const pointOf = (device, key) => device?.points?.find((point) => point.key === key) ?? null;
export const canWrite = (device, key) => device?.online !== false && pointOf(device, key)?.access?.write === true;

/** Moli's heat source (`[[heating_source]]`, `chauffage:<id>`): the relay of a
 *  boiler or a heat pump it starts while the rooms ask for heat. Recognised by
 *  its points, its model being translated. Its `on` is read-only: never a plug. */
export const isHeatSource = (device) => ['demand', 'demanding', 'runtime_today', 'starts_today'].every((key) => pointOf(device, key));

/** Controls may opt into their legacy limits, but never replace invalid metadata. */
export function numericRange(device, key, defaultStep = 0.5, fallback = null) {
  const kind = pointOf(device, key)?.kind;
  if (kind?.type !== 'numeric') return null;
  const min = kind.min ?? fallback?.min;
  const max = kind.max ?? fallback?.max;
  const step = kind.step ?? defaultStep;
  if (![min, max, step, max - min].every(Number.isFinite) || max <= min || step <= 0) return null;
  // A visual fallback is not a declared step origin. The core validates limits,
  // not steps; UI controls use the declared minimum, or zero when it is absent.
  const range = { min, max, step, stepBase: kind.min ?? 0 };
  const first = quantize(min, range);
  const last = quantize(max, range);
  return first != null && last != null && first < last ? { ...range, first, last } : null;
}

/** Snap to the UI's step grid while retaining the contract's validity limits. */
export function quantize(value, range) {
  if (!Number.isFinite(value) || !range) return null;
  const { min, max, step, stepBase = min } = range;
  const first = Math.ceil((min - stepBase) / step - 1e-9);
  const last = Math.floor((max - stepBase) / step + 1e-9);
  if (!Number.isFinite(first) || !Number.isFinite(last) || first > last) return null;
  const index = Math.min(last, Math.max(first, Math.round((value - stepBase) / step)));
  const result = Math.round((stepBase + index * step) * 1e10) / 1e10;
  return Number.isFinite(result) ? result : null;
}

export function writableChoices(device, key) {
  const kind = pointOf(device, key)?.kind;
  return canWrite(device, key) && kind?.type === 'enum' && Array.isArray(kind.values)
    ? [...new Set(kind.values.filter((value) => typeof value === 'string' && value.length))]
    : [];
}

/** Match a command without changing its spelling or choosing ambiguous casing. */
export function enumChoice(choices, command) {
  const matches = [...new Set(Array.isArray(choices) ? choices : [])]
    .filter((value) => typeof value === 'string' && value.toLowerCase() === command);
  return matches.length === 1 ? matches[0] : null;
}

/** `position` means 0–100, 100 = open. A legacy Tuya reading is display-only.
 *  An explicit semantic, even invalid or read-only, always blocks that fallback. */
export function positionPoint(device, legacy = false) {
  const points = device?.points?.filter((point) => point.semantic === 'position') ?? [];
  if (points.length) return points.length === 1 ? points[0] : null;
  return legacy ? pointOf(device, 'percent_control') : null;
}

/** A motor order identifies a cover even read-only or offline; access is separate.
 *  Only an already identified cover may opt into close/stop/cycle-only legacy
 *  controls. They participate in the same ambiguity check, never a fallback. */
export function coverOrder(device, allowPartial = false) {
  const legacyCommands = allowPartial ? ['open', 'close', 'stop', 'cycle'] : ['open'];
  const points = device?.points?.filter((point) => point.kind?.type === 'enum'
    && ((enumChoice(point.kind.values, 'open') && enumChoice(point.kind.values, 'close'))
      || (point.key === 'control' && legacyCommands.some((command) => enumChoice(point.kind.values, command))))) ?? [];
  return points.length === 1 ? points[0] : null;
}

/** Triggers (a gate's contacts, a garage door): writable `control` points whose
 *  only value is `cycle`. They are orders, never a state, and never a cover:
 *  `coverOrder` handles one `control` point with open/close, this is one button
 *  per point. */
export function impulsePoints(device) {
  return device?.points?.filter((point) => point.semantic === 'control'
    && point.kind?.type === 'enum'
    && point.kind.values?.length === 1
    && point.kind.values[0] === 'cycle') ?? [];
}

/** A security panel's arm mode. Tuya's standard `system_arm_type` says it;
 *  any other enum that names both `disarmed` and `armed` is taken as one too.
 *  By default, only writable points are considered: a physical panel should be
 *  commandable. Pass `writable = false` to include read-only status enums. */
export function alarmPoint(device, writable = true) {
  const points = device?.points?.filter((point) => !writable || point.access?.write) ?? [];
  const panel = (point) =>
    point?.kind?.type === 'enum' &&
    Array.isArray(point.kind.values) &&
    point.kind.values.includes('disarmed') &&
    point.kind.values.includes('armed');
  return points.find((point) => point.key === 'system_arm_type' && panel(point)) ?? points.find(panel) ?? null;
}

/** Settings that make the alarm weaker once turned off: a silenced siren, a
 *  cut GSM link. Turning one off deserves the same confirmation as arming —
 *  a silent panel watches without warning anyone. */
const WEAKENING = new Set(['inside_siren_en', 'wireless_siren_en', 'inside_siren_sound', 'gsm_en']);
const OFF = new Set([false, 'OFF', 'off']);

export function weakensAlarm(key, value) {
  return WEAKENING.has(key) && OFF.has(value);
}

/** Reading power and commanding it are separate capabilities. */
export function powerPoint(device, writable = true) {
  // A shutter's state is a motor order, never an on/off switch.
  if (device?.points?.some((point) => point.semantic === 'position') || coverOrder(device)) return null;
  const points = device?.points?.filter((point) => !writable || point.access?.write) ?? [];
  const point = points.find((point) => point.semantic === 'on_off' && point.kind.type === 'binary')
    ?? points.find((point) => ['on', 'switch_1', 'switch', 'state'].includes(point.key)
      && (point.kind.type === 'binary' || (point.kind.type === 'enum'
        && enumChoice(point.kind.values, 'on') && enumChoice(point.kind.values, 'off'))));
  return point?.key ?? null;
}

/** The device's phase-1 voltage point, when it declares one (the Linky-TIC
 *  driver's `voltage_1`, a teleinfo profile's `tension`). Reading the value
 *  must go through the found key: profile point names differ per driver. */
export const voltagePoint = (device) => device?.points?.find((point) => point.semantic === 'voltage') ?? null;

/** A Zigbee thermostatic valve (SONOFF TRVZB, TRV-ZBT) states its setpoint the
 *  ZCL way, never as an air conditioner's `target_temperature`. Recognised by
 *  what it exposes, nothing is declared. Zigbee2MQTT thermostats only: a valve
 *  on another protocol may name its points differently (a Z-Wave Danfoss has
 *  `temperature` and a setpoint but no `system_mode`) and is not matched. */
export const isValve = (device) => !!pointOf(device, 'occupied_heating_setpoint') && !!pointOf(device, 'system_mode')
  // A Zigbee air-conditioner remote (Nodon IRB-4-1-00) states both setpoints: it cools, a valve does not.
  && !pointOf(device, 'occupied_cooling_setpoint');

/** A Zigbee air-conditioner remote (Nodon IRB-4-1-00): both ZCL setpoints and a
 *  system mode. It is a climate device, not a valve: it has no `target_temperature`. */
export const isZigbeeClimate = (device) => !!pointOf(device, 'occupied_cooling_setpoint') && !!pointOf(device, 'system_mode');

/** The points a climate device is read and ordered through. `mode` is its
 *  current mode, when known: a Zigbee remote sets the cooling setpoint when it
 *  cools and the heating one when it heats (cooling otherwise). */
export const climateKeys = (device, mode = null) => {
  if (isValve(device)) return { temperature: 'local_temperature', target: 'occupied_heating_setpoint', mode: 'system_mode' };
  if (isZigbeeClimate(device)) {
    const heating = mode === 'heat' && pointOf(device, 'occupied_heating_setpoint');
    return { temperature: 'local_temperature', target: heating ? 'occupied_heating_setpoint' : 'occupied_cooling_setpoint', mode: 'system_mode' };
  }
  return { temperature: 'temperature', target: 'target_temperature', mode: 'mode' };
};

const BRIDGE_KINDS = new Map([
  ['Airzone system', 'climate'],
  ['Overkiz RollerShutter', 'cover'],
  ['Overkiz Gate', 'cover'],
  ['Overkiz Window', 'cover'],
  ['Home Assistant light', 'light'],
  ['Home Assistant switch', 'plug'],
  ['Home Assistant media_player', 'speaker'],
  ['Home Assistant climate', 'climate'],
  ['Home Assistant cover', 'cover'],
]);

/** Stable adapter hints help an on/off-only light; never used by the guard. */
export const knownDeviceKind = (device) => BRIDGE_KINDS.get(device?.model) ?? null;
