// The household's people, their phones and zones (server: moli-api people
// and whereabouts). Each person's whereabouts are devices `personnes:<id>`,
// live through the hub like any other device.
import { hub, refreshSession } from '../../lib/hub.svelte.js';
import { t } from '../../lib/i18n.svelte.js';
import { famille } from './famille.svelte.js';

export const people = $state({
  loaded: false,
  me: null,
  owner: false,
  list: [],
  zones: [],
  phones: [],
  error: '',
});

const headers = { 'content-type': 'application/json', 'x-moli-origin': 'ui' };

async function call(method, path, body) {
  const res = await fetch(path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(json.error ?? t('personnes.erreur', { status: res.status }));
  return json;
}

export async function loadPeople() {
  try {
    const [book, phones] = await Promise.all([call('GET', '/api/people'), call('GET', '/api/mobile/phones').catch(() => ({ phones: [] }))]);
    people.me = book.me;
    people.owner = book.owner;
    people.list = book.people;
    people.zones = book.zones;
    people.phones = phones.phones ?? [];
    people.error = '';
  } catch (e) {
    people.error = e.message;
  } finally {
    people.loaded = true;
  }
}

export async function savePerson(id, draft) {
  const saved = id ? await call('PUT', `/api/people/${encodeURIComponent(id)}`, draft) : await call('POST', '/api/people', draft);
  await loadPeople();
  return saved;
}

export async function removePerson(id) {
  await call('DELETE', `/api/people/${encodeURIComponent(id)}`);
  await loadPeople();
}

/** A person's photo (an address that changes with it), or null. */
export const photoUrl = (p) => (p?.photo ? `/api/people/${encodeURIComponent(p.id)}/photo?v=${p.photo}` : null);

/** A name as people write it: no case, no accents, no extra spaces. */
const plain = (name) => String(name ?? '').normalize('NFD').replace(/[\u0300-\u036f]/g, '').trim().toLowerCase();

/** A name as the family's photos keep it (`alex`, `jean-pierre`). */
export const photoKey = (name) =>
  plain(name)
    .replace(/[^a-z0-9]+/g, '-')
    .replace(/^-+|-+$/g, '')
    .slice(0, 40);

/** The account of the person of that name, if they have one. */
const accountOf = (name) => people.list.find((p) => plain(p.name) === plain(name));

/** The photo of the person of that name (a calendar names its person): their
 *  account's, else the one the family gave them (a child has no account). */
export function photoByName(name) {
  const own = photoUrl(accountOf(name));
  if (own) return own;
  const key = photoKey(name);
  const at = famille.book?.photos?.[key];
  return at ? `/api/famille/photos/${key}?v=${at}` : null;
}

/** Whether the person of that name has a photo. */
export const hasPhoto = (name) => !!photoByName(name);

/** Gives a photo to the person of that name: to their account if they have
 *  one, else to the family's. */
export async function setPhotoByName(name, file) {
  const account = accountOf(name);
  if (account) return setPhoto(account.id, file);
  const body = await square(file).catch(() => {
    throw new Error(t('personnes.photo.illisible'));
  });
  const res = await fetch(`/api/famille/photos/${photoKey(name)}`, { method: 'PUT', headers: { 'content-type': 'image/jpeg', 'x-moli-origin': 'ui' }, body });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(json.error ?? t('personnes.erreur', { status: res.status }));
  famille.book = json;
}

export async function removePhotoByName(name) {
  const account = accountOf(name);
  if (account?.photo) return removePhoto(account.id);
  const res = await fetch(`/api/famille/photos/${photoKey(name)}`, { method: 'DELETE', headers: { 'x-moli-origin': 'ui' } });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(json.error ?? t('personnes.erreur', { status: res.status }));
  famille.book = json;
}

/** A picture made a small square (its middle), as a JPEG: a phone photo of
 *  several megabytes becomes about 50 kB. */
async function square(file, size = 512) {
  const image = await createImageBitmap(file);
  const side = Math.min(image.width, image.height);
  const canvas = document.createElement('canvas');
  canvas.width = canvas.height = Math.min(size, side);
  canvas.getContext('2d').drawImage(image, (image.width - side) / 2, (image.height - side) / 2, side, side, 0, 0, canvas.width, canvas.height);
  image.close?.();
  return new Promise((resolve, reject) => canvas.toBlob((b) => (b ? resolve(b) : reject(new Error(t('personnes.photo.illisible')))), 'image/jpeg', 0.86));
}

export async function setPhoto(id, file) {
  const body = await square(file).catch(() => {
    throw new Error(t('personnes.photo.illisible'));
  });
  const res = await fetch(`/api/people/${encodeURIComponent(id)}/photo`, { method: 'PUT', headers: { 'content-type': 'image/jpeg', 'x-moli-origin': 'ui' }, body });
  const json = await res.json().catch(() => ({}));
  if (!res.ok) throw new Error(json.error ?? t('personnes.erreur', { status: res.status }));
  await loadPeople();
}

export async function removePhoto(id) {
  const res = await fetch(`/api/people/${encodeURIComponent(id)}/photo`, { method: 'DELETE', headers: { 'x-moli-origin': 'ui' } });
  if (!res.ok) throw new Error(t('personnes.erreur', { status: res.status }));
  await loadPeople();
}

/** `{code, expires}`: shown once, to give to the person. */
export const invite = (id) => call('POST', `/api/people/${encodeURIComponent(id)}/invite`);

export async function setPassword(id, password) {
  await call('PUT', `/api/people/${encodeURIComponent(id)}/password`, { password });
}

export async function saveZones(zones) {
  people.zones = await call('PUT', '/api/zones', zones);
}

export async function assignPhone(phone, person) {
  await call('PUT', `/api/mobile/phones/${encodeURIComponent(phone)}`, { person: person || null });
  await loadPeople();
}

/** Signs in with a password (from anywhere). */
export async function signIn(login, password) {
  await call('POST', '/api/session', { login, password });
  await refreshSession();
}

/** An invitation: the person chooses a password and is signed in. */
export async function redeem(code, password) {
  await call('POST', '/api/invitation', { code, password });
  await refreshSession();
}

export async function signOut() {
  await fetch('/api/session', { method: 'DELETE', headers });
  location.reload();
}

/** Where a person is now (their device `personnes:<id>`). */
export function whereabouts(id) {
  const state = hub.devices[`personnes:${id}`]?.state ?? {};
  const v = (k) => state[k]?.value ?? null;
  return {
    home: v('home'),
    zone: v('zone'),
    latitude: v('latitude'),
    longitude: v('longitude'),
    accuracy: v('accuracy'),
    battery: v('battery'),
    since: v('since'),
    // When the phone gave this position: it may be old (a phone silent).
    located: v('located'),
  };
}

/** A colour for a person: theirs, else one from their id. */
export function colorOf(person) {
  if (person?.color) return person.color;
  const palette = ['#E8B931', '#4F8DF7', '#E5677B', '#3DBE8B', '#A57CF0', '#F08A3E', '#2FB5C7'];
  let h = 0;
  for (const c of person?.id ?? '') h = (h * 31 + c.charCodeAt(0)) >>> 0;
  return palette[h % palette.length];
}

export const ROLES = ['owner', 'member', 'guest'];
