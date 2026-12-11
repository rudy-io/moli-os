<script>
  import { onDestroy, tick } from 'svelte';
  import { t } from '../../lib/i18n.svelte.js';
  import { hub } from '../../lib/hub.svelte.js';
  import { appLink, bluetoothHere, browserChoose, browserOf, codeOf, datasetOf, pair } from '../lib/matter-pair.js';
  import Icon from '../ui/Icon.svelte';

  // A Matter device, from its code, with no restart and nothing typed in a
  // terminal. A new Thread device pairs over the Bluetooth of this screen (the
  // Moli app, or Chrome/Edge): it only relays bytes, Moli does the rest and
  // gives the device the house's Thread network.
  let code = $state('');
  let via = $state('bluetooth');
  let dataset = $state('');
  let asksDataset = $state(false);
  let stage = $state(null);
  let done = $state(false);
  let failure = $state(null);
  let detail = $state(null);
  let heading = $state(null);
  let running = null;
  let alive = true;

  const bluetooth = bluetoothHere();
  const browser = browserOf();
  const busy = $derived(stage !== null);
  const noBluetooth = $derived(via === 'bluetooth' && !bluetooth);

  async function focus() {
    await tick();
    if (alive) heading?.focus();
  }

  async function start(event) {
    event?.preventDefault();
    if (busy) return;
    const typed = codeOf(code);
    if (!typed) { failure = 'invalid_code'; return; }
    let threadDataset;
    if (asksDataset && dataset.trim()) {
      threadDataset = datasetOf(dataset);
      if (!threadDataset) { failure = 'invalid_dataset'; return; }
    }
    if (noBluetooth) { failure = 'no_bluetooth'; return; }
    if (!hub.connected) { failure = 'connection'; return; }
    failure = null;
    detail = null;
    running = new AbortController();
    // The browser's chooser opens first, inside this click: Chrome refuses
    // one opened after waiting for Moli.
    const chooseLink = via !== 'bluetooth' ? null
      : bluetooth === 'app' ? async (target) => (report) => appLink(target, report)
      : (target) => browserChoose(target);
    const result = await pair(
      { code: typed, via, threadDataset },
      { chooseLink, onStage: (s) => { if (alive) stage = s; }, signal: running.signal },
    );
    running = null;
    if (!alive) return;
    stage = null;
    if (result.ok) {
      done = true;
      code = '';
      dataset = '';
      asksDataset = false;
      focus();
      return;
    }
    if (result.error === 'no_thread_network' || result.error === 'invalid_dataset') asksDataset = true;
    if (result.error !== 'cancelled') { failure = result.error; detail = result.detail ?? null; }
  }

  function stop() {
    running?.abort();
  }

  function again() {
    done = false;
    failure = null;
    detail = null;
    focus();
  }

  const stageText = (s) => t(`ajout.matter.etape.${['starting', 'bluetooth', 'connecting', 'securing'].includes(s) ? s : 'pairing'}`);
  const failureText = (f) => t(`ajout.matter.erreur.${f}`);

  onDestroy(() => {
    alive = false;
    running?.abort();
  });
</script>

<div class="ajouter">
  <header class="page-head">
    <a class="back-link" href="#/ajouter"><Icon name="chevron-left" size={18} />{t('ajout.matter.retour')}</a>
    <h1 class="page-title">{t('ajout.matter.titre')}</h1>
    <p class="page-sub">{t('ajout.matter.sous_titre')}</p>
  </header>

  <section class="card" aria-labelledby="matter-heading">
    <header>
      <span class="hero-icon"><Icon name={done ? 'ok' : 'socket'} size={30} /></span>
      <h2 id="matter-heading" tabindex="-1" bind:this={heading}>{t(done ? 'ajout.matter.fait.titre' : 'ajout.matter.code.titre')}</h2>
      <p>{t(done ? 'ajout.matter.fait.aide' : 'ajout.matter.code.aide')}</p>
    </header>

    {#if !hub.connected}<p class="notice" role="status">{t('ajout.erreur.connection')}</p>{/if}

    {#if done}
      <div class="confirmed" role="status">
        <a class="primary-link" href="#/pieces">{t('ajout.fait.voir')}<Icon name="chevron-right" size={18} /></a>
        <button type="button" class="quiet" onclick={again}>{t('ajout.fait.autre')}</button>
      </div>
    {:else if busy}
      <div class="progress" role="status" aria-live="polite">
        <p class="stage">{stageText(stage)}</p>
        {#if stage === 'bluetooth'}<p>{t(bluetooth === 'app' ? 'ajout.matter.bluetooth.app' : 'ajout.matter.bluetooth.navigateur')}</p>{/if}
        <button type="button" class="quiet" onclick={stop}>{t('ajout.matter.arreter')}</button>
      </div>
    {:else}
      <form onsubmit={start} novalidate>
        <label>{t('ajout.matter.code.champ')}<input bind:value={code} autocomplete="off" autocapitalize="characters" spellcheck="false" maxlength="64" required placeholder="1234-567-8901" aria-invalid={failure === 'invalid_code'} aria-describedby="matter-code-help" /></label>
        <p class="field-help" id="matter-code-help">{t('ajout.matter.code.ou_trouver')}</p>

        <fieldset>
          <legend>{t('ajout.matter.via.titre')}</legend>
          <label class="choice"><input type="radio" bind:group={via} value="bluetooth" /><span><strong>{t('ajout.matter.via.bluetooth')}</strong><br />{t('ajout.matter.via.bluetooth_aide')}</span></label>
          <label class="choice"><input type="radio" bind:group={via} value="network" /><span><strong>{t('ajout.matter.via.network')}</strong><br />{t('ajout.matter.via.network_aide')}</span></label>
        </fieldset>
        {#if noBluetooth}<p class="notice" role="status">{t(browser === 'ios' ? 'ajout.matter.sans_bluetooth_ios' : 'ajout.matter.sans_bluetooth')}</p>
        {:else if via === 'bluetooth' && bluetooth === 'browser' && browser === 'brave'}<p class="notice" role="status">{t('ajout.matter.navigateur.brave_avant')}</p>{/if}

        {#if asksDataset && via === 'bluetooth'}
          <label>{t('ajout.matter.dataset.champ')}<textarea bind:value={dataset} rows="3" autocomplete="off" spellcheck="false" aria-invalid={failure === 'invalid_dataset'} aria-describedby="matter-dataset-help"></textarea></label>
          <p class="field-help" id="matter-dataset-help">{t('ajout.matter.dataset.aide')}</p>
        {/if}

        <button type="submit" class="primary" disabled={!hub.connected || noBluetooth}>{t('ajout.matter.bouton')}</button>
      </form>
      <p class="reassurance"><Icon name="lock" size={15} />{t('ajout.matter.rassurance')}</p>
    {/if}

    {#if failure}<div class="error" role="alert"><p>{failureText(failure)}</p>{#if failure === 'bluetooth_disabled'}<p>{t(`ajout.matter.navigateur.${['brave', 'opera', 'linux'].includes(browser) ? browser : 'autre'}`)}</p>{/if}{#if detail}<p class="detail">{t('ajout.matter.detail')} <code>{detail}</code></p>{/if}</div>{/if}
  </section>

  <a class="matter-entry" href="#/ajouter/matter/gestion"><Icon name="tune" size={24} /><span><strong>{t('ajout.matter.gestion.entree_titre')}</strong><br />{t('ajout.matter.gestion.entree')}</span><Icon name="chevron-right" size={20} /></a>

  <details class="help"><summary>{t('ajout.matter.aide.titre')}</summary>
    <div class="help-content">
      <p>{t('ajout.matter.aide.thread')}</p>
      <p>{t('ajout.matter.aide.partage')}</p>
      <p>{t('ajout.matter.aide.ordinateur')}</p>
    </div>
  </details>
</div>

<style>
  .ajouter { display:grid; gap:18px; max-width:720px; margin:0 auto; }
  .back-link { display:inline-flex; align-items:center; gap:6px; min-height:44px; color:var(--ink-2); text-decoration:none; font-size:.875rem; }
  .card { background:var(--surface); border:1px solid var(--line); border-radius:var(--r-lg); padding:32px; box-shadow:var(--shadow); }
  .card > header { margin:6px 0 26px; text-align:center; }
  .card > header p { max-width:46ch; margin:0 auto; }
  .hero-icon { display:inline-grid; place-items:center; width:64px; height:64px; border-radius:20px; background:var(--surface-3); color:var(--cool); margin-bottom:20px; }
  h2 { font-size:clamp(1.4rem,3vw,1.75rem); line-height:1.2; letter-spacing:-.03em; margin:0 0 12px; }
  h2:focus { outline:none; }
  p { font-size:1rem; line-height:1.55; color:var(--ink-2); }
  form { display:grid; gap:6px; }
  label { display:grid; gap:8px; font-size:.875rem; font-weight:600; margin-top:10px; }
  input:not([type='radio']), textarea { min-width:0; width:100%; background:var(--surface-2); color:var(--ink); border:1px solid var(--line); border-radius:var(--r-sm); padding:12px; min-height:48px; font:inherit; font-size:1rem; }
  textarea { font-family:ui-monospace, monospace; font-size:.8125rem; resize:vertical; }
  fieldset { border:0; padding:0; margin:14px 0 0; display:grid; gap:8px; }
  legend { font-size:.875rem; font-weight:600; margin-bottom:6px; }
  .choice { display:flex; align-items:flex-start; gap:12px; margin:0; padding:14px; border:1px solid var(--line); border-radius:var(--r-sm); background:var(--surface-2); font-weight:400; cursor:pointer; }
  .choice:has(input:checked) { border-color:var(--cool); }
  .choice input { margin-top:3px; accent-color:var(--cool); }
  .choice span { font-size:.875rem; line-height:1.45; color:var(--ink-2); }
  .choice strong { color:var(--ink); font-weight:650; }
  .field-help { font-size:.8125rem; margin:4px 0 8px; line-height:1.5; }
  button, .primary-link { display:inline-flex; gap:8px; align-items:center; justify-content:center; min-height:48px; padding:12px 18px; border:1px solid transparent; border-radius:var(--r-sm); font:inherit; font-size:.9375rem; font-weight:650; cursor:pointer; background:var(--cool); color:var(--paper); }
  .primary, .primary-link { width:100%; margin-top:12px; }
  .primary-link { text-decoration:none; }
  button.quiet { display:flex; background:transparent; color:var(--ink-2); margin:8px auto 0; padding:10px 12px; font-weight:500; }
  button:disabled { opacity:.55; cursor:not-allowed; }
  :is(button, a, input, textarea, summary):focus-visible { outline:3px solid var(--cool); outline-offset:3px; }
  .progress { text-align:center; }
  .stage { font-weight:650; color:var(--ink); }
  .notice, .error { padding:12px 14px; background:var(--surface-2); border-radius:var(--r-sm); border:1px solid var(--line); margin-top:16px; font-size:.875rem; }
  .error { color:var(--alert); }
  .error p { margin:0; color:inherit; font-size:.875rem; }
  .error .detail { margin-top:8px; color:var(--ink-2); font-size:.8125rem; overflow-wrap:anywhere; }
  .reassurance { display:flex; align-items:center; justify-content:center; gap:7px; font-size:.8125rem; margin:18px 0 0; text-align:center; }
  .confirmed { text-align:center; }
  summary { cursor:pointer; min-height:44px; display:list-item; padding:12px 0; font-size:.875rem; font-weight:600; color:var(--ink-2); }
  .help { padding:0 16px; margin:0; }
  .matter-entry { display:flex; align-items:center; gap:14px; padding:18px 20px; border:1px solid var(--line); border-radius:var(--r-md); background:var(--surface); color:var(--ink); text-decoration:none; }
  .matter-entry span { flex:1; font-size:.875rem; line-height:1.45; color:var(--ink-2); }
  .matter-entry strong { color:var(--ink); font-size:.9375rem; }
  .help-content p { font-size:.875rem; }
  @media (max-width:600px) { .card { padding:22px 18px; } }
</style>
