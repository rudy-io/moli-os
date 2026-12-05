// Adding a Matter device without a restart and without a terminal.
//
// The code the person types goes to the running Matter driver, in memory
// (POST /api/integrations/matter/pairings). A device already on the network
// (shared from another app) pairs by itself. A new Thread device speaks only
// Bluetooth until it is given the house's Thread network: this screen then
// relays its Bluetooth link, and only moves bytes. Moli says what to write and
// when to listen; this page answers what the device did. The protocol, the
// keys and the Thread network stay in Moli.
//
// Bluetooth comes from the Moli app (`window.MoliNative.ble`, see
// mobile/modules/moli-ble) or from the browser (Web Bluetooth: Chrome or Edge,
// on HTTPS or localhost).

const BASE = '/api/integrations/matter/pairings';
const HEADERS = { 'content-type': 'application/json', 'x-moli-origin': 'ui' };
const NATIVE_EVENT = 'moli-native-ble';

/** The Matter BLE service and its two characteristics (C1 write, C2 indicate). */
export const SERVICE = 0xfff6;
export const C1 = '18ee2ef5-263d-4559-959f-4f9c429f9d11';
export const C2 = '18ee2ef5-263d-4559-959f-4f9c429f9d12';

const ERRORS = new Set([
  'invalid_code', 'busy', 'no_thread_network', 'invalid_dataset', 'unavailable', 'no_matter', 'invalid_via',
  'code_refused', 'device_not_certified', 'bluetooth_lost', 'network_join', 'not_found', 'timeout',
  'wrong_device', 'no_device', 'failed', 'no_bluetooth', 'no_pairing',
]);

export function toBase64(bytes) {
  let text = '';
  for (const b of bytes) text += String.fromCharCode(b);
  return btoa(text);
}

export function fromBase64(text) {
  return Uint8Array.from(atob(text), (c) => c.charCodeAt(0));
}

/** A Matter code as people type or scan it: `MT:…` (QR) or 11/21 digits. */
export function codeOf(input) {
  const text = String(input ?? '').trim();
  if (/^MT:[0-9A-Z.\-]{19,}$/.test(text)) return text;
  const digits = text.replace(/[\s-]/g, '');
  return /^(?:\d{11}|\d{21})$/.test(digits) ? digits : null;
}

/** A Thread dataset as `ot-ctl dataset active -x` prints it, or null. */
export function datasetOf(input) {
  const text = String(input ?? '').trim().replace(/^"|"$/g, '');
  return /^(?:[0-9a-fA-F]{2}){4,254}$/.test(text) ? text.toLowerCase() : null;
}

/** Where Bluetooth can come from on this screen: `app`, `browser` or null. */
export function bluetoothHere(win = globalThis.window, nav = globalThis.navigator) {
  if (win?.MoliNative?.ble === true && typeof win.MoliNative.bleSend === 'function') return 'app';
  if (nav?.bluetooth && typeof nav.bluetooth.requestDevice === 'function' && win?.isSecureContext !== false) return 'browser';
  return null;
}

/** The scan filter that keeps only the device of the code (Web Bluetooth
 *  service data: opcode 0, then the 12-bit discriminator, little-endian). */
export function advertFilter(discriminator, short) {
  const d = Number(discriminator) & 0x0fff;
  return short
    ? { service: SERVICE, dataPrefix: new Uint8Array([0, 0, d >> 8]), mask: new Uint8Array([0xff, 0, 0x0f]) }
    : { service: SERVICE, dataPrefix: new Uint8Array([0, d & 0xff, d >> 8]), mask: new Uint8Array([0xff, 0xff, 0x0f]) };
}

/** The browser's Bluetooth: the person picks the device in Chrome's chooser. */
export async function browserLink({ discriminator, short }, report, nav = globalThis.navigator) {
  const device = await nav.bluetooth.requestDevice({
    filters: [{ serviceData: [advertFilter(discriminator, short)] }],
    optionalServices: [SERVICE],
  });
  let open = true;
  const closed = () => { if (open) { open = false; report({ type: 'closed' }); } };
  device.addEventListener('gattserverdisconnected', closed);
  const server = await device.gatt.connect();
  const service = await server.getPrimaryService(SERVICE);
  const c1 = await service.getCharacteristic(C1);
  const c2 = await service.getCharacteristic(C2);
  c2.addEventListener('characteristicvaluechanged', (e) => {
    const v = e.target.value;
    report({ type: 'indication', data: toBase64(new Uint8Array(v.buffer, v.byteOffset, v.byteLength)) });
  });
  return {
    // Chrome does not hand the advertisement over once connected: the
    // discriminator filter above already picked the right device.
    advert: null,
    write: (bytes) => c1.writeValueWithResponse(bytes),
    listen: () => c2.startNotifications(),
    close: () => { open = false; try { device.gatt.disconnect(); } catch { /* already gone */ } },
  };
}

/** The Moli app's Bluetooth: it scans for the device of the code itself. The
 *  page asks with `MoliNative.bleSend(type, extra)` (connect, write, listen,
 *  close); the app answers with `moli-native-ble` events whose `detail` is
 *  `{ type: 'connected', advert }`, `written`, `listening`,
 *  `{ type: 'indication', data }`, `{ type: 'closed', reason }` (base64). */
export function appLink({ discriminator, short }, report, win = globalThis.window, timeout = 120_000) {
  return new Promise((resolve, reject) => {
    let pending = null; // the write or listen waiting for the app's answer
    let connected = false;
    const timer = setTimeout(() => { if (!connected) { off(); reject(new Error('no_device')); } }, timeout);
    const send = (type, extra = {}) => win.MoliNative.bleSend(type, extra);
    const ask = (type, extra, answer) => new Promise((ok, ko) => { pending = { answer, ok, ko }; send(type, extra); });
    const on = (e) => {
      const d = e.detail ?? {};
      if (d.type === 'connected' && !connected) {
        connected = true;
        clearTimeout(timer);
        resolve({
          advert: typeof d.advert === 'string' ? d.advert : null,
          write: (bytes) => ask('write', { data: toBase64(bytes) }, 'written'),
          listen: () => ask('listen', {}, 'listening'),
          close: () => { off(); send('close'); },
        });
      } else if (d.type === 'indication' && typeof d.data === 'string') {
        report({ type: 'indication', data: d.data });
      } else if ((d.type === 'written' || d.type === 'listening') && pending?.answer === d.type) {
        const { ok } = pending;
        pending = null;
        ok();
      } else if (d.type === 'closed') {
        off();
        if (pending) { pending.ko(new Error('closed')); pending = null; }
        if (connected) report({ type: 'closed' });
        else { clearTimeout(timer); reject(new Error(d.reason === 'cancelled' ? 'cancelled' : 'no_device')); }
      }
    };
    const off = () => win.removeEventListener(NATIVE_EVENT, on);
    win.addEventListener(NATIVE_EVENT, on);
    send('connect', { discriminator, short: !!short });
  });
}

async function call(fetcher, path, init) {
  let response;
  try {
    response = await fetcher(path, { headers: HEADERS, ...init });
  } catch {
    return { ok: false, error: init?.signal?.aborted ? 'cancelled' : 'network' };
  }
  let data = null;
  try { data = await response.json(); } catch { /* no body */ }
  if (response.status === 403) return { ok: false, error: 'auth', status: 403 };
  if (!response.ok) return { ok: false, error: ERRORS.has(data?.error) ? data.error : 'server', status: response.status };
  return { ok: true, data };
}

/**
 * Pairs a device. `via`: `network` (already on the network, shared from
 * another app) or `bluetooth` (a new Thread device). `onStage(stage)` follows
 * the progress (`starting`, `bluetooth`, `connecting`, `securing`). Resolves
 * with `{ ok: true }` or `{ ok: false, error }`; nothing is retried by itself.
 */
export async function pair(
  { code, via, threadDataset } = {},
  { fetcher = globalThis.fetch, openLink = null, onStage = () => {}, signal } = {},
) {
  const typed = codeOf(code);
  if (!typed) return { ok: false, error: 'invalid_code' };
  if (via !== 'network' && via !== 'bluetooth') return { ok: false, error: 'invalid_via' };
  if (via === 'bluetooth' && !openLink) return { ok: false, error: 'no_bluetooth' };
  onStage('starting');
  const started = await call(fetcher, BASE, {
    method: 'POST',
    body: JSON.stringify({ code: typed, via, ...(threadDataset ? { thread_dataset: threadDataset } : {}) }),
    signal,
  });
  if (!started.ok) return started;
  const id = started.data?.id;
  if (typeof id !== 'string' || !/^[0-9a-f]{32}$/.test(id)) return { ok: false, error: 'server' };
  const path = `${BASE}/${id}`;
  const cancel = () => call(fetcher, path, { method: 'DELETE' });

  // What the device did goes to Moli in order, as it happens.
  let chain = Promise.resolve();
  const report = (...reports) => {
    chain = chain.then(() => call(fetcher, path, { method: 'POST', body: JSON.stringify({ reports, events: false }) }));
  };

  let link = null;
  if (via === 'bluetooth') {
    onStage('bluetooth');
    try {
      link = await openLink({ discriminator: started.data.discriminator, short: started.data.short }, (r) => report(r));
    } catch (e) {
      await cancel();
      return { ok: false, error: e?.message === 'cancelled' || e?.name === 'NotFoundError' ? 'cancelled' : 'no_device' };
    }
    report({ type: 'connected', ...(link.advert ? { advert: link.advert } : {}) });
  }
  const finish = async (result) => {
    link?.close();
    await chain;
    return result;
  };

  for (;;) {
    if (signal?.aborted) { await cancel(); return finish({ ok: false, error: 'cancelled' }); }
    const round = await call(fetcher, path, { method: 'POST', body: JSON.stringify({ reports: [] }), signal });
    if (!round.ok) { await cancel(); return finish(round); }
    for (const event of round.data?.events ?? []) {
      if (event.type === 'write' && link) {
        try {
          await link.write(fromBase64(event.data));
          report({ type: 'written' });
        } catch {
          report({ type: 'closed' });
        }
      } else if (event.type === 'listen' && link) {
        try {
          await link.listen();
          report({ type: 'listening' });
        } catch {
          report({ type: 'closed' });
        }
      } else if (event.type === 'stage') {
        onStage(event.stage);
      } else if (event.type === 'done') {
        return finish({ ok: true });
      } else if (event.type === 'failed') {
        return finish({ ok: false, error: ERRORS.has(event.reason) ? event.reason : 'failed' });
      }
    }
  }
}
