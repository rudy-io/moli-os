import { test } from 'node:test';
import assert from 'node:assert/strict';
import { advertFilter, appLink, bluetoothHere, codeOf, datasetOf, fromBase64, pair, toBase64 } from './matter-pair.js';

const json = (data, status = 200) => ({ ok: status >= 200 && status < 300, status, json: async () => data });
const ID = '0123456789abcdef0123456789abcdef';

test('codes are read as people type or scan them', () => {
  assert.equal(codeOf(' 3497-011-2332 '), '34970112332');
  assert.equal(codeOf('MT:Y.K9042C00KA0648G00'), 'MT:Y.K9042C00KA0648G00');
  for (const bad of ['', '1234', 'MT:', 'mt:Y.K9042C00KA0648G00', '3497011233x']) assert.equal(codeOf(bad), null, bad);
});

test('a dataset is hex, as the border router prints it', () => {
  assert.equal(datasetOf(' "0E08000000000001000000030000" '), '0e08000000000001000000030000');
  for (const bad of ['', '0e0', 'zz00aa11', 'http://otbr']) assert.equal(datasetOf(bad), null, bad);
});

test('the scan keeps only the device of the code', () => {
  const long = advertFilter(0xf00, false);
  assert.deepEqual([...long.dataPrefix], [0, 0x00, 0x0f]);
  assert.deepEqual([...long.mask], [0xff, 0xff, 0x0f]);
  const short = advertFilter(0xa00, true);
  assert.deepEqual([...short.dataPrefix], [0, 0, 0x0a]);
  assert.deepEqual([...short.mask], [0xff, 0, 0x0f]);
});

test('base64 both ways', () => {
  assert.equal(toBase64(new Uint8Array([0x65, 0x6c, 0x04, 0xf4, 0x00, 0x06])), 'ZWwE9AAG');
  assert.deepEqual([...fromBase64('ZWwE9AAG')], [0x65, 0x6c, 0x04, 0xf4, 0x00, 0x06]);
});

test('Bluetooth comes from the app first, then a secure browser', () => {
  const nav = { bluetooth: { requestDevice() {} } };
  assert.equal(bluetoothHere({ MoliNative: { ble: true, bleSend() {} } }, nav), 'app');
  assert.equal(bluetoothHere({ isSecureContext: true }, nav), 'browser');
  assert.equal(bluetoothHere({ isSecureContext: false }, nav), null);
  assert.equal(bluetoothHere({}, {}), null);
});

test('a shared device pairs over the network, without Bluetooth', async () => {
  const calls = [];
  const fetcher = async (path, init) => {
    calls.push([path, init.method, init.body && JSON.parse(init.body)]);
    if (path.endsWith('/pairings')) return json({ id: ID });
    return json({ events: [{ type: 'stage', stage: 'connecting' }, { type: 'done' }] });
  };
  const stages = [];
  const result = await pair({ code: '34970112332', via: 'network' }, { fetcher, onStage: (s) => stages.push(s) });
  assert.deepEqual(result, { ok: true });
  assert.deepEqual(calls[0], ['/api/integrations/matter/pairings', 'POST', { code: '34970112332', via: 'network' }]);
  assert.deepEqual(stages, ['starting', 'connecting']);
});

test('a new Thread device: the page writes, listens and reports, in order', async () => {
  const told = [
    [{ type: 'write', data: 'ZWwE' }, { type: 'listen' }],
    [{ type: 'write', data: 'AQI=' }],
    [{ type: 'done' }],
  ];
  const reports = [];
  const fetcher = async (path, init) => {
    const body = init.body ? JSON.parse(init.body) : null;
    if (path.endsWith('/pairings')) return json({ id: ID, discriminator: 0xf00, short: false });
    if (init.method === 'POST' && body.events === false) { reports.push(...body.reports); return json({ events: [] }); }
    return json({ events: told.shift() ?? [] });
  };
  const written = [];
  let closed = false;
  const openLink = async ({ discriminator, short }, report) => {
    assert.equal(discriminator, 0xf00);
    assert.equal(short, false);
    return {
      advert: null,
      write: async (bytes) => { written.push([...bytes]); },
      listen: async () => { report({ type: 'indication', data: 'ZWwE9AAG' }); },
      close: () => { closed = true; },
    };
  };
  const result = await pair({ code: '34970112332', via: 'bluetooth' }, { fetcher, openLink });
  assert.deepEqual(result, { ok: true });
  assert.deepEqual(written, [[0x65, 0x6c, 0x04], [1, 2]]);
  assert.deepEqual(reports.map((r) => r.type), ['connected', 'written', 'indication', 'listening', 'written']);
  assert.ok(closed);
});

test('a refusal is worded, never retried', async () => {
  let rounds = 0;
  const fetcher = async (path) => {
    if (path.endsWith('/pairings')) return json({ error: 'no_thread_network' }, 422);
    rounds++;
    return json({ events: [] });
  };
  const result = await pair({ code: '34970112332', via: 'bluetooth' }, { fetcher, openLink: async () => ({}) });
  assert.deepEqual(result, { ok: false, error: 'no_thread_network', status: 422 });
  assert.equal(rounds, 0);
});

test('the app relays Bluetooth through its bridge', async () => {
  const sent = [];
  const listeners = new Set();
  const win = {
    MoliNative: { ble: true, bleSend: (type, extra) => { sent.push([type, extra]); answer(type); } },
    addEventListener: (_, fn) => listeners.add(fn),
    removeEventListener: (_, fn) => listeners.delete(fn),
  };
  const emit = (detail) => queueMicrotask(() => [...listeners].forEach((fn) => fn({ detail })));
  function answer(type) {
    if (type === 'connect') emit({ type: 'connected', advert: 'AAAP8f8AgAA=' });
    if (type === 'write') emit({ type: 'written' });
    if (type === 'listen') { emit({ type: 'listening' }); emit({ type: 'indication', data: 'ZWwE9AAG' }); }
  }
  const reports = [];
  const link = await appLink({ discriminator: 0xf00, short: false }, (r) => reports.push(r), win);
  assert.equal(link.advert, 'AAAP8f8AgAA=');
  await link.write(new Uint8Array([1, 2]));
  await link.listen();
  await new Promise((r) => setTimeout(r, 0));
  assert.deepEqual(reports, [{ type: 'indication', data: 'ZWwE9AAG' }]);
  link.close();
  assert.deepEqual(sent.map(([type]) => type), ['connect', 'write', 'listen', 'close']);
  assert.deepEqual(sent[1][1], { data: 'AQI=' });
  assert.equal(listeners.size, 0);
});
