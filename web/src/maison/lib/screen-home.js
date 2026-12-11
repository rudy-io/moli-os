// A screen's own home page: the page it opens on (the wall's calendar, a
// kitchen tablet's plan…) and how long it may be left on another page
// before coming back to it. Kept by the screen (its preferences); the
// address may set them, for a screen nobody configures by hand:
// `?accueil=calendrier&retour=5`. The home may change with the hour
// (`?accueil=calendrier,10h:energie,18h:calendrier`: the calendar in the
// morning, the energy in the day), and the screen may sleep (a black page)
// when nobody is in the room (`&veille=10&presence=<device>/<point>,…`:
// what keeps it awake; `&reveil=…`: what wakes it, by default the same),
// and show the doorbell when someone rings or stands at the door
// (`&sonnette=<device>`), and greet whom its camera recognises
// (`&salut=<device>/<face point>`, greeting.js), and read the family's
// photos from its own copy (`&photos=http://127.0.0.1:8797`, the dashboard's).
// Pure functions, tested in screen-home.test.js.

/** The return delays offered, in minutes (0: never). */
export const IDLE_CHOICES = [0, 2, 5, 15];

/** A page's path: lower case letters and dashes (no `#`, no `/`), or ''
 *  for the house's home. */
const pagePath = (text) => (/^[a-z][a-z-]{0,30}$/.test(text) ? text : null);

/** A saved delay, in minutes: one of the choices, else never. */
export function readIdle(saved) {
  const n = Number(saved);
  return Number.isInteger(n) && n >= 0 && n <= 240 ? n : 0;
}

/** A home: one page, or pages by the hour (`calendrier,10h:energie,18h30:calendrier`),
 *  as `[[minute of the day, page]]` (a page without an hour: from midnight), or null. */
export function homeSchedule(text) {
  const parts = String(text ?? '').split(',').map((x) => x.trim());
  const out = [];
  for (const part of parts) {
    const m = /^(?:(\d{1,2})(?:h|:)(\d{2})?:)?(.*)$/.exec(part);
    const page = m[3] === '' || m[3] === 'accueil' ? '' : pagePath(m[3]);
    if (page === null) return null;
    const hour = m[1] === undefined ? 0 : Number(m[1]);
    const minute = m[2] === undefined ? 0 : Number(m[2]);
    if (hour > 23 || minute > 59) return null;
    out.push([hour * 60 + minute, page]);
  }
  return out.sort((a, b) => a[0] - b[0]);
}

/** The home page at that time: the last one begun (before the first of the
 *  day: the day before's last). */
export function homeAt(text, date) {
  const list = homeSchedule(text);
  if (!list?.length) return '';
  const now = date.getHours() * 60 + date.getMinutes();
  const begun = list.filter(([m]) => m <= now);
  return (begun.length ? begun : list).at(-1)[1];
}

/** A presence point (`<device>/<key>`), or null. */
const pointPath = (text) => (/^\w[\w:.-]{0,79}\/\w[\w.-]{0,39}$/.test(text) && !text.includes('..') ? text : null);

/** Points, comma separated: the valid ones, joined again. */
export const pointList = (text) =>
  String(text ?? '')
    .split(',')
    .map((x) => pointPath(x.trim()))
    .filter(Boolean)
    .slice(0, 8)
    .join(',');

/** A device id, or null. */
const devicePath = (text) => (/^\w[\w:.-]{0,79}$/.test(text) && !text.includes('..') ? text : null);

/** What the address asks for, or null: `{ page?, idle?, sleep?, presence?, wake?, door?, greet?, photos? }`
 *  (`page`: the home, one page or pages by the hour). */
export function homeFromQuery(search) {
  const query = new URLSearchParams(search ?? '');
  const out = {};
  if (query.has('accueil')) {
    const raw = (query.get('accueil') ?? '').trim();
    if (homeSchedule(raw)) out.page = raw === 'accueil' ? '' : raw;
  }
  if (query.has('retour')) out.idle = readIdle(query.get('retour'));
  if (query.has('veille')) out.sleep = readIdle(query.get('veille'));
  if (query.has('presence')) out.presence = pointList(query.get('presence'));
  if (query.has('reveil')) out.wake = pointList(query.get('reveil'));
  if (query.has('sonnette')) out.door = devicePath((query.get('sonnette') ?? '').trim()) ?? '';
  if (query.has('photos')) {
    const u = (query.get('photos') ?? '').trim();
    // Only a photo server of the house itself (the screen's own, or one on
    // the home network): a link can't make the wall show someone else's.
    out.photos = /^https?:\/\/(localhost|127\.0\.0\.1|192\.168\.\d{1,3}\.\d{1,3}|10\.\d{1,3}\.\d{1,3}\.\d{1,3})(:\d{1,5})?$/.test(u) ? u : '';
  }
  if (query.has('salut')) out.greet = pointList(query.get('salut')).split(',')[0];
  return Object.keys(out).length ? out : null;
}

/** Whether the screen should sleep: a delay set, nobody seen nor any touch
 *  for that long, nobody there now, nothing open. */
export function sleepDue({ sleep, seen, touched, now, present, busy }) {
  if (!sleep || present || busy) return false;
  return now - Math.max(seen, touched) >= sleep * 60_000;
}

/** Whether it is time to go back home: a delay set, untouched that long,
 *  elsewhere than home, nothing open nor being written. */
export function idleDue({ idle, touched, now, route, home, busy }) {
  if (!idle || busy) return false;
  if (now - touched < idle * 60_000) return false;
  const page = String(route ?? '').split('/')[0] ?? '';
  return page !== (home ?? '') || String(route ?? '').includes('/');
}

/** Whether any of these points (`a/b,c/d`) is true in the devices. */
export function anyTrue(list, devices) {
  return String(list ?? '')
    .split(',')
    .filter(Boolean)
    .some((p) => {
      const at = p.lastIndexOf('/');
      return devices?.[p.slice(0, at)]?.state?.[p.slice(at + 1)]?.value === true;
    });
}
