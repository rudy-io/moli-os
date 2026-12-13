<script>
  // « Warmer, cooler »: one shift over the whole house's heating, on top of
  // its schedule. Big buttons, no number to aim at: the house's own settings
  // (day, night, comfort…) stay as they are, each plus this shift.
  import { device, value, act } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';

  let { point } = $props();

  const at = $derived(point.split('/'));
  const spec = $derived(device(at[0])?.points.find((p) => p.key === at[1]));
  const MIN = $derived(typeof spec?.kind?.min === 'number' ? spec.kind.min : -2);
  const MAX = $derived(typeof spec?.kind?.max === 'number' ? spec.kind.max : 2);
  const STEP = $derived(typeof spec?.kind?.step === 'number' && spec.kind.step > 0 ? spec.kind.step : 0.5);
  const current = $derived(value(at[0], at[1]));
  const writable = $derived(!!spec?.access?.write);

  // Taps add up; one order leaves once the finger rests.
  let wanted = $state(null);
  let timer;
  const shown = $derived(wanted ?? (typeof current === 'number' ? current : 0));
  const clamp = (n) => Math.min(MAX, Math.max(MIN, Math.round(n / STEP) * STEP));

  function nudge(delta) {
    wanted = clamp(shown + delta);
    clearTimeout(timer);
    timer = setTimeout(flush, 700);
  }

  function reset() {
    wanted = 0;
    flush();
  }

  async function flush() {
    clearTimeout(timer);
    const v = wanted;
    if (v == null || v === current) {
      wanted = null;
      return;
    }
    const done = await act(point, v, t('maison.chaleur.titre'));
    if (done !== 'ok') wanted = null;
    else setTimeout(() => wanted === v && (wanted = null), 10_000);
  }

  $effect(() => {
    if (wanted != null && current === wanted) wanted = null;
  });

  const words = $derived.by(() => {
    if (Math.abs(shown) < 1e-9) return t('maison.chaleur.normal');
    const n = Math.abs(shown).toLocaleString(undefined, { maximumFractionDigits: 1 });
    return t(shown > 0 ? 'maison.chaleur.plus_n' : 'maison.chaleur.moins_n', { n });
  });
</script>

{#if spec}
  <div class="row" class:warm={shown > 0} class:cool={shown < 0}>
      <button class="big cool-btn" onclick={() => nudge(-STEP)} disabled={!writable || shown <= MIN}>
        <Icon name="snowflake" size={26} /><span>{t('maison.chaleur.moins')}</span>
      </button>
      <div class="state" aria-live="polite">
        <strong>{words}</strong>
        <small>{t('maison.chaleur.detail')}</small>
        {#if Math.abs(shown) > 1e-9}
          <button class="reset" onclick={reset} disabled={!writable}>{t('maison.chaleur.revenir')}</button>
        {/if}
      </div>
      <button class="big warm-btn" onclick={() => nudge(STEP)} disabled={!writable || shown >= MAX}>
        <Icon name="fire" size={26} /><span>{t('maison.chaleur.plus')}</span>
      </button>
  </div>
{/if}

<style>
  .row {
    display: grid;
    grid-template-columns: 1fr auto 1fr;
    align-items: center;
    gap: 12px;
  }
  .big {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 6px;
    min-height: 88px;
    padding: 12px 8px;
    border-radius: 16px;
    border: 1px solid var(--line, rgba(127, 127, 127, 0.25));
    background: var(--surface-2, rgba(127, 127, 127, 0.08));
    color: inherit;
    font: inherit;
    font-weight: 600;
    cursor: pointer;
    touch-action: manipulation;
  }
  .big:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .cool-btn :global(svg) {
    color: #4a90d9;
  }
  .warm-btn :global(svg) {
    color: #e0703a;
  }
  .state {
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 4px;
    min-width: 8.5em;
  }
  .state strong {
    font-size: 1.35rem;
  }
  .warm .state strong {
    color: #e0703a;
  }
  .cool .state strong {
    color: #4a90d9;
  }
  .state small {
    opacity: 0.7;
    font-size: 0.8rem;
  }
  .reset {
    margin-top: 4px;
    border: none;
    background: none;
    color: inherit;
    text-decoration: underline;
    font: inherit;
    font-size: 0.85rem;
    cursor: pointer;
    opacity: 0.85;
  }
</style>
