// Which cards the Accueil shows, and in what order (home.json `home`).
// Pure, tested in home-cards.test.js. Alerts, the alarm, the shortcuts and
// the house modes stay above, out of the list: they cannot be hidden by
// mistake. The server knows the same names (moli-api `home_layout`) to say
// which ones it does not know.

/** The Accueil's cards, by the name `home` gives them. */
export const HOME_CARDS = ['lights', 'energy', 'charts', 'routines', 'climate', 'robot', 'doorbell', 'remote', 'outdoor'];

/** Stacked in one column beside the lights, as they always were. */
const SIDE = ['energy', 'charts', 'routines'];

const DEFAULT = ['lights', ...SIDE, 'climate', 'robot', 'doorbell', 'remote', 'outdoor'];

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
 *  first of them is listed). */
export function homeSlots(home, ids = []) {
  const names = homeList(home, ids) ?? DEFAULT;
  const side = names.filter((n) => SIDE.includes(n));
  const slots = [];
  for (const n of names) {
    if (!SIDE.includes(n)) slots.push(n);
    else if (n === side[0]) slots.push({ side });
  }
  return slots;
}

/** The house's own cards (`cards`) shown under the shortcuts: all of them
 *  without a `home` list; with one, they take the place it gives them. */
export function cardsOnTop(home, cards) {
  return Array.isArray(home) || !Array.isArray(cards) ? [] : cards;
}

/** The card a `custom:<id>` slot shows. */
export function customCard(slot, cards) {
  return typeof slot === 'string' && slot.startsWith('custom:') ? (cards ?? []).find((c) => c.id === slot.slice(7)) ?? null : null;
}
