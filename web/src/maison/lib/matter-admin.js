// Administering Matter devices: two explicit gestures, never one.
//
// « Forget here » removes Moli's own record of the device and sends nothing to
// it. « Remove on the device » asks the device to delete one stale Moli fabric,
// after a fresh house code; the active fabric and other apps' fabrics are
// refused by Moli. An uncertain answer is reported as such and never retried.

const BASE = '/api/integrations/matter/nodes';
const HEADERS = { 'content-type': 'application/json', 'x-moli-origin': 'ui' };

const ERRORS = new Set([
  'no_matter', 'unavailable', 'unknown_node', 'unknown_fabric', 'device_unreachable',
  'active_fabric', 'third_party_fabric', 'device_rejected', 'outcome_uncertain',
  'confirmation_required', 'pin_required', 'invalid_pin', 'pin_rate_limited', 'pin_disabled',
  'invalid_node', 'auth', 'network', 'server',
]);

async function call(path, { method = 'GET', body, signal } = {}, fetcher = globalThis.fetch) {
  let response;
  try {
    response = await fetcher(path, {
      method,
      headers: body === undefined ? { 'x-moli-origin': 'ui' } : HEADERS,
      body: body === undefined ? undefined : JSON.stringify(body),
      signal,
    });
  } catch (e) {
    if (signal?.aborted || e?.name === 'AbortError') return { ok: false, error: 'cancelled' };
    return { ok: false, error: 'network' };
  }
  let data = null;
  try { data = await response.json(); } catch { /* no body */ }
  if (response.status === 403) {
    return { ok: false, error: ERRORS.has(data?.error) ? data.error : 'auth', status: 403 };
  }
  if (!response.ok) {
    return { ok: false, error: ERRORS.has(data?.error) ? data.error : 'server', status: response.status };
  }
  return { ok: true, data };
}

/** The Matter devices Moli knows: `{ node_id, label, online, … }`. */
export async function listNodes(signal, fetcher) {
  const result = await call(BASE, { signal }, fetcher);
  if (!result.ok) return result;
  if (!Array.isArray(result.data?.nodes)) return { ok: false, error: 'server' };
  return { ok: true, nodes: result.data.nodes };
}

/** The device's own fabric table, each entry already classified by Moli. */
export async function listFabrics(nodeId, signal, fetcher) {
  const result = await call(`${BASE}/${encodeURIComponent(nodeId)}/fabrics`, { signal }, fetcher);
  if (!result.ok) return result;
  if (!Array.isArray(result.data?.fabrics)) return { ok: false, error: 'server' };
  return { ok: true, fabrics: result.data.fabrics };
}

/** Forget the device here only. Nothing is sent to the device. */
export async function forgetNode(nodeId, pin, signal, fetcher) {
  return call(`${BASE}/${encodeURIComponent(nodeId)}/forget`, {
    method: 'POST',
    body: { confirm: true, pin },
    signal,
  }, fetcher);
}

/** Remove one stale Moli fabric from the device, after a fresh house code. */
export async function removeFabric(nodeId, fabricIndex, pin, signal, fetcher) {
  return call(`${BASE}/${encodeURIComponent(nodeId)}/fabrics/${encodeURIComponent(fabricIndex)}/remove`, {
    method: 'POST',
    body: { confirm: true, pin },
    signal,
  }, fetcher);
}
