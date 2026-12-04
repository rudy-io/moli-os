<script>
  import { home, reloadLayout } from '../lib/home.svelte.js';
  import { bricksState } from '../lib/bricks.js';
  import { setBrick } from '../lib/device-management.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';

  // The bricks of the house, switched on or off for every screen. A brick
  // switched off leaves the menu; its devices keep working and Moli still
  // knows them. An « on » brick with nothing to show says it waits for a device.
  const list = $derived(bricksState(home.config, (home.present ?? []).map((path) => ({ path }))));
  let busy = $state('');
  let error = $state('');

  async function flip(brick, on, authenticated = false) {
    busy = brick.id;
    error = '';
    const result = await setBrick(brick.id, on);
    busy = '';
    if (result.ok) {
      await reloadLayout();
      return;
    }
    if (result.error === 'auth' && !authenticated && !home.held) {
      home.held = {
        label: t(`briques.${brick.id}.nom`),
        reason: 'configuration',
        custom: () => flip(brick, on, true),
        onCancel: () => {},
      };
      return;
    }
    error = result.message || t('briques.erreur');
  }
</script>

<section class="card bricks" aria-labelledby="bricks-title">
  <header>
    <h2 id="bricks-title">{t('briques.titre')}</h2>
    <p class="muted">{t('briques.aide')}</p>
  </header>
  <ul>
    {#each list as b (b.id)}
      <li class:off={!b.on}>
        <span class="icon"><Icon name={b.icon} size={20} /></span>
        <span class="what">
          <b>{t(`briques.${b.id}.nom`)}</b>
          <small class="muted">{t(`briques.${b.id}.aide`)}</small>
          {#if b.on && !b.present}<small class="wait">{t('briques.en_attente')}</small>{/if}
        </span>
        <button
          class="switch"
          role="switch"
          aria-checked={b.on}
          aria-label={t(`briques.${b.id}.nom`)}
          disabled={busy === b.id}
          onclick={() => flip(b, !b.on)}
        ><span class="knob"></span></button>
      </li>
    {/each}
  </ul>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
</section>

<style>
  header {
    display: grid;
    gap: 4px;
    margin-bottom: 12px;
  }

  h2 {
    margin: 0;
    font-size: 17px;
  }

  header p {
    margin: 0;
    font-size: 14px;
  }

  ul {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(260px, 1fr));
    gap: 8px 20px;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: 12px;
    padding: 8px 0;
  }

  li.off .icon,
  li.off .what b {
    opacity: 0.55;
  }

  .icon {
    display: grid;
    flex: none;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    background: var(--warm-soft, var(--surface-2));
    color: var(--warm);
  }

  .what {
    display: grid;
    flex: 1;
    min-width: 0;
    gap: 1px;
    font-size: 14px;
  }

  .what small {
    font-size: 12.5px;
    line-height: 1.35;
  }

  .wait {
    color: var(--ink-3);
    font-style: italic;
  }

  .switch {
    width: 52px;
    height: 32px;
    flex: none;
    border: 0;
    border-radius: 999px;
    background: var(--surface-3);
    padding: 3px;
    display: flex;
    cursor: pointer;
    transition: background 0.25s var(--ease);
  }

  .switch:disabled {
    cursor: progress;
    opacity: 0.7;
  }

  .switch .knob {
    width: 26px;
    height: 26px;
    border-radius: 50%;
    background: var(--surface);
    box-shadow: 0 1px 3px rgb(0 0 0 / 25%);
    transition: transform 0.3s var(--ease);
  }

  .switch[aria-checked='true'] {
    background: var(--warm);
  }

  .switch[aria-checked='true'] .knob {
    transform: translateX(20px);
  }

  .error {
    margin: 10px 0 0;
    color: var(--alert);
    font-size: 14px;
  }
</style>
