// A climate unit measures the air at its own outlet, up the wall: in heat it
// reads several degrees over the room. A house can tie the unit's card to a
// thermometer of the room (`sensor`) and to the point holding the room's
// target (`setpoint`, a thermostat kept by Moli or by an automation): the
// card then shows the room as it is and sets what the room should be at,
// never the unit's own setpoint.
//
// In home.json, an entry of `favorites.climate`:
//   { "id": "daikin:…", "name": "Salon",
//     "sensor": "zigbee:…/temperature", "setpoint": "maison:cible_salon/value" }

/** `device/key` → [device, key], or null for anything else. */
export function splitPoint(point) {
  if (typeof point !== 'string') return null;
  const i = point.lastIndexOf('/');
  if (i <= 0 || i === point.length - 1) return null;
  const device = point.slice(0, i);
  return device.includes(':') ? [device, point.slice(i + 1)] : null;
}

/** The room's thermometer and target tied to a unit, from the house's settings. */
export function climateLink(config, id) {
  const entry = (config?.favorites?.climate ?? []).find((c) => c?.id === id);
  return {
    sensor: splitPoint(entry?.sensor),
    setpoint: splitPoint(entry?.setpoint),
  };
}

/** A reading this old is no longer the room's temperature. */
export const STALE_MS = 30 * 60 * 1000;

/** The room's temperature: the tied thermometer while it is fresh, else the unit's own. */
export function roomTemperature({ sensorValue, sensorTs, unitValue, now = Date.now() }) {
  const fresh = typeof sensorValue === 'number' && (sensorTs == null || now - sensorTs <= STALE_MS);
  if (fresh) return { value: sensorValue, fromSensor: true };
  return { value: typeof unitValue === 'number' ? unitValue : null, fromSensor: false };
}
