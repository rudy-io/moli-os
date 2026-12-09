// The house's own cards (home.json `cards`, #343): which tile each item
// gets. Pure, tested in custom-card.test.js; the server has already bounded
// the cards and marked what the house no longer has (`missing`).

import { impulsePoints } from './capabilities.js';

/** The point `<device>/<key>` names, split at its last slash. */
export function splitPoint(point) {
  const at = String(point ?? '').lastIndexOf('/');
  return at > 0 ? [point.slice(0, at), point.slice(at + 1)] : [null, null];
}

/** Which tile an item gets: `missing`, `camera`, a device's own tile
 *  (`light`, `cover`, `impulse-device`, `device`), or for a point:
 *  `impulse`, `switch`, `binary` (a contact, a detector), `measure`, `value`.
 *  `d` is the item's device, `kind` its `deviceKind`. */
export function itemTile(item, d, kind) {
  if (item.missing || !d) return 'missing';
  if (item.camera) return 'camera';
  if (item.device) {
    if (kind === 'light' || kind === 'cover') return kind;
    return impulsePoints(d).length ? 'impulse-device' : 'device';
  }
  const [, key] = splitPoint(item.point);
  const spec = d.points?.find((p) => p.key === key);
  if (!spec) return 'missing';
  if (impulsePoints(d).some((p) => p.key === key)) return 'impulse';
  if (spec.kind?.type === 'binary') return spec.access?.write ? 'switch' : 'binary';
  if (spec.kind?.type === 'numeric') return 'measure';
  return 'value';
}

/** Whether a door, a gate or a window is open, from its contact point:
 *  Zigbee2MQTT's `contact` is true when closed, Tuya's `doorcontact_state`
 *  true when open; any other binary of meaning `contact` is read as Z2M's.
 *  `null` when the value is not known. */
export function contactOpen(key, value) {
  if (typeof value !== 'boolean') return null;
  return key === 'doorcontact_state' ? value : !value;
}
