// The family's page (« Famille ») and what the calendar shows of it: pure
// functions, tested in famille.test.js. Days are `AAAA-MM-JJ` strings.
import { addDays, dateOf, daysBetween } from './agenda.js';

/** The day's number in the week: 1 Monday … 7 Sunday. */
export const weekday = (day) => ((dateOf(day).getDay() + 6) % 7) + 1;

/** The moment of the day a routine belongs to, by the hour. */
export function momentOf(hour) {
  if (hour < 11) return 'matin';
  if (hour < 15) return 'midi';
  if (hour < 18) return 'apres-midi';
  return 'soir';
}

/** The chores of a person on a day (a chore without days is every day),
 *  each with whether it is done that day. */
export function choresOf(book, person, day) {
  const wd = weekday(day);
  return (book?.chores ?? [])
    .filter((c) => c.person === person && (!c.days?.length || c.days.includes(wd)))
    .map((c) => ({ ...c, done: (book.done ?? []).some((d) => d.chore === c.id && d.day === day) }));
}

/** A routine's steps on a day, each with whether it is ticked. */
export function stepsOf(book, routine, day) {
  return routine.steps.map((s, i) => ({ ...s, i, done: (book?.steps ?? []).some((d) => d.routine === routine.id && d.step === i && d.day === day) }));
}

/** The countdowns still to come, nearest first, with their days left. */
export function countdowns(book, today) {
  return (book?.countdowns ?? [])
    .map((c) => ({ ...c, left: daysBetween(today, c.day) }))
    .filter((c) => c.left >= 0)
    .sort((a, b) => a.left - b.left);
}

/** `HH:MM` one hour after `hour` (23:59 at most, the same day). */
function hourAfter(hour) {
  const m = Math.min(Number(hour.slice(0, 2)) * 60 + Number(hour.slice(3, 5)) + 60, 23 * 60 + 59);
  return `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`;
}

/** The calendar the family's own events go in when the house declares none. */
export const FAMILY_CALENDAR = { instance: 'moli', id: 'famille' };

/** The agenda's calendars, or the family's alone (`name`) when there is none:
 *  an event without a calendar would show nowhere. */
export const withFamily = (calendars, name) => (calendars?.length ? calendars : [{ ...FAMILY_CALENDAR, name }]);

/** The family's own events as the agenda gives events: one per person in
 *  their calendar (the bands of a shared event join them again), in the
 *  family's calendar when it is for nobody in particular or for someone
 *  without a calendar. `calendars` are the agenda's (with `person`). */
export function asAgenda(events, calendars) {
  const list = calendars ?? [];
  const plain = (s) => String(s ?? '').normalize('NFD').replace(/[̀-ͯ]/g, '').trim().toLowerCase();
  const ofPerson = (name) => list.find((c) => plain(c.person ?? c.name) === plain(name));
  const family = list.find((c) => plain(c.person ?? c.name) === 'famille') ?? list[0];
  const out = [];
  for (const e of events ?? []) {
    const homes = e.people?.length ? [...new Set(e.people.map((p) => ofPerson(p) ?? family))] : [family];
    for (const cal of homes) {
      if (!cal) continue;
      const timed = !!e.start && !e.last;
      out.push({
        instance: cal.instance,
        calendar: cal.id,
        name: e.name,
        location: e.location ?? null,
        all_day: !timed,
        start: timed ? `${e.day}T${e.start}` : e.day,
        end: timed ? `${e.day}T${e.end ?? hourAfter(e.start)}` : addDays(e.last ?? e.day, 1),
        moli: e.id,
        note: e.note ?? null,
      });
    }
  }
  return out;
}

/** The ingredients written as a line (« pâtes, tomates, basilic »). */
export const ingredientsOf = (text) =>
  String(text ?? '')
    .split(/[,;\n]+/)
    .map((s) => s.trim())
    .filter(Boolean);

/** Emojis to choose from, by kind of thing. */
export const EMOJIS = {
  taches: ['🧹', '🛏️', '🍽️', '🧺', '🪥', '🐶', '🐱', '🌱', '🗑️', '📚', '🎒', '🧸', '👕', '🚿', '🥕', '⭐'],
  routines: ['🌅', '🌙', '🪥', '👕', '🥣', '🎒', '🛁', '📖', '😴', '🧴', '👟', '💧', '🧸', '🙏'],
  recompenses: ['🍦', '🎬', '🎮', '🛝', '🍕', '📺', '🎁', '🧁', '🏊', '🎨', '🚲', '⭐'],
  horaires: ['🧸', '🏫', '🎒', '⚽', '🎨', '🏊', '🎵', '🥋', '🩰', '👵', '🚌', '🏡'],
  comptes: ['🎄', '🎂', '🏖️', '✈️', '🎃', '🐣', '🎉', '⛷️', '🏕️', '🎒', '🎁', '❤️'],
};

// ---- Schedules: when a child is at the nursery, at school, at a club ----

/** The week of the month a day falls in (1 for days 1 to 7…). */
const nthOf = (day) => Math.ceil(Number(day.slice(8)) / 7);
/** Whether a day is the month's last of its weekday. */
const isLastOf = (day) => addDays(day, 7).slice(5, 7) !== day.slice(5, 7);

/** The school holidays a day is in (their name), or null. `holidays`:
 *  `[{name, from, until}]`, `until` the day after the last. */
export const holidayOn = (holidays, day) => (holidays ?? []).find((h) => h.from <= day && day < h.until)?.name ?? null;

/** Whether a schedule happens on a day by its rule (its days of the week,
 *  its days of the month), before holidays and days off. */
export function ruleHolds(s, day) {
  const wd = weekday(day);
  if (s.days?.includes(wd)) return true;
  return (s.monthly ?? []).some((m) => m.weekday === wd && (m.nth === -1 ? isLastOf(day) : m.nth === nthOf(day)));
}

/** The schedules that happen on a day, with that day's hours: never on a
 *  public holiday (`closed`, a Set or Map of days), nor in the school
 *  holidays for a school's, nor on a day taken off. */
export function schedulesOn(book, day, holidays, closed) {
  const out = [];
  for (const s of book?.schedules ?? []) {
    if ((s.from && day < s.from) || (s.until && day > s.until)) continue;
    if (s.off?.includes(day) || closed?.has?.(day)) continue;
    if (s.school && holidayOn(holidays, day)) continue;
    if (!ruleHolds(s, day)) continue;
    const h = s.changed?.[day];
    const usual = s.rides?.[weekday(day)] ?? {};
    out.push({ ...s, day, start: h?.start ?? s.start, end: h?.end ?? s.end, moved: !!h, drop: h?.drop ?? usual.drop ?? '', pick: h?.pick ?? usual.pick ?? '' });
  }
  return out.sort((a, b) => a.person.localeCompare(b.person) || a.start.localeCompare(b.start));
}

/** Minutes since midnight of `HH:MM`. */
export const minutesOf = (hour) => Number(hour.slice(0, 2)) * 60 + Number(hour.slice(3, 5));

/** `HH:MM` of minutes since midnight. */
export const hourOf = (m) => `${String(Math.floor(m / 60)).padStart(2, '0')}:${String(m % 60).padStart(2, '0')}`;

const same = (a, b) => String(a ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').trim().toLowerCase() === String(b ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').trim().toLowerCase();

/** A grown-up's day on the road: from home to each place in turn (straight
 *  from one to the next when there is no time to go home between), then
 *  home. From one place to another takes the longer of their two trips. */
function roadOf(stops) {
  const rides = [];
  let here = null; // the place being left; null: home
  const home = () => {
    if (here) rides.push({ from: here.leave, to: here.leave + here.travel, s: here.s });
    here = null;
  };
  for (const stop of [...stops].sort((a, b) => a.at - b.at || a.leave - b.leave)) {
    if (!stop.travel) {
      home();
      continue;
    }
    // The same place, or two children fetched at the same time: one stop.
    if (here && (here.s.id === stop.s.id || (stop.at === here.at && stop.at === stop.leave))) {
      here = { ...here, leave: Math.max(here.leave, stop.leave), travel: Math.max(here.travel, stop.travel) };
      continue;
    }
    if (here && stop.at - here.leave >= here.travel + stop.travel + 30) home();
    const t = here ? Math.max(here.travel, stop.travel) : stop.travel;
    rides.push({ from: stop.at - t, to: stop.at, s: stop.s });
    here = stop;
  }
  home();
  return rides;
}

/** A day's comings and goings, from its schedules (`schedulesOn`): where
 *  each one is (`place`) and on the road (`ride`), with the travel times
 *  and who drives the children (`adults`: the names of those who can).
 *  What happens at the same hours is one piece, its people together: the
 *  children and the parent in the same car are one ride. Each piece has a
 *  lane, so that pieces of the same time sit side by side. */
export function piecesOf(schedules, adults = []) {
  const adult = (name) => adults.some((a) => same(a, name));
  const raw = [];
  const stops = new Map();
  const stop = (name, at, leave, travel, s) => {
    const key = adults.find((a) => same(a, name)) ?? name;
    if (!stops.has(key)) stops.set(key, []);
    stops.get(key).push({ at, leave, travel, s });
  };
  for (const s of schedules) {
    const from = minutesOf(s.start);
    const to = minutesOf(s.end);
    const travel = s.travel ?? 0;
    raw.push({ kind: 'place', person: s.person, from, to, s });
    if (adult(s.person)) {
      stop(s.person, from, to, travel, s);
      continue;
    }
    if (!travel) continue;
    raw.push({ kind: 'ride', person: s.person, from: from - travel, to: from, s });
    raw.push({ kind: 'ride', person: s.person, from: to, to: to + travel, s });
    if (s.drop) stop(s.drop, from, from, travel, s);
    if (s.pick) stop(s.pick, to, to, travel, s);
  }
  for (const [person, list] of stops) for (const r of roadOf(list)) raw.push({ kind: 'ride', person, ...r });
  const merged = new Map();
  for (const r of raw) {
    const key = `${r.kind}:${r.from}:${r.to}`;
    const piece = merged.get(key) ?? { key, kind: r.kind, from: r.from, to: r.to, people: [], schedules: [] };
    if (!piece.people.some((p) => same(p, r.person))) piece.people.push(r.person);
    if (!piece.schedules.includes(r.s)) piece.schedules.push(r.s);
    merged.set(key, piece);
  }
  return laned([...merged.values()]);
}

/** Pieces given lanes: those of the same time side by side. */
export function laned(list) {
  const pieces = list.map((p) => ({ ...p })).sort((a, b) => a.from - b.from || b.to - a.to);
  const ends = [];
  for (const p of pieces) {
    let lane = ends.findIndex((end) => end <= p.from);
    if (lane === -1) lane = ends.push(0) - 1;
    ends[lane] = p.to;
    p.lane = lane;
  }
  for (const p of pieces) p.lanes = ends.length;
  return pieces;
}
