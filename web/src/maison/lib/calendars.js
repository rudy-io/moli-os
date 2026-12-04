// Système › Calendrier: what `/api/calendars` says of the months ahead,
// put in order for the card. Pure functions, tested in calendars.test.js.

/** A `calendar` driver is declared: the card only shows then. */
export const calendarPresent = (drivers) => (drivers ?? []).some((d) => d.kind === 'calendar');

/** The colour of each calendar's dot, in the order they are declared. */
export const DOTS = ['var(--cool)', 'var(--warm)', 'var(--good)', 'var(--alert)', 'var(--sun)'];

/** `AAAA-MM-JJ` as a local date (no time zone shift). */
const day = (text) => {
  const [y, m, d] = String(text).split('-').map(Number);
  return new Date(y, m - 1, d);
};

/** Every line of the card, in date order: the calendars' events (with
 *  their calendar's index, for the dot) and the public holidays. A quiet
 *  calendar's event and a holiday make the day quiet. */
export function entries(data) {
  if (!data) return [];
  const out = [];
  (data.calendars ?? []).forEach((c, index) => {
    for (const e of c.events ?? []) {
      out.push({ name: e.name, first: e.first, last: e.last, calendar: c.name, index, quiet: !!c.quiet, holiday: false });
    }
  });
  for (const h of data.holidays ?? []) {
    out.push({ name: h.name, first: h.day, last: h.day, calendar: null, index: -1, quiet: true, holiday: true });
  }
  return out.sort((a, b) => a.first.localeCompare(b.first) || a.last.localeCompare(b.last) || a.name.localeCompare(b.name));
}

/** The lines grouped by the month they start in: `[{ key: 'AAAA-MM', items }]`. */
export function byMonth(items) {
  const months = [];
  for (const item of items) {
    const key = item.first.slice(0, 7);
    let month = months.at(-1);
    if (!month || month.key !== key) {
      month = { key, items: [] };
      months.push(month);
    }
    month.items.push(item);
  }
  return months;
}

/** « décembre 2026 », in the dashboard's language. */
export function monthName(key, locale) {
  return day(`${key}-01`).toLocaleDateString(locale, { month: 'long', year: 'numeric' });
}

/** « 25 déc. » for one day, « 19 déc. → 3 janv. » for several. */
export function span(item, locale) {
  const format = (text) => day(text).toLocaleDateString(locale, { day: 'numeric', month: 'short' });
  return item.first === item.last ? format(item.first) : `${format(item.first)} → ${format(item.last)}`;
}

/** Whether the line is happening today (begun before, or starting today). */
export const ongoing = (item, today) => !!today && item.first <= today && today <= item.last;
