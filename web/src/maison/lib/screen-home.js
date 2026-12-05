// A screen's own home page: the page it opens on (the wall's calendar, a
// kitchen tablet's plan…) and how long it may be left on another page
// before coming back to it. Kept by the screen (its preferences); the
// address may set them, for a screen nobody configures by hand:
// `?accueil=calendrier&retour=5`. Pure functions, tested in
// screen-home.test.js.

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

/** What the address asks for, or null: `{ page?, idle? }`. */
export function homeFromQuery(search) {
  const query = new URLSearchParams(search ?? '');
  const out = {};
  if (query.has('accueil')) {
    const raw = (query.get('accueil') ?? '').trim();
    const page = raw === '' || raw === 'accueil' ? '' : pagePath(raw);
    if (page !== null) out.page = page;
  }
  if (query.has('retour')) out.idle = readIdle(query.get('retour'));
  return Object.keys(out).length ? out : null;
}

/** Whether it is time to go back home: a delay set, untouched that long,
 *  elsewhere than home, nothing open nor being written. */
export function idleDue({ idle, touched, now, route, home, busy }) {
  if (!idle || busy) return false;
  if (now - touched < idle * 60_000) return false;
  const page = String(route ?? '').split('/')[0] ?? '';
  return page !== (home ?? '') || String(route ?? '').includes('/');
}
