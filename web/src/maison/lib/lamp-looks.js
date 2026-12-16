// What a lamp can be asked to look like, shared by every light control: the
// whites and colours on offer, and how a lamp's own numbers read (some bulbs
// count their white in mireds, some their level up to 254).

// [catalogue key of its name, kelvin, look]; and [key, colour sent to the lamp].
export const WHITES = [
  ['commun.lampe.blanc_chaud', 2700, '#ffc58a'],
  ['commun.lampe.blanc_neutre', 4000, '#ffe9d2'],
  ['commun.lampe.blanc_froid', 6500, '#eef3ff'],
];
export const COLORS = [
  ['commun.lampe.couleur_rouge', '#ff1a1a'],
  ['commun.lampe.couleur_orange', '#ff7a00'],
  ['commun.lampe.couleur_jaune', '#ffd000'],
  ['commun.lampe.couleur_vert', '#16d94a'],
  ['commun.lampe.couleur_cyan', '#00d0ff'],
  ['commun.lampe.couleur_bleu', '#1f4dff'],
  ['commun.lampe.couleur_violet', '#8a2be2'],
  ['commun.lampe.couleur_rose', '#ff2d9a'],
];

const spec = (d, key) => d?.points?.find((p) => p.key === key && p.access?.write) ?? null;

/** A level in percent, on the lamp's own scale (up to 100, or up to 254). */
export function levelFor(d, percent) {
  const { min = 0, max = 100 } = spec(d, 'brightness')?.kind ?? {};
  const v = max > 100 ? Math.round((percent / 100) * max) : percent;
  return Math.min(max, Math.max(min, v));
}

/** The lamp's level read back in percent, or null when it says none. */
export function percentOf(d, raw) {
  if (typeof raw !== 'number') return null;
  const max = spec(d, 'brightness')?.kind?.max ?? 100;
  return Math.round(max > 100 ? (raw / max) * 100 : raw);
}

/** The white a bulb gives, in kelvins; null when it shows a colour or says
 *  nothing. Some keep their last white after a colour: the latest one counts. */
export function kelvinOf(d) {
  const { color_temp: temp, color } = d?.state ?? {};
  const raw = temp?.value;
  if (typeof raw !== 'number' || raw <= 0) return null;
  if (typeof color?.value === 'string' && color.ts > temp.ts + 5000) return null;
  const point = d?.points?.find((p) => p.key === 'color_temp');
  return Math.round(point?.unit === 'mired' || (point?.kind?.max ?? 0) <= 1000 ? 1e6 / raw : raw);
}
