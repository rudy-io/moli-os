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

/** The names `home` lists that the Accueil knows, each once, in its order;
 *  `null` without a list (the Accueil as it always was). */
export function homeList(home) {
  if (!Array.isArray(home)) return null;
  const seen = new Set();
  return home.filter((n) => typeof n === 'string' && HOME_CARDS.includes(n) && !seen.has(n) && seen.add(n));
}

/** The Accueil's slots, in order: a card's name, or `{ side: [...] }` for the
 *  column the energy, the charts and the routines share (placed where the
 *  first of them is listed). */
export function homeSlots(home) {
  const names = homeList(home) ?? DEFAULT;
  const side = names.filter((n) => SIDE.includes(n));
  const slots = [];
  for (const n of names) {
    if (!SIDE.includes(n)) slots.push(n);
    else if (n === side[0]) slots.push({ side });
  }
  return slots;
}
