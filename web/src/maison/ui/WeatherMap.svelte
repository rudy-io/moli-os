<script module>
  // The land, decoded once for every map on the page.
  const lands = new Map();
</script>

<script>
  // The weather map around the house (lib/windmap.js) in a box of any
  // size: the house at (tx, ty) of the box, the hour shown (0 = now).
  // quiet: behind words (a lighter veil of clouds).
  import { onMount } from 'svelte';
  import { mdiAirplane } from '@mdi/js';
  import { WindMap, viewAround, loadLand } from '../lib/windmap.js';

  // `planes`: the planes to show over the map (their place on it, 0..1);
  // with `onpick` each one is a button, `picked` the id of the chosen one.
  let { map, hour = 0, tx = 0.5, ty = 0.5, house = true, quiet = false, planes = [], picked = null, onpick = null } = $props();

  let W = $state(0);
  let H = $state(0);
  let land;
  let air;
  let wm = $state(null);
  let lastMap;
  const view = $derived(W && H && map ? viewAround(map, W, H, tx, ty) : null);
  // The planes inside the window shown, in box pixels (the icon's nose
  // points north-east: turned by its heading less 45°).
  const flying = $derived(
    view
      ? planes
          .map((p) => ({ ...p, px: ((p.x - view.x0) / (view.x1 - view.x0)) * W, py: ((p.y - view.y0) / (view.y1 - view.y0)) * H }))
          .filter((p) => p.px > 0 && p.py > 0 && p.px < W && p.py < H)
      : [],
  );
  const pin = $derived(view && map ? [((map.house[0] - view.x0) / (view.x1 - view.x0)) * W, ((map.house[1] - view.y0) / (view.y1 - view.y0)) * H] : null);

  onMount(() => {
    const still = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    // A plain copy: the drawing reads it thousands of times a frame.
    lastMap = map;
    wm = new WindMap(land, air, map ? $state.snapshot(map) : null, { still, quiet });
    wm.start();
    const visibility = () => (document.hidden ? wm.stop() : wm.start());
    document.addEventListener('visibilitychange', visibility);
    return () => {
      wm.stop();
      document.removeEventListener('visibilitychange', visibility);
    };
  });

  $effect(() => {
    if (wm && map && map !== lastMap) {
      lastMap = map;
      wm.setData($state.snapshot(map));
    }
  });
  $effect(() => {
    if (wm && view) wm.resize(W, H, view);
  });
  $effect(() => {
    const land = map?.land;
    if (!wm || !land) return;
    const key = `${land.z}/${land.x0}/${land.y0}/${land.x1}/${land.y1}`;
    if (!lands.has(key)) lands.set(key, loadLand($state.snapshot(land)));
    lands
      .get(key)
      .then((decoded) => wm.setLand(decoded))
      .catch(() => lands.delete(key));
  });
  $effect(() => {
    if (wm) wm.setHour(hour);
  });
</script>

<div class="map" bind:clientWidth={W} bind:clientHeight={H}>
  <canvas bind:this={land}></canvas>
  <canvas bind:this={air}></canvas>
  {#each flying as p (p.id)}
    {#if onpick}
      <button class="plane" class:picked={p.id === picked} style="left:{p.px}px; top:{p.py}px" onclick={() => onpick(p)} aria-label={p.call ?? p.reg ?? p.id}>
        <svg viewBox="0 0 24 24" style="transform: rotate({(p.track ?? 0) - 45}deg)" aria-hidden="true"><path d={mdiAirplane} /></svg>
      </button>
    {:else}
      <span class="plane" style="left:{p.px}px; top:{p.py}px" aria-hidden="true">
        <svg viewBox="0 0 24 24" style="transform: rotate({(p.track ?? 0) - 45}deg)"><path d={mdiAirplane} /></svg>
      </span>
    {/if}
  {/each}
  {#if house && pin}
    <span class="dot" style="left:{pin[0]}px; top:{pin[1]}px" aria-hidden="true"></span>
  {/if}
</div>

<style>
  .map {
    position: absolute;
    inset: 0;
    overflow: hidden;
    background: #0d1b2c;
  }

  canvas {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
  }

  /* A plane glides from one position to the next (ten seconds apart). */
  .plane {
    position: absolute;
    width: 30px;
    height: 30px;
    margin: -15px 0 0 -15px;
    display: grid;
    place-items: center;
    border: 0;
    padding: 0;
    border-radius: 50%;
    background: none;
    color: #fff;
    transition:
      left 10s linear,
      top 10s linear;
  }

  span.plane {
    width: 18px;
    height: 18px;
    margin: -9px 0 0 -9px;
  }

  button.plane {
    cursor: pointer;
  }

  .plane svg {
    width: 18px;
    height: 18px;
    fill: currentColor;
    filter: drop-shadow(0 1px 2px rgb(0 0 0 / 70%));
  }

  span.plane svg {
    width: 13px;
    height: 13px;
  }

  .plane.picked {
    color: var(--warm);
    background: rgb(0 0 0 / 35%);
    box-shadow: 0 0 0 2px var(--warm);
  }

  @media (prefers-reduced-motion: reduce) {
    .plane {
      transition: none;
    }
  }

  .dot {
    position: absolute;
    width: 10px;
    height: 10px;
    margin: -5px 0 0 -5px;
    border-radius: 50%;
    background: var(--warm);
    box-shadow:
      0 0 0 2px rgb(255 255 255 / 90%),
      0 0 14px 3px color-mix(in srgb, var(--warm) 55%, transparent);
  }

  .dot::after {
    content: '';
    position: absolute;
    inset: -2px;
    border-radius: 50%;
    border: 2px solid var(--warm);
    animation: ping 3s cubic-bezier(0.22, 1, 0.36, 1) infinite;
  }

  @keyframes ping {
    from {
      transform: scale(1);
      opacity: 0.8;
    }
    to {
      transform: scale(3);
      opacity: 0;
    }
  }
</style>
