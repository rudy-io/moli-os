<script>
  import { onMount } from 'svelte';
  import { appInfo, updateApp, EVENT } from '../lib/native-app.js';
  import { t } from '../../lib/i18n.svelte.js';

  /** At the bottom of the home page, in the Moli app: its version, and
   *  « Mettre à jour » when Google Play holds a newer one. In a browser: nothing. */
  let info = $state(appInfo());

  onMount(() => {
    const changed = () => (info = appInfo());
    window.addEventListener(EVENT, changed);
    return () => window.removeEventListener(EVENT, changed);
  });
</script>

{#if info}
  <p class="app-version">
    <span class="num">{t('maison.accueil.version_appli', { version: info.version })}</span>
    {#if info.canUpdate}
      <button type="button" onclick={() => updateApp()}>{t('maison.accueil.mettre_a_jour')}</button>
    {/if}
  </p>
{/if}

<style>
  .app-version {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: 10px;
    margin: 8px 0 0;
    font-size: 12.5px;
    color: var(--ink-3);
  }

  button {
    border: 0;
    border-radius: 999px;
    padding: 6px 14px;
    background: var(--warm);
    color: #1d1a15;
    font: inherit;
    font-weight: 650;
    cursor: pointer;
  }
</style>
