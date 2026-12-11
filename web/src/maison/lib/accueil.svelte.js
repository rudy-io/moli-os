// The home page as each screen wants it: the order of its blocks, the ones
// left out, and the lights that get a big button. Kept on this device (a
// phone and the wall tablet do not want the same page); nothing chosen
// means the house's own order.
import { savePref } from './home.svelte.js';
import { homeList } from './home-cards.js';

const KEY = 'moli.accueil';

/** Every block of the home page, in the house's order. `wide` ones take the
 *  main column, `tiny` ones sit two abreast on a phone. A `first` one comes
 *  at the very top of a screen that never placed it. */
export const BLOCKS = [
  { id: 'warmth', wide: true, first: true },
  { id: 'weather' },
  { id: 'lights', wide: true },
  { id: 'scenes', wide: true },
  { id: 'mood', wide: true },
  { id: 'energy' },
  { id: 'charts' },
  { id: 'routines' },
  { id: 'climate', wide: true },
  { id: 'robot' },
  { id: 'doorbell' },
  { id: 'remote', tiny: true },
  { id: 'outside', tiny: true },
];

/** A block's place and size: one of [`BLOCKS`], or one of the house's own
 *  cards (`custom:<id>`, in the side column). */
const meta = (id) => BLOCKS.find((b) => b.id === id) ?? { id };

/** The house's blocks, in its order. Without home.json `home`: every block,
 *  the house's own cards first. With it: the ones it lists, in its order
 *  (its `lights` is the lights, the scenes and the ambiance; `outdoor` is
 *  the outside); the weather keeps its place, second. */
export function houseBlocks(home, cardIds = []) {
  const listed = homeList(home, cardIds);
  if (!listed) return [...cardIds.map((id) => `custom:${id}`), ...BLOCKS.map((b) => b.id)];
  const ids = listed.flatMap((n) => (n === 'lights' ? ['lights', 'scenes', 'mood'] : n === 'outdoor' ? ['outside'] : [n]));
  ids.splice(Math.min(1, ids.length), 0, 'weather');
  return ids;
}

function load() {
  try {
    const saved = JSON.parse(localStorage.getItem(KEY) ?? 'null');
    if (saved && typeof saved === 'object') {
      return {
        order: Array.isArray(saved.order) ? saved.order.filter((x) => typeof x === 'string') : [],
        hidden: Array.isArray(saved.hidden) ? saved.hidden.filter((x) => typeof x === 'string') : [],
        lights: Array.isArray(saved.lights) ? saved.lights.filter((x) => typeof x === 'string') : null,
      };
    }
  } catch {
    /* unreadable: the house's order */
  }
  return { order: [], hidden: [], lights: null };
}

export const accueil = $state(load());

function save() {
  savePref(KEY, JSON.stringify({ order: accueil.order, hidden: accueil.hidden, lights: accueil.lights }));
}

/** The blocks in this screen's order (the ones it never placed come last,
 *  in the house's order), with the hidden ones or without. */
export function ordered(available, { all = false } = {}) {
  const known = available.map(meta);
  const rank = (b) => {
    const i = accueil.order.indexOf(b.id);
    if (i < 0 && b.first) return -1;
    return i < 0 ? accueil.order.length + available.indexOf(b.id) : i;
  };
  return [...known].sort((a, b) => rank(a) - rank(b)).filter((b) => all || !accueil.hidden.includes(b.id));
}

/** Moves a block one place up (-1) or down (+1) among the shown ones. */
export function move(id, delta, available) {
  const ids = ordered(available, { all: true }).map((b) => b.id);
  const shown = ids.filter((x) => !accueil.hidden.includes(x));
  const at = shown.indexOf(id);
  const to = at + delta;
  if (at < 0 || to < 0 || to >= shown.length) return;
  const i = ids.indexOf(id);
  const j = ids.indexOf(shown[to]);
  [ids[i], ids[j]] = [ids[j], ids[i]];
  accueil.order = ids;
  save();
}

export function setHidden(id, hide) {
  accueil.hidden = hide ? [...new Set([...accueil.hidden, id])] : accueil.hidden.filter((x) => x !== id);
  save();
}

/** Adds or removes a light's big button (`current`: the ids shown now). */
export function toggleLight(id, current) {
  accueil.lights = current.includes(id) ? current.filter((x) => x !== id) : [...current, id];
  save();
}

/** Back to the house's page. */
export function reset() {
  accueil.order = [];
  accueil.hidden = [];
  accueil.lights = null;
  save();
}

export const customised = () => accueil.order.length > 0 || accueil.hidden.length > 0 || accueil.lights !== null;
