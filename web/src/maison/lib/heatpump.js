// A heat pump read through its controller (Mitsubishi Ecodan through the
// ESPHome component: `room_temperature`, `water_feed_temperature`,
// `frequency`, `output_power`…), plus its own electricity meter. Pure.

/** What it does now: `off`, `defrost`, `hot_water`, `heating`, `cooling`,
 *  `idle` (the compressor waits), or `null` when nothing is known. */
export function phaseOf(v) {
  if (v.power_state === false) return 'off';
  if (typeof v.defrost === 'string' && v.defrost !== 'Normal' && v.defrost !== '') return 'defrost';
  const running = typeof v.frequency === 'number' && v.frequency > 0;
  const mode = String(v.operating_mode ?? '');
  if (!running) return v.power_state === true || mode ? 'idle' : null;
  if (/hot ?water|dhw/i.test(mode)) return 'hot_water';
  if (/cool/i.test(mode)) return 'cooling';
  return 'heating';
}

/** The pill of each phase. */
export const PHASE_TONE = { off: '', defrost: 'cool', hot_water: 'warm', heating: 'warm', cooling: 'cool', idle: 'good' };

/** Heat made for each unit of electricity (COP), only while it runs and
 *  both are measured; `null` otherwise (an idle pump draws its standby). */
export function cop(heatW, electricW, running = true) {
  if (!running) return null;
  if (typeof heatW !== 'number' || typeof electricW !== 'number') return null;
  if (!(heatW > 0) || !(electricW > 50)) return null;
  return Math.round((heatW / electricW) * 10) / 10;
}

/** A day's COP from its energy (kWh made, kWh used). */
export function dayCop(produced, consumed) {
  if (typeof produced !== 'number' || typeof consumed !== 'number' || !(consumed > 0)) return null;
  return Math.round((produced / consumed) * 10) / 10;
}

/** The water's drop through the house (flow − return), in °C. */
export function deltaT(feed, ret) {
  if (typeof feed !== 'number' || typeof ret !== 'number') return null;
  return Math.round((feed - ret) * 10) / 10;
}

/** The next set point a step away, kept in its bounds. */
export function stepped(current, kind, direction) {
  if (typeof current !== 'number') return null;
  const step = kind?.step > 0 ? kind.step : 0.5;
  const next = Math.round((current + direction * step) / step) * step;
  const min = Number.isFinite(kind?.min) ? kind.min : -Infinity;
  const max = Number.isFinite(kind?.max) ? kind.max : Infinity;
  return Math.min(max, Math.max(min, Math.round(next * 100) / 100));
}

/** The room set point's presets, as on Home Assistant's dashboard. */
// `key` names the word (`pac.preset.<key>`); a house's own presets
// (`heatpump.presets` in home.json) give a `name` instead.
export const DEFAULT_PRESETS = [
  { key: 'nuit', value: 17, icon: 'moon' },
  { key: 'eco', value: 18, icon: 'leaf' },
  { key: 'confort', value: 20, icon: 'home' },
];

/** The mode follows the room, or the water? (`Heating Room Temp`…) */
export const followsRoom = (mode) => typeof mode === 'string' && /room/i.test(mode);

const HOUR_MS = 3_600_000;

/** What a "yesterday" counter (`heating_energy_production_yesterday`: the
 *  kWh of the day before, held all day) adds up to over a `/api/history`
 *  window. Its value holds about 24 h, so the sum of the days is its time
 *  integral over 24 h — whatever the buckets' width and the days missing.
 *  Reads the hours of a point kept for ever (`[server] history_hourly`:
 *  buckets on whole hours, `count` hours each) or its raw changes; buckets
 *  of changes (a point not kept, read too far back) give no total.
 *  `{ kwh, days }` (`days`: how long the counter was known), or `null`. */
export function dailyTotal(series) {
  if (!series) return null;
  let kwhHours = 0;
  let hours = 0;
  if (series.buckets?.length) {
    for (const b of series.buckets) {
      if (b.ts % HOUR_MS !== 0 || !Number.isFinite(b.avg)) return null;
      kwhHours += b.avg * b.count;
      hours += b.count;
    }
  } else {
    const changes = [...(series.before ? [[series.from, series.before[1]]] : []), ...(series.raw ?? [])];
    changes.forEach(([at, value], i) => {
      const start = Math.max(at, series.from);
      const end = i + 1 < changes.length ? changes[i + 1][0] : series.to;
      if (typeof value === 'number' && end > start) {
        kwhHours += (value * (end - start)) / HOUR_MS;
        hours += (end - start) / HOUR_MS;
      }
    });
  }
  return hours > 0 ? { kwh: kwhHours / 24, days: hours / 24 } : null;
}

/** The COP over a long window, from the two "yesterday" counters' totals. */
export function periodCop(made, used) {
  if (!made || !used || !(used.kwh > 0)) return null;
  return { made: made.kwh, used: used.kwh, days: Math.min(made.days, used.days), cop: Math.round((made.kwh / used.kwh) * 100) / 100 };
}
