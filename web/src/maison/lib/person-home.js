// A person's own Accueil (home.json `people.<id>`): the few things they use,
// as big buttons, shown when Moli recognises them. Everyone else keeps the
// house's Accueil, and so does that person one tap away (`#/accueil`).
// Pure, tested in person-home.test.js.

/** What a page is made of (`moli-api` home_layout checks the same names). */
export const PERSON_BLOCKS = ['buttons', 'light', 'lights', 'climate', 'warmth'];

const list = (v) => (Array.isArray(v) ? v : []);
const own = (o, key) => (o && typeof o === 'object' && Object.hasOwn(o, key) ? o[key] : null);

/** `<device>/<key>` cut in two, or null. */
export function cutPoint(point) {
  const at = String(point ?? '').lastIndexOf('/');
  return at > 0 && at < point.length - 1 ? { id: point.slice(0, at), key: point.slice(at + 1) } : null;
}

/** One big button: a page to open, lights to put out, or a point to switch
 *  (with a `value`: to set). Null when it is none of these. */
function button(b) {
  if (!b || typeof b !== 'object') return null;
  if (typeof b.page === 'string' && b.page) return { ...b, does: 'open' };
  if (list(b.off).length) return { ...b, does: 'off' };
  const at = cutPoint(b.point);
  return at ? { ...b, ...at, does: b.value === undefined ? 'switch' : 'set' } : null;
}

/** A block made safe, or null when there is nothing to draw. */
function block(b) {
  if (!b || typeof b !== 'object' || !PERSON_BLOCKS.includes(b.kind)) return null;
  if (b.kind === 'buttons') {
    const items = list(b.items).map(button).filter(Boolean);
    return items.length ? { ...b, items } : null;
  }
  if (b.kind === 'light') return list(b.lights).length ? b : null;
  if (b.kind === 'lights') {
    const items = list(b.items).filter((l) => typeof l?.id === 'string');
    return items.length ? { ...b, items } : null;
  }
  return b.kind === 'climate' && typeof b.id !== 'string' ? null : b;
}

/** The person's own page, or null: they get the house's Accueil. */
export function personHome(config, id) {
  const mine = own(config?.people, id);
  const blocks = list(mine?.page).map(block).filter(Boolean);
  if (!blocks.length) return null;
  return { id, name: typeof mine.name === 'string' ? mine.name : null, blocks, menu: Array.isArray(mine.menu) ? mine.menu : null };
}

/** Whose page the address shows: one's own on the Accueil, or anyone's at
 *  `ecran/<id>` (to see it before they do). Null: an ordinary page. */
export function shownPerson(config, route, me) {
  const [page, id] = String(route ?? '').split('/');
  if (page === '') return me ? personHome(config, me) : null;
  return page === 'ecran' && id ? personHome(config, id) : null;
}

/** The menu while the person stays on their own pages: the Accueil and the
 *  tabs they asked for, in their order. Null (the house's menu) on any other page. */
export function personTabs(tabs, mine, page) {
  if (!mine?.menu || (page !== '' && !mine.menu.includes(page))) return null;
  return ['', ...mine.menu.filter((p) => p !== '')].map((p) => tabs.find((tab) => tab.path === p)).filter(Boolean);
}
