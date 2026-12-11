<script>
  // The weather block of the home page: the land around the house, wide
  // enough to see what is coming (the clouds as a light veil, the rain in
  // colours, the wind only when there is some), with the words in a corner.
  // A tap opens the detail:
  // the next day on the map, the hours and the days to come.
  import { onMount } from 'svelte';
  import { home, value, num } from '../lib/home.svelte.js';
  import { sky, watchSky, hours, outlook, localTs } from '../lib/sky.svelte.js';
  import { planes, watchPlanes } from '../lib/planes.svelte.js';
  import { weatherOf } from '../lib/icons.js';
  import { t } from '../../lib/i18n.svelte.js';
  import Icon from './Icon.svelte';
  import WeatherMap from './WeatherMap.svelte';
  import SkyDetail from './SkyDetail.svelte';
  import { readOutside } from '../lib/outside.js';

  const out = $derived(home.config?.outdoor ?? {});
  const w = $derived(out.weather);
  // Measured when a station speaks (#246); the sky, the day's max/min and
  // the sun stay the forecast's.
  const temperature = $derived(readOutside(value, 'temperature', w));
  const day = $derived(value(w, 'daylight') !== false);
  const now = $derived(weatherOf(value(w, 'weather_code'), day));
  const hhmm = (iso) => (iso ? String(iso).slice(11, 16) : '—');
  const line = $derived(outlook(hours(sky.forecast)));
  let open = $state(false);
  let narrow = $state(false);

  // The map's « now »: hours since its first one.
  const hour = $derived.by(() => {
    const first = sky.map?.weather?.hours?.[0];
    if (!first) return 0;
    const t0 = localTs(first, Number(sky.map.weather.utc_offset_seconds ?? 0));
    return Math.max(0, (home.now - t0) / 3_600_000);
  });

  onMount(() => {
    const phone = window.matchMedia('(max-width: 760px)');
    narrow = phone.matches;
    const change = () => (narrow = phone.matches);
    phone.addEventListener('change', change);
    const stop = watchSky();
    const stopPlanes = watchPlanes();
    return () => {
      phone.removeEventListener('change', change);
      stop();
      stopPlanes();
    };
  });
</script>

{#if w}
  <button class="sky" class:live={sky.map} onclick={() => (open = true)} aria-label={t('maison.meteo.ouvrir', { label: now.label })}>
    {#if sky.map}
      <span class="space" aria-hidden="true">
        <WeatherMap map={sky.map} {hour} tx={0.5} ty={narrow ? 0.5 : 0.56} quiet planes={planes.on ? planes.list : []} />
      </span>
    {/if}
    <span class="now">
      <Icon path={now.icon} size={30} />
      <strong class="num">{num(temperature, 0)}°</strong>
      <span class="words">
        <span class="label">{now.label}</span>
        <span class="small num"
          >↑ {num(value(w, 'today_max'), 0)}° ↓ {num(value(w, 'today_min'), 0)}° ·
          <Icon name={day ? 'sunset' : 'sunrise'} size={13} />
          {day ? hhmm(value(w, 'sunset')) : hhmm(value(w, 'sunrise'))}</span
        >
      </span>
    </span>
    {#if line}<span class="outlook">{line}</span>{/if}
  </button>
{/if}

{#if open}
  <SkyDetail onclose={() => (open = false)} />
{/if}

<style>
  .sky {
    position: relative;
    isolation: isolate;
    display: grid;
    align-content: space-between;
    justify-items: start;
    gap: 12px;
    width: 100%;
    min-height: 230px;
    border: 0;
    padding: 14px 16px;
    background: var(--surface);
    color: inherit;
    font: inherit;
    text-align: left;
    border-radius: var(--r-lg);
    overflow: hidden;
    cursor: pointer;
  }

  /* The map fills the block; a shade in the corners keeps the words readable. */
  .space {
    position: absolute;
    inset: 0;
    z-index: -1;
    animation: appear 1.2s var(--ease) both;
  }

  .space::after {
    content: '';
    position: absolute;
    inset: 0;
    background:
      radial-gradient(120% 90% at 0% 0%, rgb(8 16 28 / 70%) 0%, transparent 55%),
      linear-gradient(0deg, rgb(8 16 28 / 62%) 0%, transparent 34%);
  }
  @keyframes appear {
    from {
      opacity: 0;
    }
  }

  .now {
    display: flex;
    align-items: center;
    gap: 10px;
    color: var(--sun);
    min-width: 0;
  }

  .now strong {
    font-size: 34px;
    font-weight: 300;
    letter-spacing: -0.03em;
    line-height: 1;
    color: var(--ink);
  }

  .words {
    display: grid;
    color: var(--ink);
    min-width: 0;
  }

  /* Over the map: white words. */
  .live .now {
    color: #ffd75e;
  }

  .live .now strong,
  .live .words,
  .live .outlook {
    color: #fff;
    text-shadow: 0 1px 6px rgb(0 0 0 / 55%);
  }

  .label {
    font-weight: 650;
    line-height: 1.2;
  }

  .small {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    font-size: 13px;
    font-weight: 550;
    opacity: 0.92;
    white-space: nowrap;
  }

  .outlook {
    font-size: 13px;
    font-weight: 550;
    opacity: 0.92;
  }

  @media (max-width: 760px) {
    .sky {
      min-height: 168px;
    }
  }
</style>
