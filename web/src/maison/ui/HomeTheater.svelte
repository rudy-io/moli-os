<script>
  import { hub, value, reachable, act } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';

  let { id } = $props();
  const points = $derived(hub.devices[id]?.points ?? []);
  const has = (key) => points.some((p) => p.key === key);
  let draft = $state({});
  let busy = $state({});
  const can = (key) => reachable(id) && points.some((p) => p.key === key && p.access?.write)
    && value(id, key) != null && !busy[key];
  const source = $derived(value(id, 'source'));
  const format = $derived(value(id, 'audio_format'));
  const formatLabel = $derived(!format || ['none', 'silent', 'unknown'].includes(format)
    ? t('salon.cinema.format_' + (format || 'unknown')) : format);
  const stereo = $derived(source === 'tv' && format?.endsWith('2.0'));
  const mode = $derived(value(id, 'surround_music_mode'));
  const label = (key) => t('salon.cinema.' + key);
  const level = (key) => draft[key] ?? value(id, key);
  const signed = (n) => n == null ? '—' : n > 0 ? '+' + n : String(n);
  const association = (key) => value(id, key) === true ? t('salon.cinema.bonded')
    : value(id, key) === false ? t('salon.cinema.missing') : t('salon.cinema.unknown');

  async function set(key, next) {
    if (!can(key)) return;
    busy[key] = true;
    await act(id + '/' + key, next, label(key));
    delete busy[key];
    delete draft[key];
  }
</script>

{#snippet toggle(key)}
  {#if has(key)}
    <button type="button" class="setting-toggle" class:on={value(id, key) === true}
      aria-pressed={value(id, key) == null ? undefined : value(id, key) === true} disabled={!can(key)}
      onclick={() => set(key, value(id, key) !== true)}>
      <span>{label(key)}</span>
      {#if value(id, key) == null}
        <span class="unknown-state">{t('salon.cinema.unknown_state')}</span>
      {:else}
        <span class="switch" aria-hidden="true"><span></span></span>
      {/if}
    </button>
  {/if}
{/snippet}

{#snippet slider(key, limit)}
  {#if has(key)}
    <div class="tuning-level">
      <div class="level-label">
        <label for={'cinema-' + id + '-' + key}>{label(key)}</label>
        <output for={'cinema-' + id + '-' + key} class="num">{signed(level(key))}</output>
      </div>
      <input id={'cinema-' + id + '-' + key} type="range" min={-limit} max={limit} step="1"
        value={level(key) ?? 0} disabled={!can(key)}
        oninput={(e) => draft[key] = Number(e.currentTarget.value)}
        onchange={(e) => set(key, Number(e.currentTarget.value))} />
      <div class="scale" aria-hidden="true"><span>−{limit}</span><span>0</span><span>+{limit}</span></div>
    </div>
  {/if}
{/snippet}

<div class="home-theater">
  <div class="cinema-head">
    <h3>{t('salon.cinema.title')}</h3>
    {#if source === 'tv'}<span class="chip">{formatLabel}</span>{/if}
  </div>
  <div class="association" aria-label={t('salon.cinema.speakers')}>
    {#each ['surround_left', 'surround_right'] as key}
      <span><i class:bonded={value(id, key) === true}></i>{label(key)} · {association(key)}</span>
    {/each}
  </div>
  {#if stereo}<p class="format-note">{t('salon.cinema.stereo_note')}</p>{/if}

  {@render toggle('surround_enabled')}
  <div class="tuning-section">
    <h4>{t('salon.cinema.tv')}</h4>
    {@render slider('surround_tv', 15)}
    <div class="toggles">{@render toggle('speech_enhancement')}{@render toggle('night_mode')}</div>
    <p class="help">{t('salon.cinema.tv_help')}</p>
  </div>

  {#if has('surround_music_mode') || has('surround_music')}
    <div class="tuning-section">
      <h4>{t('salon.cinema.music')}</h4>
      {#if has('surround_music_mode')}
        <div class="music-mode" role="group" aria-label={label('surround_music_mode')}>
          {#each ['ambient', 'full'] as option}
            <button type="button" class:selected={mode === option} aria-pressed={mode === option}
              disabled={!can('surround_music_mode')} onclick={() => set('surround_music_mode', option)}>
              {t('salon.cinema.' + option)}
            </button>
          {/each}
        </div>
      {/if}
      {@render slider('surround_music', 15)}
      <p class="help">{t('salon.cinema.music_help')}</p>
    </div>
  {/if}

  {#if has('bass') || has('treble') || has('loudness')}
    <details class="equalizer">
      <summary>{t('salon.cinema.equalizer')}</summary>
      {@render slider('bass', 10)}
      {@render slider('treble', 10)}
      {@render toggle('loudness')}
    </details>
  {/if}
  <p class="help trueplay">
    {#if value(id, 'trueplay_available') === false}
      {t('salon.cinema.trueplay_setup')}
    {:else if value(id, 'trueplay_enabled') === true}
      {t('salon.cinema.trueplay_on')}
    {:else if value(id, 'trueplay_available') === true && value(id, 'trueplay_enabled') === false}
      {t('salon.cinema.trueplay_off')}
    {:else}
      {t('salon.cinema.trueplay_unknown')}
    {/if}
  </p>
</div>

<style>
  .home-theater { margin-top: 24px; padding-top: 22px; border-top: 1px solid var(--line); }
  .cinema-head { display: flex; align-items: center; justify-content: space-between; flex-wrap: wrap; gap: 10px; }
  h3 { font-size: 18px; margin: 0; }
  h4 { font-size: 13px; margin: 0 0 14px; color: var(--ink-3); font-weight: 650; }
  .association { display: flex; flex-wrap: wrap; gap: 8px 18px; font-size: 12px; color: var(--ink-3); margin: 12px 0 18px; }
  .association span { display: flex; gap: 6px; align-items: center; }
  .association i { width: 6px; height: 6px; background: var(--ink-3); opacity: .5; border-radius: 50%; }
  .association i.bonded { background: var(--ink); opacity: 1; }
  .tuning-section { margin-top: 22px; }
  .level-label { display: flex; align-items: center; justify-content: space-between; gap: 12px; font-size: 14px; }
  output { font-weight: 700; min-width: 30px; text-align: right; }
  .tuning-level { margin: 14px 0; }
  input[type="range"] { display: block; width: 100%; min-width: 0; height: 30px; accent-color: var(--ink); margin: 4px 0 0; }
  .scale { display: flex; justify-content: space-between; font-size: 10px; color: var(--ink-3); }
  .toggles { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 8px; }
  .setting-toggle { width: 100%; min-height: 46px; display: flex; justify-content: space-between; align-items: center; gap: 10px; padding: 10px 12px; border: 0; border-radius: 12px; background: var(--surface-2); color: var(--ink-2); font: inherit; font-size: 13px; text-align: left; }
  .setting-toggle.on { color: var(--ink); }
  .unknown-state { font-size: 11px; color: var(--ink-3); }
  .switch { width: 28px; height: 17px; border-radius: 14px; background: var(--ink-3); opacity: .55; padding: 3px; box-sizing: border-box; flex-shrink: 0; }
  .switch span { display: block; width: 11px; height: 11px; background: var(--surface); border-radius: 50%; }
  .on .switch { background: var(--ink); opacity: 1; }
  .on .switch span { margin-left: 11px; }
  .music-mode { display: flex; padding: 4px; gap: 4px; background: var(--surface-2); border-radius: 12px; }
  .music-mode button { flex: 1; min-height: 40px; border: 0; border-radius: 9px; background: transparent; color: var(--ink-2); font: inherit; font-size: 14px; }
  .music-mode button.selected { background: var(--ink); color: var(--bg); }
  button:disabled, input:disabled { opacity: .45; cursor: default; }
  .help { font-size: 12px; line-height: 1.6; color: var(--ink-3); margin: 10px 0 0; }
  .format-note { font-size: 12px; line-height: 1.6; color: var(--ink-2); background: var(--surface-2); padding: 10px 12px; border-radius: 10px; margin: 0 0 16px; }
  .equalizer { border-top: 1px solid var(--line); margin-top: 22px; padding-top: 14px; }
  summary { font-size: 14px; cursor: pointer; padding: 8px 0; }
  .trueplay { margin-top: 16px; }
  @media (max-width: 420px) { .toggles { grid-template-columns: 1fr; } }
</style>
