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
      // `uid`: an event of the house's own calendar, that a person removes.
      out.push({ name: e.name, first: e.first, last: e.last, calendar: c.name, index, quiet: !!c.quiet || !!e.quiet, holiday: false, uid: e.uid ?? null, instance: c.instance });
    }
  });
  for (const h of data.holidays ?? []) {
    out.push({ name: h.name, first: h.day, last: h.day, calendar: null, index: -1, quiet: true, holiday: true });
  }
  return out.sort((a, b) => a.first.localeCompare(b.first) || a.last.localeCompare(b.last) || a.name.localeCompare(b.name));
}

/** The lines grouped by the month they start in: `[{ key: 'AAAA-MM', items }]`.
 *  With `today` and `until`, every month between them is there, even one
 *  with no event (its weekends are still quiet days). */
export function byMonth(items, today, until) {
  const months = [];
  if (today && until) {
    const end = until.slice(0, 7);
    for (let key = today.slice(0, 7); key <= end; key = nextMonth(key)) months.push({ key, items: [] });
  }
  for (const item of items) {
    const key = item.first.slice(0, 7);
    let month = months.find((m) => m.key === key);
    if (!month) {
      month = { key, items: [] };
      months.push(month);
      months.sort((a, b) => a.key.localeCompare(b.key));
    }
    month.items.push(item);
  }
  return months;
}

function nextMonth(key) {
  const [y, m] = key.split('-').map(Number);
  return m === 12 ? `${y + 1}-01` : `${y}-${String(m + 1).padStart(2, '0')}`;
}

/** The weekend days of month `key` (`AAAA-MM`) from `today` to `until`, as
 *  runs of day numbers: « 5-6, 12-13, 19-20, 26-27 » ; « 1, 7-8 … » when the
 *  month starts on a Sunday. Empty when none is left. */
export function weekends(key, today, until) {
  const runs = [];
  const [y, m] = key.split('-').map(Number);
  const days = new Date(Date.UTC(y, m, 0)).getUTCDate();
  for (let d = 1; d <= days; d += 1) {
    const text = `${key}-${String(d).padStart(2, '0')}`;
    const weekday = new Date(Date.UTC(y, m - 1, d)).getUTCDay();
    if ((weekday !== 0 && weekday !== 6) || text < today || (until && text > until)) continue;
    const run = runs.at(-1);
    if (run && run.at(-1) === d - 1) run.push(d);
    else runs.push([d]);
  }
  return runs.map((run) => (run.length > 1 ? `${run[0]}-${run.at(-1)}` : `${run[0]}`)).join(', ');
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

/** How far ahead the Accueil's reminder looks, in days. */
export const REMINDER_DAYS = 21;

/** The next event worth a word on the Accueil (#375): a public holiday or a
 *  quiet calendar's event by default; with home.json `reminders`, only the
 *  calendars it names (by name, `"holidays"` for the public holidays), and
 *  `false` for none. Begun or within REMINDER_DAYS: `{ ...entry, days }`
 *  (0 today or under way, 1 tomorrow); otherwise null. */
export function reminder(data, chosen, today = data?.today) {
  if (!data || !today || chosen === false) return null;
  const names = Array.isArray(chosen) ? chosen : null;
  const keep = (item) => (names ? names.includes(item.holiday ? 'holidays' : item.calendar) : item.quiet);
  const next = entries(data).find((item) => keep(item) && item.last >= today);
  if (!next) return null;
  const days = Math.max(0, Math.round((day(next.first) - day(today)) / 86_400_000));
  return days > REMINDER_DAYS ? null : { ...next, days };
}

/** The reminder in words: « Aujourd'hui : … », « … jusqu'au 3 janv. »,
 *  « Demain : … », « … dans 8 jours » ; a holiday says it is one. */
export function reminderText(r, t, locale) {
  if (!r) return '';
  const name = r.holiday ? t('maison.accueil.rappel_ferie', { name: r.name }) : r.name;
  if (r.days > 1) return t('maison.accueil.rappel_dans', { name, count: r.days });
  if (r.days === 1) return t('maison.accueil.rappel_demain', { name });
  if (r.first !== r.last) {
    const until = day(r.last).toLocaleDateString(locale, { day: 'numeric', month: 'short' });
    return t('maison.accueil.rappel_jusqua', { name, date: until });
  }
  return t('maison.accueil.rappel_aujourdhui', { name });
}
