// The bricks of the house: what a person can switch off for the whole house
// (home.json `bricks.off`, written by PUT /api/bricks/{id}). A brick owns
// pages of the menu and takes their names (the menu's word, never another);
// switched off, they leave every screen. Its drivers keep
// running and Moli still reaches its devices: only the dashboard changes.
// Accueil, Pièces and Système are the house itself and switch off nowhere.
//
// A brick can be on and still show nothing: its pages appear with the first
// device they show (see `shown` in Maison.svelte). The settings say so.

/** Each brick: its id (the word saved), its icon, and the pages it owns. */
export const BRICKS = [
  { id: 'assistant', icon: 'sparkles', tabs: ['moli'] },
  { id: 'voix', icon: 'talk', tabs: ['parler'] },
  { id: 'salon', icon: 'remote', tabs: ['salon'] },
  { id: 'plan', icon: 'home-roof', tabs: ['plan'] },
  { id: 'carte', icon: 'map', tabs: ['carte'] },
  { id: 'calendrier', icon: 'calendar', tabs: ['calendrier'] },
  { id: 'famille', icon: 'famille', tabs: ['famille'] },
  { id: 'climat', icon: 'fire', tabs: ['chauffage', 'pac', 'airzone'] },
  { id: 'volets', icon: 'shutter', tabs: ['somfy'] },
  { id: 'securite', icon: 'shield', tabs: ['cameras', 'alarme'] },
  { id: 'energie', icon: 'bolt', tabs: ['energie'] },
  { id: 'dehors', icon: 'flower-outline', tabs: ['dehors'] },
  { id: 'impression', icon: 'printer3d', tabs: ['impression'] },
  { id: 'automatismes', icon: 'robot', tabs: ['automatismes'] },
  { id: 'serveurs', icon: 'server', tabs: ['infra', 'parc'] },
  { id: 'tableau', icon: 'tablet-dashboard', tabs: ['tableau'] },
  { id: 'cellier', icon: 'basket', tabs: ['cellier'] },
];

const OWNER = new Map(BRICKS.flatMap((b) => b.tabs.map((tab) => [tab, b.id])));

/** The brick a page belongs to (none: the page is the house's own). */
export const brickOf = (path) => OWNER.get(path) ?? null;

/** The bricks switched off, from the layout (anything unreadable: none). */
export function bricksOff(config) {
  const off = config?.bricks?.off;
  return new Set(Array.isArray(off) ? off.filter((id) => typeof id === 'string') : []);
}

/** Whether a brick is on (a brick the layout never named is on). */
export const brickOn = (id, config) => !bricksOff(config).has(id);

/** The menu's pages less those of a switched-off brick. */
export function withBricks(tabs, config) {
  const off = bricksOff(config);
  return tabs.filter((tab) => !off.has(brickOf(tab.path)));
}

/** For the settings: each brick, on or not, and whether a page of it shows now. */
export function bricksState(config, available) {
  const off = bricksOff(config);
  const shown = new Set((available ?? []).map((tab) => tab.path));
  return BRICKS.map((b) => ({ ...b, on: !off.has(b.id), present: b.tabs.some((tab) => shown.has(tab)) }));
}

/** Whether a page shows: something to show (`present`, from the menu) and its brick on.
 *  The home page's blocks that lead to a page follow it. */
export const pageShown = (path, present, config) => (present ?? []).includes(path) && !bricksOff(config).has(brickOf(path));
