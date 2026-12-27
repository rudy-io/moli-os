// The family's chores, rewards, routines, meals, countdowns and own events
// (server: moli-api family, `/api/famille`), shared by the « Famille » page
// and the calendar.
import { t } from '../../lib/i18n.svelte.js';

export const famille = $state({ loaded: false, book: null, error: '', holidays: [], zone: '' });

const headers = { 'content-type': 'application/json', 'x-moli-origin': 'ui' };

async function call(method, path, body) {
  const res = await fetch(path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(json.error ?? t('famille.erreur', { status: res.status }));
  return json;
}

/** Every change answers with the whole book. */
async function change(method, path, body) {
  famille.book = await call(method, path, body);
  famille.error = '';
  return famille.book;
}

export async function loadFamille() {
  try {
    famille.book = await call('GET', '/api/famille');
    famille.error = '';
  } catch (e) {
    famille.error = e.message;
  } finally {
    famille.loaded = true;
  }
}

/** `kind`: taches, recompenses, routines, comptes (the whole list). */
export const saveList = (kind, list) => change('PUT', `/api/famille/listes/${kind}`, list);
export const tickChore = (id, day) => change('POST', `/api/famille/taches/${encodeURIComponent(id)}/fait`, { day });
export const tickStep = (id, step, day) => change('POST', `/api/famille/routines/${encodeURIComponent(id)}/etapes/${step}`, { day });
export const takeReward = (id, person) => change('POST', `/api/famille/recompenses/${encodeURIComponent(id)}/prendre`, { person });
export const saveMeal = (day, meal) => change('PUT', `/api/famille/repas/${day}`, meal);
export const addEvent = (event) => change('POST', '/api/famille/evenements', event);
export const saveEvent = (id, event) => change('PUT', `/api/famille/evenements/${encodeURIComponent(id)}`, event);
export const dropEvent = (id) => change('DELETE', `/api/famille/evenements/${encodeURIComponent(id)}`);

/** An agent's event (`propose_calendar_event`): a person adds or refuses it. */
export const addProposal = (id) => change('POST', `/api/famille/propositions/${encodeURIComponent(id)}/ajouter`);
export const refuseProposal = (id) => change('DELETE', `/api/famille/propositions/${encodeURIComponent(id)}`);

/** Adds a line to the pantry's shopping list. */
export const addToShopping = (text) => call('POST', '/api/cellier/items', { text });

/** A photo as base64 JPEG, made smaller first (a document stays readable
 *  at 1600 px). */
async function jpeg(file, size = 1600) {
  const image = await createImageBitmap(file);
  const scale = Math.min(1, size / Math.max(image.width, image.height));
  const canvas = document.createElement('canvas');
  canvas.width = Math.round(image.width * scale);
  canvas.height = Math.round(image.height * scale);
  canvas.getContext('2d').drawImage(image, 0, 0, canvas.width, canvas.height);
  image.close?.();
  const url = canvas.toDataURL('image/jpeg', 0.85);
  return url.slice(url.indexOf(',') + 1);
}

/** The events a photographed document announces (nothing kept yet). */
export async function readDocument(files, people) {
  const photos = await Promise.all([...files].slice(0, 3).map((f) => jpeg(f)));
  const read = await call('POST', '/api/famille/lire', { photos, people });
  return read.events ?? [];
}

/** The school holidays of the family's zone (read again by the server once
 *  a day): `[{name, from, until}]`. */
export async function loadHolidays() {
  try {
    const read = await call('GET', '/api/famille/vacances');
    famille.holidays = read.holidays ?? [];
    famille.zone = read.zone ?? '';
  } catch {
    // Without them, a school's schedule shows in the holidays too.
  }
}

/** The school holidays' zone: `A`, `B`, `C`, or '' for none. */
export async function saveZone(zone) {
  await change('PUT', '/api/famille/zone', { zone });
  await loadHolidays();
}
