<script>
  import { onMount } from 'svelte';
  import { t } from '../../lib/i18n.svelte.js';
  import { note } from '../lib/home.svelte.js';
  import { accents, mascot, outfits, receiveAppearance, saveAppearance } from '../lib/mascot/store.svelte.js';
  import { ACTION_MS } from '../lib/mascot/animation.js';
  import Mascot from '../moli/Mascot.svelte';

  let saving = $state(false);
  let acting = $state(false);

  onMount(async () => {
    if (mascot.loaded) return;
    try {
      const response = await fetch('/api/assistant/mascot');
      if (response.ok) {
        const data = await response.json();
        if (!mascot.loaded) receiveAppearance(data);
      }
    } catch { /* The live snapshot also supplies the appearance. */ }
  });

  function choose(event, key) {
    const value = event.currentTarget.value;
    event.currentTarget.value = mascot[key];
    update({ [key]: value });
  }

  async function update(change, action = false) {
    if (action) acting = true;
    else saving = true;
    try {
      const response = action ? await fetch('/api/assistant/mascot/action', {
        method: 'POST',
        headers: { 'content-type': 'application/json', 'x-moli-origin': 'ui' },
        body: JSON.stringify(change),
      }) : await saveAppearance(change);
      if (!response.ok) {
        note(t(response.status === 429 ? 'moli.mascotte.patience' : 'moli.mascotte.erreur'), 'error');
      }
    } catch {
      note(t('moli.mascotte.erreur'), 'error');
    } finally {
      if (action) acting = false;
      else saving = false;
    }
  }
</script>

<section aria-labelledby="mascot-title">
  <div class="preview"><Mascot size={92} animated /></div>
  <div class="choices">
    <h3 id="mascot-title">{t('moli.mascotte.titre')}</h3>
    <div class="appearance">
      <label>{t('moli.mascotte.tenue')}
        <select value={mascot.outfit} disabled={saving || !mascot.loaded} onchange={(e) => choose(e, 'outfit')}>
          {#each outfits as outfit}<option value={outfit}>{t('moli.mascotte.' + outfit)}</option>{/each}
        </select>
      </label>
      <label>{t('moli.mascotte.couleur')}
        <select value={mascot.accent} disabled={saving || !mascot.loaded} onchange={(e) => choose(e, 'accent')}>
          {#each accents as accent}<option value={accent}>{t('moli.mascotte.' + accent)}</option>{/each}
        </select>
      </label>
    </div>
    <div class="actions" role="group" aria-label={t('moli.mascotte.gestes')}>
      {#each Object.keys(ACTION_MS) as action}
        <button disabled={acting || !mascot.loaded} onclick={() => update({ action }, true)}>{t('moli.mascotte.' + action)}</button>
      {/each}
    </div>
  </div>
</section>

<style>
  section { display: flex; align-items: center; gap: 16px; border-top: 1px solid var(--line); padding-top: 18px; }
  .preview { align-self: center; }
  .choices { min-width: 0; flex: 1; display: grid; gap: 9px; }
  h3 { margin: 0; font-size: 15px; }
  .appearance, .actions { display: flex; flex-wrap: wrap; align-items: center; gap: 8px; }
  label { display: grid; gap: 3px; font-size: 12px; color: var(--ink-2); }
  select, button { font: inherit; color: var(--ink); background: var(--surface); border: 1px solid var(--line); border-radius: var(--r-sm); }
  select { padding: 6px; font-size: 14px; }
  button { padding: 6px 10px; font-size: 13px; font-weight: 650; cursor: pointer; }
  button:disabled, select:disabled { opacity: .6; }
  @media (max-width: 420px) {
    section { align-items: flex-start; gap: 8px; }
    .preview { align-self: flex-start; }
  }
</style>
