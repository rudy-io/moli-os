import { receiveAppearance, receiveGesture, resetGesture } from '../maison/lib/mascot/store.svelte.js';
import { setAssistant, setLanguage, t } from './i18n.svelte.js';
import { applyDriverStatus, applyDriverRegistration, applyDriverUnregistration } from './driver-status.js';
import { cellier, reloadCellier } from '../maison/lib/cellier.svelte.js';

// Live model of the hub, fed by /api/events (SSE) and /api/health.

export const hub = $state({
  connected: false,
  /** Invalidates persisted integration lists after lifecycle changes or a snapshot. */
  driverRevision: 0,
  /** Invalidates the layout after edits and reconnects, without another poller. */
  layoutRevision: 0,
  /** @type {Record<string, any>} device id → DeviceView */
  devices: {},
  /** @type {any[]} */
  drivers: [],
  /** @type {any[]} most recent first */
  journal: [],
  /** @type {any} */
  stats: null,
  /** point id → timestamp of last change seen live (for the flash) */
  changed: {},
  /** point id → pending value awaiting device confirmation */
  pending: {},
  /** @type {{ id: number, text: string }[]} */
  toasts: [],
  /** @type {any[]} orders held by the guard, waiting for a human */
  approvals: [],
  /** @type {any} protected rooms and quiet hours */
  guard: null,
  /** point whose history is open, or null */
  chart: null,
  /** comparison with Home Assistant open */
  bench: false,
  /** Home Assistant's memory, as last measured on the host */
  haMemory: null,
  /** messages for the people at home (automations), newest first */
  notices: [],
  /** human session (PIN) — what lets this dashboard release guarded orders */
  session: { human: false, pin_configured: false, locked: false, setup: false },
});

const JOURNAL_MAX = 60;

function applySnapshot(snapshot) {
  hub.driverRevision += 1;
  hub.layoutRevision += 1;
  const devices = {};
  for (const d of snapshot.devices) devices[d.id] = d;
  hub.devices = devices;
  hub.drivers = snapshot.drivers;
  hub.approvals = snapshot.approvals ?? [];
  hub.guard = snapshot.guard ?? null;
}

function splitPoint(point) {
  const i = point.indexOf('/');
  return [point.slice(0, i), point.slice(i + 1)];
}

/** The pantry's coming re-read (see `pantry_changed`). */
let pantryTimer = null;

function applyEvent(e) {
  switch (e.type) {
    case 'device_upserted': {
      const prev = hub.devices[e.device.id];
      hub.devices[e.device.id] = {
        ...e.device,
        label: prev?.label ?? {},
        online: prev?.online ?? null,
        state: prev?.state ?? {},
      };
      break;
    }
    case 'device_restored': {
      const previous = hub.devices[e.device.id];
      // A retained sample is historical context, not a new reading or command acknowledgement.
      hub.devices[e.device.id] = {...e.device,label:e.label ?? previous?.label ?? {},online:false,state:e.states};
      break;
    }
    case 'device_removed':
      delete hub.devices[e.device];
      break;
    case 'state': {
      const [id, key] = splitPoint(e.point);
      const device = hub.devices[id];
      if (!device) break;
      device.state[key] = { value: e.value, ts: e.ts };
      hub.changed[e.point] = e.ts;
      // Only the requested value confirms a command; anything else may be
      // an older report still in flight. The timeout in command() is the net.
      if (e.point in hub.pending && hub.pending[e.point] === e.value) delete hub.pending[e.point];
      break;
    }
    case 'seen': {
      // The same value, read again (#230): only its age moves. Not a change:
      // nothing flashes, no command is confirmed.
      const [id, key] = splitPoint(e.point);
      const sample = hub.devices[id]?.state?.[key];
      if (sample && e.ts > (sample.ts ?? 0)) sample.ts = e.ts;
      break;
    }
    case 'availability':
      if (hub.devices[e.device]) hub.devices[e.device].online = e.online;
      break;
    case 'label_changed': {
      const d = hub.devices[e.device];
      if (!d) break;
      const moved = (d.label?.room ?? null) !== (e.label?.room ?? null);
      d.label = e.label;
      // A new room may be outside: `/api/home` says which (#217).
      if (moved) hub.layoutRevision += 1;
      break;
    }
    case 'driver_registered':
      applyDriverRegistration(hub.drivers, e);
      hub.driverRevision += 1;
      break;
    case 'driver_unregistered':
      applyDriverUnregistration(hub.drivers, e);
      hub.driverRevision += 1;
      break;
    case 'layout_changed':
      hub.layoutRevision += 1;
      break;
    case 'driver_status': {
      applyDriverStatus(hub.drivers, e);
      break;
    }
    case 'mascot_appearance':
      receiveAppearance(e);
      break;
    case 'mascot_action':
      receiveGesture(e);
      break;
    case 'journal':
      mergeJournal([e.entry]);
      break;
    case 'approval_requested':
      hub.approvals = [...hub.approvals.filter((a) => a.id !== e.request.id), e.request];
      break;
    case 'approval_resolved':
      hub.approvals = hub.approvals.filter((a) => a.id !== e.id);
      break;
    case 'pantry_changed':
      // A burst of writes (an agent recording prices) is one read; a
      // dashboard that never opened the pantry does not read it at all.
      if (!cellier.loaded) break;
      clearTimeout(pantryTimer);
      pantryTimer = setTimeout(reloadCellier, 300);
      break;
    case 'notice': {
      const id = `${e.notice.ts}-${Math.random()}`;
      hub.notices = [{ ...e.notice, id }, ...hub.notices].slice(0, 4);
      setTimeout(() => (hub.notices = hub.notices.filter((n) => n.id !== id)), 15000);
      break;
    }
  }
}

/** Merge by id, newest first: SSE entries and fetched pages never clobber each other. */
function mergeJournal(entries) {
  const byId = new Map(hub.journal.map((e) => [e.id, e]));
  for (const e of entries) byId.set(e.id, e);
  hub.journal = [...byId.values()].sort((a, b) => b.id - a.id).slice(0, JOURNAL_MAX);
}

function loadJournal() {
  fetch('/api/journal?limit=' + JOURNAL_MAX)
    .then((r) => r.json())
    .then(mergeJournal)
    .catch(() => {});
}

let linked = false;

/** The hub sends a `ping` on connect, then after 15 s without anything else:
 *  this long without anything, the link is dead even if the browser still
 *  holds it open. */
const SILENCE = 45 * 1000;
/** Back on screen after this long without anything: reopen without waiting. */
const WAKE_SILENCE = 20 * 1000;
/** Every hub opens with a snapshot: a link that has said nothing after this
 *  long never started, whether or not the hub pings. */
const FIRST_WORD = 20 * 1000;
/** This many links in a row that never spoke, on a hub that answers
 *  otherwise: the page itself is stuck, it is loaded again. */
const MUTE_LINKS = 3;
/** Never two such reloads closer than this. */
const RELOAD_EVERY = 10 * 60 * 1000;

/** Something the person would lose in a reload: an edit not saved yet (the
 *  plan, an automation, pages being sent) or words left in a field. */
function unsaved() {
  if (document.querySelector?.('[data-unsaved]')) return true;
  return [...(document.querySelectorAll?.('textarea, input[type="text"], input[type="search"], input:not([type])') ?? [])].some((e) => e.value.trim());
}

/** Opens the live link (once: both faces of the dashboard share it).
 *  A wall tablet waking from sleep keeps a connection that no longer
 *  receives anything, with no error: the page would show a frozen house and
 *  every order would be decided on it (2026-11-23, the charging station).
 *  So the link is watched, and reopened when it falls silent.
 *  The same tablet was then found with no link at all and nothing asking
 *  for one (2026-11-25): a link is also reopened when it never says its
 *  first word, and the page reloaded when none of them does. */
export function connect() {
  if (linked) return;
  linked = true;
  document.addEventListener('visibilitychange', () => {
    if (document.hidden) resetGesture();
  });
  let source = null;
  let heard = Date.now();
  // Only a hub that pings can be judged by its silence.
  let pings = false;
  let retry = null;
  // Whether the current link has said anything, and how many before it
  // in a row never did.
  let spoke = false;
  let mute = 0;
  // Whether the hub answered the last plain request.
  let reachable = false;

  const open = () => {
    clearTimeout(retry);
    if (source && !spoke) mute += 1;
    spoke = false;
    source?.close?.();
    heard = Date.now();
    const s = new EventSource('/api/events');
    source = s;
    const live = () => {
      if (source !== s) return;
      heard = Date.now();
      spoke = true;
      mute = 0;
    };
    // Every snapshot (first connection, reconnection, catch-up after lag)
    // may follow a gap: reload the journal too.
    s.addEventListener('snapshot', (m) => {
      live();
      resetGesture();
      hub.connected = true;
      applySnapshot(JSON.parse(m.data));
      loadJournal();
    });
    s.addEventListener('event', (m) => {
      live();
      applyEvent(JSON.parse(m.data));
    });
    s.addEventListener('ping', () => {
      live();
      pings = true;
    });
    s.onerror = () => {
      if (source !== s) return;
      resetGesture();
      hub.connected = false;
      // EventSource reconnects on its own, except after an answer it does
      // not take (a 502 from the proxy, a 503): then it gives up for good.
      if (s.readyState === 2) retry = setTimeout(open, 5000);
    };
  };
  const reopenIfQuiet = (limit) => {
    if (Date.now() - heard < limit) return;
    hub.connected = false;
    open();
  };
  open();
  const reloadIfStuck = () => {
    if (mute < MUTE_LINKS || !reachable || unsaved()) return;
    try {
      const last = Number(sessionStorage.getItem('moli-link-reload')) || 0;
      if (Date.now() - last < RELOAD_EVERY) return;
      sessionStorage.setItem('moli-link-reload', String(Date.now()));
    } catch {
      return; // nothing to remember the last reload by: no loop risked
    }
    globalThis.location?.reload();
  };
  setInterval(() => {
    if (!spoke) reopenIfQuiet(FIRST_WORD);
    else if (pings) reopenIfQuiet(SILENCE);
    reloadIfStuck();
  }, 5000);
  document.addEventListener?.('visibilitychange', () => {
    if (document.visibilityState === 'visible' && pings) reopenIfQuiet(WAKE_SILENCE);
  });
  globalThis.addEventListener?.('online', () => reopenIfQuiet(0));

  const refresh = async () => {
    try {
      const res = await fetch('/api/health');
      reachable = res.ok;
      if (res.ok) {
        const health = await res.json();
        hub.stats = health.stats;
        hub.guard = health.guard; // quiet hours start and end on their own
      }
    } catch {
      reachable = false;
    }
  };
  refresh();
  setInterval(refresh, 5000);
  refreshSession();

  const refreshBench = () =>
    fetch('/api/bench')
      .then((r) => (r.ok ? r.json() : null))
      .then((b) => (hub.haMemory = b?.ha?.memory_bytes ?? null))
      .catch(() => {});
  refreshBench();
  setInterval(refreshBench, 5 * 60 * 1000);
  watchBuild();
}

// ---- new build ---------------------------------------------------------------------

/** The bundle this page runs (absent under the dev server). */
const BUILD = document.querySelector('script[type="module"][src*="/assets/index-"]')?.getAttribute('src') ?? null;
/** No touch for this long: nobody is using the screen, it can reload. */
const IDLE_RELOAD = 3 * 60 * 1000;

/** A dashboard left open (a wall tablet, a forgotten tab) keeps the code it
 *  loaded, bugs included: when a new build is served, it reloads at the first
 *  quiet moment (hidden, or untouched for a while and nothing being typed). */
function watchBuild() {
  if (!BUILD) return;
  let stale = false;
  let touched = Date.now();
  for (const ev of ['pointerdown', 'keydown', 'wheel', 'touchstart']) {
    addEventListener(ev, () => (touched = Date.now()), { passive: true, capture: true });
  }
  const typing = () => document.activeElement?.matches?.('input, textarea, select, [contenteditable]') ?? false;
  const reloadIfQuiet = () => {
    // An edit not saved yet (the plan, an automation, pages being sent) or
    // a draft waits: hidden or not, nobody loses what they were doing.
    if (!stale || unsaved()) return;
    if (document.visibilityState === 'hidden' || (Date.now() - touched > IDLE_RELOAD && !typing())) location.reload();
  };
  const check = async () => {
    try {
      const res = await fetch('/', { cache: 'no-store' });
      if (!res.ok) return;
      const served = (await res.text()).match(/src="(\/assets\/index-[^"]+\.js)"/)?.[1];
      if (served && served !== BUILD) stale = true;
    } catch {
      /* next round */
    }
    reloadIfQuiet();
  };
  setInterval(check, 5 * 60 * 1000);
  setInterval(reloadIfQuiet, 30 * 1000);
  document.addEventListener('visibilitychange', reloadIfQuiet);
}

function toast(text) {
  const id = Date.now() + Math.random();
  hub.toasts.push({ id, text });
  setTimeout(() => (hub.toasts = hub.toasts.filter((x) => x.id !== id)), 5000);
}

const headers = { 'content-type': 'application/json', 'x-moli-origin': 'ui' };

export async function command(point, value) {
  hub.pending[point] = value;
  try {
    const res = await fetch('/api/command', {
      method: 'POST',
      headers,
      body: JSON.stringify({ point, value }),
    });
    if (!res.ok) throw new Error((await res.json()).error ?? res.statusText);
    if (res.status === 202) {
      // Held by the guard: this dashboard is not (yet) recognized as human.
      delete hub.pending[point];
      const { reason } = await res.json();
      toast(t('systeme.hub.retenu', { reason }));
      return;
    }
    // Confirmation arrives as a state event; give up waiting after a while.
    setTimeout(() => {
      if (hub.pending[point] === value) delete hub.pending[point];
    }, 8000);
  } catch (err) {
    delete hub.pending[point];
    toast(t('systeme.hub.commande_refusee', { message: err.message }));
  }
}

/** A human approves or denies an order the guard held (naming the point
 *  shown on the card, so a decision never lands on another request).
 *  `quiet`: a refusal is returned as its message instead of a notice (a
 *  wrong code is said beside the field). */
export async function decide(request, approve, pin, { quiet = false } = {}) {
  try {
    const res = await fetch(`/api/approvals/${request.id}`, {
      method: 'POST',
      headers,
      // The code typed for it: some orders want it each time (disarming).
      body: JSON.stringify(pin ? { approve, point: request.point, pin } : { approve, point: request.point }),
    });
    // Gone: already decided or expired — the card can go.
    if (res.ok || res.status === 410) {
      hub.approvals = hub.approvals.filter((a) => a.id !== request.id);
    }
    if (!res.ok) throw new Error((await res.json().catch(() => ({}))).error ?? res.statusText);
    return true;
  } catch (err) {
    if (quiet) return err.message || 'error';
    toast(t('systeme.hub.decision_non_appliquee', { message: err.message }));
    return false;
  }
}

export async function refreshSession() {
  try {
    const res = await fetch('/api/session');
    if (res.ok) {
      hub.session = await res.json();
      // The house speaks one language: the dashboard follows it.
      await setLanguage(hub.session.language);
      setAssistant(hub.session.assistant);
    }
  } catch {
    /* keep the last known state */
  }
}

/** Opens a human session with the PIN. Returns an error message or null. */
export async function login(pin) {
  try {
    const res = await fetch('/api/session', { method: 'POST', headers, body: JSON.stringify({ pin }) });
    await refreshSession();
    return res.ok ? null : ((await res.json()).error ?? res.statusText);
  } catch (err) {
    return err.message;
  }
}

export async function logout() {
  await fetch('/api/session', { method: 'DELETE', headers }).catch(() => {});
  await refreshSession();
}

/** A point's own name (a power strip's outlet); `''` forgets it. True once saved. */
export async function setPointLabel(id, key, name) {
  try {
    const res = await fetch(`/api/labels/${encodeURIComponent(id)}/points/${encodeURIComponent(key)}`, {
      method: 'PUT',
      headers,
      body: JSON.stringify({ name }),
    });
    if (!res.ok) throw new Error((await res.json()).error ?? res.statusText);
    const d = hub.devices[id];
    if (d) d.label = await res.json();
    return true;
  } catch (err) {
    toast(t('systeme.hub.etiquette_non_enregistree', { message: err.message }));
    return false;
  }
}

export async function setLabel(id, label) {
  try {
    const res = await fetch(`/api/labels/${encodeURIComponent(id)}`, {
      method: 'PUT',
      headers,
      body: JSON.stringify(label),
    });
    if (!res.ok) throw new Error((await res.json()).error ?? res.statusText);
  } catch (err) {
    toast(t('systeme.hub.etiquette_non_enregistree', { message: err.message }));
  }
}
