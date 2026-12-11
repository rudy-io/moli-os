// Which cards the Accueil shows, and in what order (home.json `home`).
// Pure, tested in home-cards.test.js. Alerts, the alarm, the shortcuts and
// the house modes stay above, out of the list: they cannot be hidden by
// mistake. The server knows the same names (moli-api `home_layout`) to say
// which ones it does not know.

/** The Accueil's cards, by the name `home` gives them. */
export const HOME_CARDS = ['warmth', 'lights', 'energy', 'charts', 'routines', 'climate', 'robot', 'doorbell', 'remote', 'outdoor'];

/** Stacked in one column beside the lights, as they always were. */
const SIDE = ['energy', 'charts', 'routines'];

// `warmth` shows only with home.json `favorites.warmth`: first when it does.
const DEFAULT = ['warmth', 'lights', ...SIDE, 'climate', 'robot', 'doorbell', 'remote', 'outdoor'];

/** A name `home` may list: one of the Accueil's cards, or `custom:<id>` for
 *  one of the house's own (`cards`, `ids` of them). */
const known = (n, ids) => HOME_CARDS.includes(n) || (n.startsWith('custom:') && ids.includes(n.slice(7)));

/** The names `home` lists that the Accueil knows, each once, in its order;
 *  `null` without a list (the Accueil as it always was). */
export function homeList(home, ids = []) {
  if (!Array.isArray(home)) return null;
  const seen = new Set();
  return home.filter((n) => typeof n === 'string' && known(n, ids) && !seen.has(n) && seen.add(n));
}

/** The Accueil's slots, in order: a card's name, or `{ side: [...] }` for the
 *  column the energy, the charts and the routines share (placed where the
 *  first of them is listed). Without a list, the house's own cards (`ids`)
 *  come first, cards of the grid like the others. */
export function homeSlots(home, ids = []) {
  const names = homeList(home, ids) ?? [...ids.map((id) => `custom:${id}`), ...DEFAULT];
  const side = names.filter((n) => SIDE.includes(n));
  const slots = [];
  for (const n of names) {
    if (!SIDE.includes(n)) slots.push(n);
    else if (n === side[0]) slots.push({ side });
  }
  return slots;
}

/** The card a `custom:<id>` slot shows. */
export function customCard(slot, cards) {
  return typeof slot === 'string' && slot.startsWith('custom:') ? (cards ?? []).find((c) => c.id === slot.slice(7)) ?? null : null;
}
