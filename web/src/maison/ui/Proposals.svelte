<script>
  import { untrack } from 'svelte';
  import { hub } from '../../lib/hub.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { dateOf } from '../lib/agenda.js';
  import { famille, loadFamille, addProposal, refuseProposal } from '../lib/famille.svelte.js';
  import Icon from './Icon.svelte';

  /** The events agents propose (`propose_calendar_event`), at the head of
   *  the calendar and family pages: a person adds or refuses each one. They
   *  are in no calendar until then. Nothing to decide: nothing shown. */
  const proposals = $derived(famille.book?.proposals ?? []);
  let busy = $state(false);
  let message = $state('');

  // Proposed or decided elsewhere: the server says that the layout changed.
  let seen = hub.layoutRevision;
  $effect(() => {
    const revision = hub.layoutRevision;
    if (revision === seen) return;
    seen = revision;
    untrack(loadFamille);
  });

  const fmt = (day, options) => dateOf(day).toLocaleDateString(locale(), options);
  function when(e) {
    if (e.last) return t('calendrier.du_au', { du: fmt(e.day, { day: 'numeric', month: 'long' }), au: fmt(e.last, { day: 'numeric', month: 'long', year: 'numeric' }) });
    const day = fmt(e.day, { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' });
    if (!e.start) return day;
    return `${day}, ${e.end ? t('calendrier.de_a', { de: e.start, a: e.end }) : e.start}`;
  }
  const details = (e) => [when(e), e.location, e.people?.join(', '), e.quiet ? t('famille.evenement.calme') : ''].filter(Boolean).join(' · ');

  async function decide(f, id) {
    busy = true;
    message = '';
    try {
      await f(id);
    } catch (e) {
      message = e.message;
    } finally {
      busy = false;
    }
  }
</script>

{#if proposals.length}
  <section class="proposals" aria-label={t('famille.proposition.titre')}>
    {#each proposals as p (p.event.id)}
      <div class="proposal">
        <Icon name="calendar" size={20} />
        <div class="text">
          <b>{p.event.name}</b>
          <span>{details(p.event)}</span>
          {#if p.event.note}<span>{p.event.note}</span>{/if}
          <small>{t('famille.proposition.par', { qui: p.by })}{#if p.reason}{' · '}{p.reason}{/if}</small>
        </div>
        {#if hub.session?.human}
          <button disabled={busy} onclick={() => decide(addProposal, p.event.id)} aria-label={t('famille.proposition.ajouter_nom', { nom: p.event.name })}>{t('famille.proposition.ajouter')}</button>
          <button disabled={busy} onclick={() => decide(refuseProposal, p.event.id)} aria-label={t('famille.proposition.refuser_nom', { nom: p.event.name })}>{t('famille.proposition.refuser')}</button>
        {/if}
      </div>
    {/each}
    {#if !hub.session?.human}<p>{t('famille.proposition.code')}</p>{/if}
    {#if message}<p role="alert">{message}</p>{/if}
  </section>
{/if}

<style>
  /* The calendar page fills the screen: many proposals scroll in here. */
  .proposals {
    flex: none;
    display: grid;
    gap: 8px;
    max-height: 32dvh;
    overflow-y: auto;
  }

  .proposal {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px 12px;
    padding: 10px 14px;
    border-radius: var(--r-md);
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .text {
    display: grid;
    flex: 1 1 200px;
    min-width: 0;
    line-height: 1.35;
    overflow-wrap: anywhere;
  }

  small {
    font-size: 13px;
  }

  p {
    margin: 0;
    font-size: 14px;
    color: var(--ink-2);
  }

  button {
    min-height: 44px;
    padding: 0 16px;
    border: 0;
    border-radius: var(--r-md);
    background: var(--surface);
    color: var(--ink);
    font: inherit;
    font-weight: 650;
    cursor: pointer;
  }

  button:disabled {
    color: var(--ink-3);
    cursor: default;
  }

  button:focus-visible {
    outline: 3px solid var(--cool);
    outline-offset: 3px;
  }
</style>
