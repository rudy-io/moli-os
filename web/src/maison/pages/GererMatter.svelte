<script>
  import { onDestroy, tick } from 'svelte';
  import { t } from '../../lib/i18n.svelte.js';
  import { hub } from '../../lib/hub.svelte.js';
  import { home } from '../lib/home.svelte.js';
  import { listNodes, listFabrics, forgetNode, removeFabric } from '../lib/matter-admin.js';
  import { gatewayApproval } from '../lib/gateway-approval.js';
  import Icon from '../ui/Icon.svelte';

  // Both destructive gestures require the fresh house code. Removal eligibility
  // uses the shared test vendor ID; displayed IDs and key fingerprints help a
  // person identify the administrator, but do not prove which controller made it.
  let nodes = $state(null);
  let loadError = $state(null);
  let expanded = $state(null);
  let fabrics = $state(null);
  let fabricsError = $state(null);
  let fabricsBusy = $state(false);
  let action = $state(null);
  let pending = $state(null);
  let failure = $state(null);
  let success = $state(null);
  let awaitingPin = $state(false);
  let heading = $state(null);
  let alive = true;
  let revision = 0;
  let reading = null;

  const busy = $derived(pending !== null || awaitingPin);
  const owner = $derived(hub.session?.owner === true);
  const FAILURES = {
    no_matter: 'no_matter', unavailable: 'unavailable', unknown_node: 'inconnu',
    unknown_fabric: 'inconnu', device_unreachable: 'unreachable', active_fabric: 'active',
    third_party_fabric: 'third_party', device_rejected: 'rejected',
    outcome_uncertain: 'incertain', confirmation_required: 'generic', pin_required: 'pin',
    invalid_pin: 'pin', pin_rate_limited: 'pin', pin_disabled: 'pin', auth: 'auth',
    network: 'network', server: 'server', connection: 'network',
  };
  const failureKey = (code) => `ajout.matter.gestion.erreur.${FAILURES[code] ?? 'generic'}`;

  const approval = gatewayApproval({
    home,
    label: (intent) => t(intent.kind === 'forget'
      ? 'ajout.matter.gestion.forget_pin_label'
      : 'ajout.matter.gestion.remove_pin_label', { device: deviceName(intent.node) }),
    reason: () => 'configuration',
    freshPin: () => true,
    waiting: (value) => { awaitingPin = value; },
    failed: (error) => { if (error !== 'cancelled') failure = { error }; },
    current: (intent) => alive && intent.revision === revision,
    perform,
  });

  function deviceName(node) {
    return node?.label || t('ajout.matter.gestion.sans_nom');
  }

  async function focus() {
    await tick();
    if (alive) heading?.focus();
  }

  async function load() {
    reading?.abort();
    reading = new AbortController();
    const at = ++revision;
    loadError = null;
    const result = await listNodes(reading.signal);
    if (!alive || at !== revision) return;
    if (result.ok) nodes = result.nodes;
    else loadError = result.error;
  }

  async function showFabrics(node) {
    if (expanded === node.node_id) {
      expanded = null;
      fabrics = null;
      fabricsError = null;
      return;
    }
    reading?.abort();
    reading = new AbortController();
    const at = ++revision;
    action = null;
    failure = null;
    success = null;
    expanded = node.node_id;
    fabrics = null;
    fabricsError = null;
    fabricsBusy = true;
    const result = await listFabrics(node.node_id, reading.signal);
    if (!alive || at !== revision) return;
    fabricsBusy = false;
    if (result.ok) fabrics = result.fabrics;
    else fabricsError = result.error;
  }

  async function reloadFabrics(node, silent = false) {
    if (!silent) {
      reading?.abort();
      reading = new AbortController();
    }
    const at = ++revision;
    if (!silent) fabricsBusy = true;
    const result = await listFabrics(node.node_id, reading?.signal);
    if (!alive || at !== revision) return;
    fabricsBusy = false;
    if (result.ok) { fabrics = result.fabrics; fabricsError = null; }
    else fabricsError = result.error;
  }

  async function openAction(next) {
    action = next;
    failure = null;
    success = null;
    await focus();
  }

  function cancel() {
    if (busy) return;
    action = null;
    failure = null;
    focus();
  }

  function askAction() {
    if (!action || busy) return;
    failure = null;
    const intent = { ...action, revision };
    action = intent;
    approval.ask(intent);
  }

  async function perform(intent, _authenticated, pin) {
    if (!alive || intent.revision !== revision) return;
    if (!hub.connected) { failure = { error: 'connection' }; return; }
    pending = intent.kind;
    failure = null;
    success = null;
    const result = intent.kind === 'forget'
      ? await forgetNode(intent.node.node_id, pin)
      : await removeFabric(intent.node.node_id, intent.fabric.fabric_index, pin);
    pending = null;
    if (!alive) return;
    if (!result.ok) {
      failure = { error: result.error };
      if (result.error === 'outcome_uncertain' && intent.kind === 'remove') {
        await reloadFabrics(intent.node, true);
      }
      return;
    }
    if (intent.kind === 'forget') {
      success = { kind: 'forget', device: deviceName(intent.node) };
      action = null;
      nodes = (nodes ?? []).filter((item) => item.node_id !== intent.node.node_id);
      if (expanded === intent.node.node_id) { expanded = null; fabrics = null; }
      focus();
    } else {
      success = { kind: 'remove', index: intent.fabric.fabric_index, device: deviceName(intent.node) };
      action = null;
      await reloadFabrics(intent.node, true);
    }
  }

  onDestroy(() => {
    alive = false;
    reading?.abort();
    approval.destroy();
  });
</script>

<div class="ajouter">
  <header class="page-head">
    <a class="back-link" href="#/ajouter/matter"><Icon name="chevron-left" size={18} />{t('ajout.matter.gestion.retour')}</a>
    <h1 class="page-title">{t('ajout.matter.gestion.titre')}</h1>
    <p class="page-sub">{t('ajout.matter.gestion.sous_titre')}</p>
  </header>

  {#if !hub.connected}<p class="notice" role="status">{t('ajout.erreur.connection')}</p>{/if}
  {#if hub.connected && !owner}<p class="notice" role="status">{t('ajout.matter.gestion.proprietaire')}</p>{/if}

  <section class="card" aria-labelledby="matter-devs-heading">
    <header>
      <span class="hero-icon"><Icon name="socket" size={28} /></span>
      <h2 id="matter-devs-heading">{t('ajout.matter.gestion.liste_titre')}</h2>
      <p>{t('ajout.matter.gestion.liste_aide')}</p>
    </header>

    {#if loadError}
      <p class="error-panel" role="alert">{t(failureKey(loadError))}</p>
    {:else if nodes === null}
      <p class="muted" role="status">{t('ajout.matter.gestion.chargement')}</p>
    {:else if nodes.length === 0}
      <p class="muted">{t('ajout.matter.gestion.vide')}</p>
    {:else}
      <ul class="nodes">
        {#each nodes as node (node.node_id)}
          <li class="node">
            <div class="node-head">
              <div>
                <h3>{deviceName(node)}</h3>
                <p class="meta">
                  <span>{t('ajout.matter.gestion.identifiant', { id: node.node_id })}</span>
                  <span class="dot" class:on={node.online}></span>
                  <span>{t(node.online ? 'ajout.matter.gestion.en_ligne' : 'ajout.matter.gestion.hors_ligne')}</span>
                </p>
              </div>
              <span class="state" class:on={node.online}>{t(node.online ? 'ajout.matter.gestion.en_ligne' : 'ajout.matter.gestion.hors_ligne')}</span>
            </div>

            {#if owner}
              <div class="node-actions">
                <button type="button" class="quiet-danger" disabled={busy} onclick={() => openAction({ kind: 'forget', node })}>
                  <Icon name="trash" size={16} />{t('ajout.matter.gestion.oublier')}
                </button>
                <button type="button" class="quiet" disabled={busy || fabricsBusy && expanded === node.node_id} onclick={() => showFabrics(node)}>
                  {t(expanded === node.node_id ? 'ajout.matter.gestion.masquer_fabrics' : 'ajout.matter.gestion.voir_fabrics')}
                </button>
              </div>
            {/if}

            {#if expanded === node.node_id}
              <div class="fabrics" aria-live="polite">
                <h4>{t('ajout.matter.gestion.fabrics_titre')}</h4>
                <p class="hint">{t('ajout.matter.gestion.fabrics_aide')}</p>
                {#if fabricsBusy}
                  <p class="muted">{t('ajout.matter.gestion.chargement_fabrics')}</p>
                {:else if fabricsError}
                  <p class="error-panel" role="alert">{t(failureKey(fabricsError))}</p>
                {:else if fabrics && fabrics.length === 0}
                  <p class="muted">{t('ajout.matter.gestion.aucun_fabric')}</p>
                {:else if fabrics}
                  <ul class="fabric-list">
                    {#each fabrics as fabric (fabric.fabric_index)}
                      <li class="fabric" class:active={fabric.active}>
                        <div class="fabric-main">
                          <strong>{t('ajout.matter.gestion.fabric_index', { index: fabric.fabric_index })}</strong>
                          <span>{fabric.label || t('ajout.matter.gestion.sans_label')}</span>
                          <span class="muted">{t('ajout.matter.gestion.fabric_id', { id: fabric.fabric_id })}</span>
                          <span class="muted">{t('ajout.matter.gestion.root_fingerprint', { fingerprint: fabric.root_key_fingerprint })}</span>
                          <span class="muted">{t('ajout.matter.gestion.fabric_vendor', { vendor: fabric.vendor_id })}</span>
                        </div>
                        <span class="badge {fabric.removal}">{t(`ajout.matter.gestion.etat.${fabric.removal}`)}</span>
                        {#if fabric.removal === 'allowed'}
                          <button type="button" class="danger small" disabled={busy} onclick={() => openAction({ kind: 'remove', node, fabric })}>
                            {t('ajout.matter.gestion.supprimer')}
                          </button>
                        {:else}
                          <span class="why">{t(`ajout.matter.gestion.refus.${fabric.removal}`)}</span>
                        {/if}
                      </li>
                    {/each}
                  </ul>
                {/if}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    {/if}
  </section>

  {#if action?.kind === 'forget'}
    <section class="card confirm" aria-labelledby="matter-forget-heading">
      <h2 id="matter-forget-heading" tabindex="-1" bind:this={heading}>{t('ajout.matter.gestion.forget_titre', { device: deviceName(action.node) })}</h2>
      <p>{t('ajout.matter.gestion.forget_aide')}</p>
      <div class="row">
        <button type="button" class="danger" disabled={busy} onclick={askAction}>{t('ajout.matter.gestion.forget_confirmer')}</button>
        <button type="button" class="quiet" disabled={busy} onclick={cancel}>{t('commun.annuler')}</button>
      </div>
    </section>
  {:else if action?.kind === 'remove'}
    <section class="card confirm" aria-labelledby="matter-remove-heading">
      <h2 id="matter-remove-heading" tabindex="-1" bind:this={heading}>
        {t('ajout.matter.gestion.remove_titre', { index: action.fabric.fabric_index, device: deviceName(action.node) })}
      </h2>
      <p>{t('ajout.matter.gestion.remove_aide')}</p>
      <p class="muted">{t('ajout.matter.gestion.remove_identifiants', {
        id: action.fabric.fabric_id,
        fingerprint: action.fabric.root_key_fingerprint,
        vendor: action.fabric.vendor_id,
      })}</p>
      <p class="effect">{t('ajout.matter.gestion.remove_effet')}</p>
      <div class="row">
        <button type="button" class="danger" disabled={busy} onclick={askAction}>{t('ajout.matter.gestion.remove_confirmer')}</button>
        <button type="button" class="quiet" disabled={busy} onclick={cancel}>{t('commun.annuler')}</button>
      </div>
    </section>
  {/if}

  {#if success?.kind === 'forget'}
    <p class="notice ok" role="status">{t('ajout.matter.gestion.fait_oublie', { device: success.device })}</p>
  {:else if success?.kind === 'remove'}
    <p class="notice ok" role="status">{t('ajout.matter.gestion.fait_retire', { index: success.index })}</p>
  {/if}

  {#if failure}
    <div class="error" role="alert">
      <p>{t(failureKey(failure.error))}</p>
      {#if failure.error === 'outcome_uncertain' && action?.kind !== 'remove'}
        <p>{t('ajout.matter.gestion.incertain')}</p>
      {/if}
    </div>
  {/if}

  <details class="help"><summary>{t('ajout.matter.gestion.aide.titre')}</summary>
    <div class="help-content">
      <p>{t('ajout.matter.gestion.aide.oublier')}</p>
      <p>{t('ajout.matter.gestion.aide.retirer')}</p>
      <p>{t('ajout.matter.gestion.aide.factory')}</p>
    </div>
  </details>
</div>

<style>
  .ajouter { display:grid; gap:18px; max-width:760px; margin:0 auto; }
  .back-link { display:inline-flex; align-items:center; gap:6px; min-height:44px; color:var(--ink-2); text-decoration:none; font-size:.875rem; }
  .card { background:var(--surface); border:1px solid var(--line); border-radius:var(--r-lg); padding:28px; box-shadow:var(--shadow); }
  .card > header { margin:4px 0 22px; text-align:center; }
  .card > header p { max-width:48ch; margin:0 auto; }
  .hero-icon { display:inline-grid; place-items:center; width:60px; height:60px; border-radius:19px; background:var(--surface-3); color:var(--cool); margin-bottom:16px; }
  h2 { font-size:clamp(1.25rem,2.6vw,1.55rem); line-height:1.25; letter-spacing:-.02em; margin:0 0 10px; }
  h2:focus { outline:none; }
  h3 { font-size:1.02rem; margin:0; }
  h4 { font-size:.9rem; margin:0; }
  p { font-size:.95rem; line-height:1.55; color:var(--ink-2); }
  .nodes, .fabric-list { list-style:none; margin:0; padding:0; display:grid; gap:12px; }
  .node { border:1px solid var(--line); border-radius:var(--r-md); padding:16px; background:var(--surface-2); display:grid; gap:12px; }
  .node-head { display:flex; align-items:flex-start; justify-content:space-between; gap:12px; }
  .meta { display:flex; flex-wrap:wrap; align-items:center; gap:7px; margin:4px 0 0; font-size:.8rem; color:var(--ink-3); overflow-wrap:anywhere; }
  .dot { width:7px; height:7px; border-radius:50%; background:var(--ink-3); }
  .dot.on { background:var(--good); }
  .state { font-size:.75rem; font-weight:650; text-transform:uppercase; letter-spacing:.05em; color:var(--ink-3); }
  .state.on { color:var(--good); }
  .node-actions { display:flex; flex-wrap:wrap; gap:8px; }
  button { min-height:42px; padding:9px 14px; border:1px solid transparent; border-radius:var(--r-sm); font:inherit; font-size:.9rem; font-weight:600; cursor:pointer; background:var(--surface-3); color:var(--ink); }
  button.quiet { background:transparent; color:var(--ink-2); border-color:var(--line); }
  button.quiet-danger { background:transparent; color:var(--alert); border-color:var(--line); display:inline-flex; align-items:center; gap:7px; }
  button.danger { background:var(--alert); color:var(--paper); }
  button.small { min-height:36px; padding:6px 11px; font-size:.82rem; }
  button:disabled { opacity:.55; cursor:not-allowed; }
  :is(button, a, summary):focus-visible { outline:3px solid var(--cool); outline-offset:3px; }
  .fabrics { border-top:1px solid var(--line); padding-top:12px; display:grid; gap:9px; }
  .hint { font-size:.82rem; margin:0; }
  .fabric { display:flex; flex-wrap:wrap; align-items:center; gap:10px; padding:10px 12px; border:1px solid var(--line); border-radius:var(--r-sm); background:var(--surface); }
  .fabric.active { border-color:var(--good); }
  .fabric-main { display:grid; gap:2px; flex:1 1 180px; min-width:0; font-size:.85rem; }
  .fabric-main .muted { color:var(--ink-3); font-size:.78rem; }
  .badge { font-size:.72rem; font-weight:700; text-transform:uppercase; letter-spacing:.05em; padding:4px 8px; border-radius:999px; background:var(--surface-3); color:var(--ink-2); }
  .badge.allowed { background:color-mix(in srgb, var(--alert) 16%, transparent); color:var(--alert); }
  .badge.active { background:color-mix(in srgb, var(--good) 18%, transparent); color:var(--good); }
  .why { font-size:.78rem; color:var(--ink-3); }
  .confirm { border-color:var(--alert); }
  .confirm .effect { color:var(--alert); font-weight:600; }
  .row { display:flex; flex-wrap:wrap; gap:10px; margin-top:16px; }
  .notice, .error { padding:12px 14px; border-radius:var(--r-sm); border:1px solid var(--line); background:var(--surface-2); font-size:.875rem; margin:0; }
  .notice.ok { color:var(--good); border-color:color-mix(in srgb, var(--good) 40%, var(--line)); }
  .error { color:var(--alert); }
  .error p { margin:0; color:inherit; }
  .error-panel { color:var(--alert); font-size:.875rem; margin:0; }
  .muted { color:var(--ink-3); }
  summary { cursor:pointer; min-height:44px; display:list-item; padding:12px 0; font-size:.875rem; font-weight:600; color:var(--ink-2); }
  .help { padding:0 8px; }
  .help-content p { font-size:.875rem; }
  @media (max-width:600px) { .card { padding:20px 16px; } }
</style>
