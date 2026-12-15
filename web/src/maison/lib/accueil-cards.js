// The Accueil's cards, each declared once (#463): its block id, the name
// home.json `home` gives it, its place on the page, what it needs to be
// shown, and (for a card drawn by its own component) that component. The
// Accueil, its list of names (home-cards.js) and its blocks
// (accueil.svelte.js) all read this registry; a card is added here, not in
// three places. Pure, tested in accueil-cards.test.js.
//
// A card:
//   id         its block on the page (`lights`, `weather`…), unique
//   home       the name `home` lists it under; several blocks may share one
//              (`lights` shows the lights, the scenes and the ambiance);
//              none = always on the page (the weather, second)
//   wide       takes the main column on a wide screen
//   tiny       sits two abreast on a phone
//   first      comes at the very top of a screen that never placed it
//   shown(c)   whether this house has something to show; `c` is what the
//              Accueil reads (see `cardShown`); absent = always
//   component  draws the card; absent = drawn by the Accueil itself

/** @typedef {{ id: string, home?: string, wide?: boolean, tiny?: boolean, first?: boolean, shown?: (c: object) => boolean, component?: unknown }} AccueilCard */

/** @type {AccueilCard[]} */
const cards = [];

/** Declares a card. A second card with the same `id` is refused. */
export function registerCard(card) {
  if (!card || typeof card.id !== 'string' || !/^[a-z][a-z0-9-]*$/.test(card.id)) {
    throw new Error(`accueil: a card needs a plain id (${card?.id})`);
  }
  if (cards.some((c) => c.id === card.id)) throw new Error(`accueil: card ${card.id} declared twice`);
  cards.push(Object.freeze({ ...card }));
}

// The core's cards, in the house's order.
const page = (name) => (c) => c.pageOn(name);
registerCard({ id: 'warmth', home: 'warmth', wide: true, first: true, shown: (c) => !!c.cfg.favorites?.warmth });
registerCard({ id: 'weather', shown: (c) => !!c.out.weather });
registerCard({ id: 'lights', home: 'lights', wide: true });
registerCard({ id: 'scenes', home: 'lights', wide: true });
registerCard({ id: 'mood', home: 'lights', wide: true, shown: (c) => !!c.mood });
registerCard({ id: 'energy', home: 'energy', shown: page('energie') });
registerCard({ id: 'charts', home: 'charts', shown: (c) => (c.cfg.charts ?? []).length > 0 });
registerCard({ id: 'routines', home: 'routines' });
registerCard({ id: 'climate', home: 'climate', wide: true, shown: (c) => (c.cfg.favorites?.climate ?? []).length > 0 });
registerCard({ id: 'robot', home: 'robot', shown: (c) => c.robots.length > 0 });
registerCard({ id: 'doorbell', home: 'doorbell', shown: (c) => !!c.bell });
registerCard({ id: 'remote', home: 'remote', tiny: true, shown: page('salon') });
registerCard({ id: 'outside', home: 'outdoor', tiny: true, shown: page('dehors') });

/** Every card, in the house's order. */
export const accueilCards = () => cards;

/** One card, by its block id; `null` if none. */
export const accueilCard = (id) => cards.find((c) => c.id === id) ?? null;

/** The names `home` may list, each once, in the house's order. */
export const homeNames = () => [...new Set(cards.map((c) => c.home).filter(Boolean))];

/** The blocks a name of `home` stands for, in the house's order. */
export const blocksOf = (name) => cards.filter((c) => c.home === name).map((c) => c.id);

/** Whether a block has something to show in this house. `c` is what the
 *  Accueil reads: `cfg` (home.json), `out` (the outside), `mood`, `robots`,
 *  `bell`, `pageOn(name)` (a page switched on). A block the registry does
 *  not know (a house's own card) is the caller's to judge. */
export function cardShown(id, c) {
  const card = accueilCard(id);
  return !card?.shown || card.shown(c);
}
