<script>
  import { hub, home, roomOf, hidden } from '../lib/home.svelte.js';
  import { firstStepsShown } from '../lib/first-steps.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';

  // A house just installed: no device in a room yet, no home page chosen.
  // Three ways in, gone with the first device that finds its room or the
  // first favorite (lib/first-steps.js).
  const empty = $derived(
    firstStepsShown({ connected: hub.connected, devices: Object.values(hub.devices), hidden, roomOf, config: home.config }),
  );
  const DOCS = 'https://github.com/rudy-io/moli-os/blob/main/docs/components/pilotes.md';
</script>

{#if empty}
  <section class="card first" aria-labelledby="first-title">
    <h2 id="first-title">{t('maison.premiers_pas.titre')}</h2>
    <p class="muted">{t('maison.premiers_pas.aide')}</p>
    <ol>
      <li>
        <a href="#/ajouter"><Icon name="plus" size={20} /><span><b>{t('maison.premiers_pas.ajouter')}</b><small>{t('maison.premiers_pas.ajouter_aide')}</small></span></a>
      </li>
      <li>
        <a href={DOCS} target="_blank" rel="noopener"><Icon name="branch" size={20} /><span><b>{t('maison.premiers_pas.brancher')}</b><small>{t('maison.premiers_pas.brancher_aide')}</small></span></a>
      </li>
      <li>
        <a href="#/systeme"><Icon name="tune" size={20} /><span><b>{t('maison.premiers_pas.briques')}</b><small>{t('maison.premiers_pas.briques_aide')}</small></span></a>
      </li>
    </ol>
  </section>
{/if}

<style>
  .first {
    display: grid;
    gap: 6px;
  }

  h2 {
    margin: 0;
    font-size: 19px;
  }

  p {
    margin: 0 0 6px;
  }

  ol {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 10px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  a {
    display: flex;
    align-items: flex-start;
    gap: 12px;
    height: 100%;
    padding: 14px;
    border-radius: var(--r-md, 14px);
    background: var(--surface-2);
    color: inherit;
    text-decoration: none;
    transition: background 0.2s var(--ease);
  }

  a:hover {
    background: var(--surface-3);
  }

  a > :global(svg) {
    flex: none;
    color: var(--warm);
  }

  span {
    display: grid;
    gap: 2px;
  }

  small {
    color: var(--ink-3);
    font-size: 13px;
    line-height: 1.35;
  }
</style>
