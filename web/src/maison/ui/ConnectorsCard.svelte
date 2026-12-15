<script>
  import { onMount } from 'svelte';
  import { home } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';

  /** Système › Connecteurs: the assistants (Claude, ChatGPT…) a person let
   *  reach the house from the Internet (`[mcp.remote]`). A grant is given
   *  here only: the code the assistant's page shows, then the house's code.
   *  Anyone of the household switches the remote access off; switching it
   *  back on, like giving a grant, takes the house's code. */
  const LEVELS = ['lire', 'piloter', 'configurer'];

  let state = $state({ enabled: false, grants: [], suspended: false, broken: false, max_days: 365 });
  let code = $state('');
  let asking = $state(null); // { client, redirect_host, scope }
  let scope = $state('lire');
  let days = $state(90);
  let message = $state('');
  let done = $state('');
  let busy = $state(false);

  const headers = { 'content-type': 'application/json', 'x-moli-origin': 'ui' };

  async function call(method, path, body) {
    const res = await fetch(path, { method, headers, body: body === undefined ? undefined : JSON.stringify(body) });
    const json = res.status === 204 ? {} : await res.json().catch(() => ({}));
    if (!res.ok) throw new Error(json.error ?? t('connecteur.carte.erreur', { status: res.status }));
    return json;
  }

  async function load() {
    try {
      state = await call('GET', '/api/connectors');
    } catch (e) {
      message = e.message;
    }
  }

  onMount(load);

  const date = (ms) => new Date(ms).toLocaleDateString(undefined, { day: 'numeric', month: 'long', year: 'numeric' });
  const levels = $derived(asking ? LEVELS.slice(0, LEVELS.indexOf(asking.scope) + 1) : []);
  const durations = $derived([30, 90, 365].filter((d) => d <= (state.max_days ?? 365)));

  async function check(e) {
    e.preventDefault();
    message = '';
    done = '';
    busy = true;
    try {
      asking = await call('POST', '/api/connectors/claim', { code });
      scope = asking.scope;
      days = durations.includes(90) ? 90 : durations[durations.length - 1];
    } catch (err) {
      // A person only: the house's code opens the session, then it is checked.
      if (/personne|person/i.test(err.message)) {
        home.held = { label: t('connecteur.carte.ajouter'), reason: 'ton code', custom: () => check(e) };
      } else {
        message = err.message;
      }
    } finally {
      busy = false;
    }
  }

  function give() {
    message = '';
    home.held = {
      label: t('connecteur.carte.accorder_a', { client: asking.client }),
      reason: 'ton code',
      freshPin: true,
      custom: async (pin) => {
        try {
          await call('POST', '/api/connectors/claim', { code, scope, days, pin });
          done = t('connecteur.carte.accorde', { client: asking.client });
          asking = null;
          code = '';
          await load();
        } catch (err) {
          message = err.message;
        }
      },
      onCancel: () => {},
    };
  }

  async function revoke(g) {
    if (!confirm(t('connecteur.carte.retirer_confirmer', { client: g.client }))) return;
    try {
      await call('DELETE', `/api/connectors/${encodeURIComponent(g.id)}`);
      await load();
    } catch (err) {
      message = err.message;
    }
  }

  async function revokeAll() {
    if (!confirm(t('connecteur.carte.tout_retirer_confirmer'))) return;
    try {
      await call('DELETE', '/api/connectors');
      await load();
    } catch (err) {
      message = err.message;
    }
  }

  async function switchOff() {
    try {
      await call('PUT', '/api/connectors/suspended', { suspended: true });
      await load();
    } catch (err) {
      message = err.message;
    }
  }

  function switchOn() {
    home.held = {
      label: t('connecteur.carte.rallumer'),
      reason: 'ton code',
      freshPin: true,
      custom: async (pin) => {
        try {
          await call('PUT', '/api/connectors/suspended', { suspended: false, pin });
          await load();
        } catch (err) {
          message = err.message;
        }
      },
      onCancel: () => {},
    };
  }
</script>

{#if state.enabled}
  <section class="card connectors">
    <header>
      <span class="icon"><Icon name="robot" size={20} /></span>
      <div class="what">
        <b>{t('connecteur.carte.titre')}</b>
        <span class="muted">{state.suspended ? t('connecteur.carte.coupe') : t('connecteur.carte.intro')}</span>
      </div>
      {#if state.broken}
        <span class="warn">{t('connecteur.carnet_illisible')}</span>
      {:else if state.suspended}
        <button class="primary" onclick={switchOn}><Icon name="power" size={18} />{t('connecteur.carte.rallumer')}</button>
      {:else}
        <button class="ghost danger" onclick={switchOff}><Icon name="power" size={18} />{t('connecteur.carte.couper')}</button>
      {/if}
    </header>

    {#if message}<p class="error" role="alert">{message}</p>{/if}
    {#if done}<p class="good" role="status">{done}</p>{/if}

    <ul class="list">
      {#each state.grants as g (g.id)}
        <li>
          <div class="who">
            <b>{g.client} <span class="chip">{t(`connecteur.portee.${g.scope}`)}</span></b>
            <span class="muted">
              {t('connecteur.carte.retour', { host: g.redirect_host })} · {t('connecteur.carte.par', { by: g.by })} · {t('connecteur.carte.jusqu_au', { date: date(g.expires) })}
              · {g.last_used ? t('connecteur.carte.utilise', { date: date(g.last_used) }) : t('connecteur.carte.jamais')}
            </span>
          </div>
          <button class="ghost small danger" onclick={() => revoke(g)} aria-label={t('connecteur.carte.retirer')}><Icon name="trash" size={16} /></button>
        </li>
      {:else}
        <li class="muted">{t('connecteur.carte.aucun')}</li>
      {/each}
    </ul>

    {#if !state.suspended}
      {#if asking}
        <div class="asking">
          <b>{t('connecteur.carte.demande', { client: asking.client })}</b>
          <span class="muted">{t('connecteur.carte.retour', { host: asking.redirect_host })}</span>
          <span class="muted">
            {t('connecteur.carte.ouverte', { seconds: asking.age_s })} ·
            {asking.same_place ? t('connecteur.carte.meme_endroit') : t('connecteur.carte.depuis', { from: asking.from + (asking.country ? ` (${asking.country})` : '') })}
          </span>
          <p class="warn" role="note">{t('connecteur.carte.prudence')}</p>
          <fieldset>
            <legend>{t('connecteur.carte.portee')}</legend>
            {#each levels as l (l)}
              <label class="check"><input type="radio" value={l} bind:group={scope} />{t(`connecteur.portee.${l}`)}</label>
            {/each}
          </fieldset>
          <label>
            <span>{t('connecteur.carte.duree')}</span>
            <select bind:value={days}>
              {#each durations as d (d)}<option value={d}>{t('connecteur.carte.jours', { count: d })}</option>{/each}
            </select>
          </label>
          <div class="row">
            <button class="ghost" onclick={() => (asking = null)}>{t('connecteur.carte.annuler')}</button>
            <button class="primary" onclick={give}><Icon name="lock" size={18} />{t('connecteur.carte.accorder')}</button>
          </div>
        </div>
      {:else}
        <form class="add" onsubmit={check}>
          <label>
            <span>{t('connecteur.carte.code')}</span>
            <input bind:value={code} maxlength="12" autocomplete="off" spellcheck="false" placeholder="ABCD-EFGH" />
            <small>{t('connecteur.carte.code_aide')}</small>
          </label>
          <button class="primary" type="submit" disabled={busy || code.replace(/[^a-z0-9]/gi, '').length !== 8}>{t('connecteur.carte.verifier')}</button>
        </form>
      {/if}
    {/if}

    {#if state.grants.length > 1}
      <button class="ghost small danger all" onclick={revokeAll}>{t('connecteur.carte.tout_retirer')}</button>
    {/if}
  </section>
{/if}

<style>
  .connectors {
    display: grid;
    gap: 14px;
  }

  header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 12px 16px;
  }

  .icon {
    display: grid;
    place-items: center;
    width: 42px;
    height: 42px;
    border-radius: 50%;
    background: var(--cool-soft);
    color: var(--cool);
  }

  .what,
  .who {
    display: grid;
    flex: 1;
    min-width: 200px;
    gap: 2px;
    font-size: 14px;
  }

  .list {
    display: grid;
    gap: 6px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .list li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px 12px;
    padding: 10px 12px;
    border-radius: 16px;
    background: var(--surface-2);
  }

  .chip {
    display: inline-flex;
    margin-left: 6px;
    padding: 2px 8px;
    border-radius: 999px;
    background: var(--surface-3);
    font-size: 12px;
    font-weight: 600;
  }

  .asking,
  .add {
    display: grid;
    gap: 10px;
    padding: 14px;
    border-radius: 16px;
    background: var(--cool-soft);
    font-size: 14px;
  }

  .add {
    grid-template-columns: 1fr auto;
    align-items: end;
  }

  fieldset {
    display: flex;
    flex-wrap: wrap;
    gap: 6px 14px;
    margin: 0;
    padding: 0;
    border: none;
  }

  legend,
  label > span {
    font-weight: 600;
    margin-bottom: 4px;
  }

  label {
    display: grid;
    gap: 4px;
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  input:not([type='radio']),
  select {
    min-height: 40px;
    padding: 0 12px;
    border: 1px solid var(--surface-3);
    border-radius: 12px;
    background: var(--surface);
    color: var(--ink);
    font: inherit;
  }

  small {
    color: var(--ink-3);
    font-weight: 500;
  }

  .row {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
  }

  .primary,
  .ghost {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    min-height: 40px;
    padding: 0 16px;
    border-radius: 999px;
    font: inherit;
    font-weight: 650;
    cursor: pointer;
  }

  .primary {
    border: none;
    background: var(--cool);
    color: var(--on-cool);
  }

  .ghost {
    border: 1px solid var(--surface-3);
    background: var(--surface);
    color: var(--ink);
  }

  .small {
    min-height: 34px;
    padding: 0 12px;
    font-size: 13px;
  }

  .all {
    justify-self: start;
  }

  .danger {
    color: var(--alert);
  }

  button:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .warn {
    margin: 0;
    font-weight: 600;
  }

  .error {
    color: var(--alert);
    font-size: 14px;
    font-weight: 600;
  }

  .good {
    color: var(--good);
    font-weight: 650;
  }
</style>
