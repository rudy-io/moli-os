import { test } from 'node:test';
import assert from 'node:assert/strict';
import { forgetNode, listFabrics, listNodes, removeFabric } from './matter-admin.js';

const json = (data, status = 200) => ({ ok: status >= 200 && status < 300, status, json: async () => data });

function recorder(answer) {
  const calls = [];
  const fetcher = async (url, options = {}) => {
    calls.push({ url, ...options });
    return typeof answer === 'function' ? answer(url, options) : answer;
  };
  return { calls, fetcher };
}

test('the node list is read from the admin endpoint', async () => {
  const { calls, fetcher } = recorder(json({ nodes: [{ node_id: '1', label: 'Prise', online: true }] }));
  const result = await listNodes(undefined, fetcher);
  assert.deepEqual(result, { ok: true, nodes: [{ node_id: '1', label: 'Prise', online: true }] });
  assert.equal(calls[0].url, '/api/integrations/matter/nodes');
  assert.equal(calls[0].method, 'GET');
});

test('a malformed node list is never shown as empty', async () => {
  const { fetcher } = recorder(json({ nodes: 'nope' }));
  assert.deepEqual(await listNodes(undefined, fetcher), { ok: false, error: 'server' });
});

test('forgetting is a local gesture confirmed with a fresh house code', async () => {
  const { calls, fetcher } = recorder(json({ forgotten: true }));
  const result = await forgetNode('18446744073709551615', '112233', undefined, fetcher);
  assert.deepEqual(result, { ok: true, data: { forgotten: true } });
  assert.equal(calls[0].url, '/api/integrations/matter/nodes/18446744073709551615/forget');
  assert.equal(calls[0].method, 'POST');
  assert.deepEqual(JSON.parse(calls[0].body), { confirm: true, pin: '112233' });
  assert.equal(calls[0].headers['x-moli-origin'], 'ui');
});

test('removing a fabric sends its index and a fresh house code', async () => {
  const { calls, fetcher } = recorder(json({ removed: true }));
  await removeFabric('42', 3, '112233', undefined, fetcher);
  assert.equal(calls[0].url, '/api/integrations/matter/nodes/42/fabrics/3/remove');
  assert.deepEqual(JSON.parse(calls[0].body), { confirm: true, pin: '112233' });
});

test('an uncertain removal keeps its own code, never a generic success', async () => {
  const { fetcher } = recorder(json({ error: 'outcome_uncertain' }, 409));
  assert.deepEqual(await removeFabric('42', 3, '112233', undefined, fetcher), {
    ok: false,
    error: 'outcome_uncertain',
    status: 409,
  });
});

test('a refused third-party fabric stays refused, with its code', async () => {
  const { fetcher } = recorder(json({ error: 'third_party_fabric' }, 409));
  const result = await removeFabric('42', 4, '112233', undefined, fetcher);
  assert.equal(result.error, 'third_party_fabric');
});

test('a lost connection is a network error, not a silent failure', async () => {
  const fetcher = async () => { throw new TypeError('fetch failed'); };
  assert.deepEqual(await listFabrics('42', undefined, fetcher), { ok: false, error: 'network' });
});

test('an aborted read is reported as cancelled so the page ignores it', async () => {
  const controller = new AbortController();
  controller.abort();
  const fetcher = async () => { const e = new Error('aborted'); e.name = 'AbortError'; throw e; };
  assert.deepEqual(await listNodes(controller.signal, fetcher), { ok: false, error: 'cancelled' });
});
