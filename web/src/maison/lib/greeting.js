// The wall's greeting: when the camera beside the screen recognises someone
// (a face point, `frigate:<camera>/face`), the mascot says a word, but only
// when there is something useful for them today (their events and the whole
// family's), once a day per person, and never at night. Nothing to say:
// nothing said. Pure functions, tested in greeting.test.js.

const plain = (s) =>
  String(s ?? '')
    .normalize('NFD')
    .replace(/[̀-ͯ]/g, '')
    .trim()
    .toLowerCase();

const who = (c) => c.person || c.name;

/** The calendars' person a recognised name is (« Eloise » is « Éloïse »), or null. */
export function personOf(name, calendars) {
  const n = plain(name);
  if (!n || n === 'famille') return null;
  for (const c of calendars ?? []) {
    const p = plain(who(c));
    if (p === n || p.split(/\s+/)[0] === n) return who(c);
  }
  return null;
}

const pad = (n) => String(n).padStart(2, '0');
const dayText = (d) => `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
const momentText = (d) => `${dayText(d)}T${pad(d.getHours())}:${pad(d.getMinutes())}`;

/** What is still ahead today for that person: their events and the family's,
 *  timed ones not over yet, then the day's all-day ones; at most two. */
export function aheadFor(person, calendars, events, now) {
  const p = plain(person);
  const mine = new Set(
    (calendars ?? []).filter((c) => plain(who(c)) === p || plain(who(c)) === 'famille').map((c) => c.id),
  );
  const day = dayText(now);
  const moment = momentText(now);
  const seen = new Set();
  return (events ?? [])
    .filter((e) => mine.has(e.calendar) && typeof e.start === 'string' && typeof e.end === 'string')
    .filter((e) => (e.all_day ? e.start <= day && day < e.end : e.start.slice(0, 10) === day && e.end > moment))
    .sort((a, b) => Number(a.all_day) - Number(b.all_day) || a.start.localeCompare(b.start))
    .filter((e) => {
      const key = `${plain(e.name)}|${e.start}`;
      if (seen.has(key)) return false;
      seen.add(key);
      return true;
    })
    .slice(0, 2)
    .map((e) => ({ name: String(e.name ?? '').trim(), time: e.all_day ? null : e.start.slice(11, 16) }));
}

/** Whether the mascot may speak now: in the day (6 h to 21 h), and not
 *  already for that person today (`said`: person → day of the last word). */
export function mayGreet(person, said, now) {
  const h = now.getHours();
  if (h < 6 || h >= 21) return false;
  return (said ?? {})[plain(person)] !== dayText(now);
}

/** The memory, once spoken to that person today. */
export const spoken = (person, said, now) => ({ ...(said ?? {}), [plain(person)]: dayText(now) });

/** One more person in an open greeting: names and things ahead, without twice the same. */
export function join(open, person, ahead) {
  const names = open?.names ?? [];
  const items = open?.items ?? [];
  const known = new Set(items.map((i) => `${plain(i.name)}|${i.time}`));
  return {
    names: names.includes(person) ? names : [...names, person],
    items: [...items, ...ahead.filter((i) => !known.has(`${plain(i.name)}|${i.time}`))].slice(0, 3),
  };
}
