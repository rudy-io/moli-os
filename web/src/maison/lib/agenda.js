// The calendar page (« Calendrier », the wall's): what `/api/agenda` says
// of some days, laid out as a day, a week or a month. Pure functions,
// tested in agenda.test.js. Days are `AAAA-MM-JJ` strings, times
// `AAAA-MM-JJTHH:MM`, both in the house's time zone: compared as text,
// never through a Date (no time zone shift).

/** The colours given to calendars without their own, in order. Distinct
 *  enough to tell people apart from across the room, in day and night. */
export const PALETTE = ['#4b74f2', '#e4572e', '#2c9a88', '#d99a00', '#9b5de5', '#e0457b', '#0096c7', '#6a994e'];

/** The views, and how many days each shows. */
export const VIEWS = ['jour', 'semaine', 'mois'];

const pad = (n) => String(n).padStart(2, '0');

/** `AAAA-MM-JJ` of a local Date. */
export const dayOf = (date) => `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;

/** A day as a local Date at noon (safe from summer time). */
export const dateOf = (day) => {
  const [y, m, d] = String(day).split('-').map(Number);
  return new Date(y, m - 1, d, 12);
};

/** `n` days after `day` (before when negative). */
export function addDays(day, n) {
  const d = dateOf(day);
  d.setDate(d.getDate() + n);
  return dayOf(d);
}

/** The Monday of `day`'s week. */
export function monday(day) {
  const back = (dateOf(day).getDay() + 6) % 7;
  return addDays(day, -back);
}

/** The first day of `day`'s month. */
export const firstOfMonth = (day) => `${day.slice(0, 8)}01`;

/** `day` moved by `n` months, on the first of the month. */
export function addMonths(day, n) {
  const d = dateOf(firstOfMonth(day));
  d.setMonth(d.getMonth() + n);
  return dayOf(d);
}

/** What to ask for a view around `anchor`: the first day and the number
 *  of days. A week is seven days from the anchor (today on the wall: what
 *  is coming, not what is past); a month is whole weeks, Monday first. */
export function span(view, anchor) {
  if (view === 'jour') return { from: anchor, days: 1 };
  if (view === 'mois') {
    const first = firstOfMonth(anchor);
    const from = monday(first);
    const last = addDays(addMonths(first, 1), -1);
    const weeks = Math.ceil((daysBetween(from, last) + 1) / 7);
    return { from, days: weeks * 7 };
  }
  return { from: anchor, days: 7 };
}

/** Whole days from `a` to `b`. */
export function daysBetween(a, b) {
  return Math.round((dateOf(b) - dateOf(a)) / 86_400_000);
}

/** Where the arrows lead: the anchor of the previous or next page. */
export function step(view, anchor, direction) {
  if (view === 'jour') return addDays(anchor, direction);
  if (view === 'mois') return addMonths(anchor, direction);
  return addDays(anchor, 7 * direction);
}

/** Each calendar with its colour (its own, else the palette's, by order)
 *  and a key unique across drivers. */
export function legend(calendars) {
  return (calendars ?? []).map((c, i) => ({
    ...c,
    key: `${c.instance}:${c.id}`,
    color: /^#[0-9a-f]{6}$/i.test(c.color ?? '') ? c.color : PALETTE[i % PALETTE.length],
  }));
}

/** The day an event's time falls on (`AAAA-MM-JJ`). */
const dayPart = (moment) => moment.slice(0, 10);

/** The days an event covers, as `[first, last]` (both included). A day
 *  event ends the day after its last day; a timed one that ends at
 *  midnight does not reach the next day. */
export function covers(event) {
  const first = dayPart(event.start);
  let last;
  if (event.all_day) {
    last = addDays(event.end, -1);
  } else {
    last = dayPart(event.end);
    if (event.end.slice(11) === '00:00' && last > first) last = addDays(last, -1);
  }
  return [first, last < first ? first : last];
}

/** The events of each day of `days`, with what the page needs to draw
 *  them: their calendar's colour and name, the hour they start that day
 *  (none on a day they only continue), and whether they are over at
 *  `now` (`AAAA-MM-JJTHH:MM`). Hidden calendars (`hidden`, a set of keys)
 *  are left out. Day events first, then by hour. */
export function byDay(data, days, hidden = new Set(), now = '') {
  const calendars = new Map(legend(data?.calendars).map((c) => [c.key, c]));
  const out = new Map(days.map((d) => [d, []]));
  for (const event of data?.events ?? []) {
    const calendar = calendars.get(`${event.instance}:${event.calendar}`);
    if (!calendar || hidden.has(calendar.key)) continue;
    const [first, last] = covers(event);
    for (const day of days) {
      if (day < first || day > last) continue;
      const starts = !event.all_day && day === first;
      out.get(day).push({
        ...event,
        key: `${calendar.key}:${event.start}:${event.name}`,
        color: calendar.color,
        calendarName: calendar.name,
        // Begun another day: shown as running all day long.
        allDay: event.all_day || !starts,
        hour: starts ? event.start.slice(11, 16) : null,
        endHour: !event.all_day && dayPart(event.end) === day ? event.end.slice(11, 16) : null,
        continues: day > first,
        over: !!now && (event.all_day ? addDays(event.end, -1) < now.slice(0, 10) : event.end <= now),
      });
    }
  }
  for (const list of out.values()) {
    list.sort((a, b) => Number(b.allDay) - Number(a.allDay) || (a.hour ?? '').localeCompare(b.hour ?? '') || a.name.localeCompare(b.name));
  }
  return out;
}

/** The public holiday of each day: `Map(day → name)`. */
export const holidaysOf = (data) => new Map((data?.holidays ?? []).map((h) => [h.day, h.name]));

/** The days of a view, in order. */
export function daysOf(from, count) {
  return Array.from({ length: count }, (_, i) => addDays(from, i));
}

/** An online calendar still waiting for its address. */
export const waiting = (calendars) => (calendars ?? []).filter((c) => c.online && c.address === false);

/** The hidden calendars of this screen, read from what was saved. */
export function readHiddenCalendars(saved) {
  try {
    const list = JSON.parse(saved ?? '[]');
    return new Set(Array.isArray(list) ? list.filter((k) => typeof k === 'string') : []);
  } catch {
    return new Set();
  }
}

/** Minutes since midnight of `HH:MM`. */
export const minutes = (hour) => Number(hour.slice(0, 2)) * 60 + Number(hour.slice(3, 5));

/** A day's timed events as `{ ...event, from, to }` in minutes: from its
 *  start that day (midnight when it began before) to its end that day
 *  (midnight when it goes on); at least half an hour, to stay readable. */
export function timed(list) {
  return list
    .filter((e) => !e.all_day)
    .map((e) => {
      const from = e.hour ? minutes(e.hour) : 0;
      const end = e.endHour ? minutes(e.endHour) : 24 * 60;
      return { ...e, from, to: Math.min(24 * 60, Math.max(end, from + 30)) };
    });
}

/** Events that overlap put side by side: each gets `lane` (0, 1…) and
 *  `lanes`, how many lanes its group of overlapping events needs. */
export function lanes(list) {
  const out = [];
  let group = [];
  let ends = [];
  let groupEnd = -1;
  const close = () => {
    for (const e of group) e.lanes = ends.length;
    group = [];
    ends = [];
    groupEnd = -1;
  };
  for (const e of [...list].sort((a, b) => a.from - b.from || b.to - a.to)) {
    if (group.length && e.from >= groupEnd) close();
    let lane = ends.findIndex((end) => end <= e.from);
    if (lane < 0) {
      lane = ends.length;
      ends.push(e.to);
    } else {
      ends[lane] = e.to;
    }
    const placed = { ...e, lane, lanes: 1 };
    group.push(placed);
    out.push(placed);
    groupEnd = Math.max(groupEnd, e.to);
  }
  close();
  return out;
}

/** The hours a day's timeline shows: 8:00 to 20:00, widened to what it
 *  holds, in whole hours. */
export function hoursShown(list) {
  let first = 8 * 60;
  let last = 20 * 60;
  for (const e of list) {
    first = Math.min(first, Math.floor(e.from / 60) * 60);
    last = Math.max(last, Math.ceil(e.to / 60) * 60);
  }
  return { first, last: Math.min(last, 24 * 60) };
}
