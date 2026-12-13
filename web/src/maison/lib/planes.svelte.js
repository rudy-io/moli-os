// The planes over the weather map: shown unless this screen turned them off
// (remembered here), asked every minute while a map is on the page and the
// page is looked at, never otherwise (the hub keeps them 3 min: adsb.lol's
// quota without a key).
import { savePref } from './home.svelte.js';

const KEY = 'moli.avions';
const EVERY = 60_000;

function wanted() {
  try {
    return localStorage.getItem(KEY) !== '0';
  } catch {
    return true;
  }
}

export const planes = $state({
  /** this screen wants to see them */
  on: wanted(),
  /** @type {any[]} the planes over the map, as the hub gives them */
  list: [],
  /** the feed did not answer */
  failed: false,
});

export function showPlanes(on) {
  planes.on = on;
  savePref(KEY, on ? '1' : '0');
  if (on) refresh();
  else planes.list = [];
}

async function refresh() {
  if (!planes.on || document.hidden) return;
  try {
    const res = await fetch('/api/weather/planes');
    if (!res.ok) throw new Error(String(res.status));
    planes.list = (await res.json()).planes ?? [];
    planes.failed = false;
  } catch {
    planes.failed = true;
  }
}

let watchers = 0;
let timer = null;

/** Keeps the planes fresh while someone shows a map; returns the stop. */
export function watchPlanes() {
  if (watchers++ === 0) {
    refresh();
    timer = setInterval(refresh, EVERY);
    document.addEventListener('visibilitychange', refresh);
  }
  return () => {
    if (--watchers === 0) {
      clearInterval(timer);
      document.removeEventListener('visibilitychange', refresh);
    }
  };
}

const routes = new Map();

/** Where a flight comes from and goes to (null when nobody knows). */
export function routeOf(call) {
  if (!call) return Promise.resolve(null);
  if (!routes.has(call)) {
    routes.set(
      call,
      fetch(`/api/weather/planes/${encodeURIComponent(call)}/route`)
        .then((r) => (r.ok ? r.json() : null))
        .catch(() => {
          routes.delete(call);
          return null;
        }),
    );
  }
  return routes.get(call);
}
