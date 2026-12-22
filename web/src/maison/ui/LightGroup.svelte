<script>
  import { device, shownOn, pending, reachable, unpowered, value, act, setLook, switchAll } from '../lib/home.svelte.js';
  import { t } from '../../lib/i18n.svelte.js';
  import { COLORS, WHITES, kelvinOf, levelFor, percentOf } from '../lib/lamp-looks.js';
  import Icon from './Icon.svelte';
  import Slider from './Slider.svelte';

  /** A room's lamps as one: on or off, how bright, and the whites first, in
   *  full words and always in sight. A look reaches every lamp of the room,
   *  lit or not: « White » after a green evening leaves no lamp green.
   *  `colors` off: the whites alone. */
  let { name, icon = 'light', lights, colors = true } = $props();

  const known = $derived(lights.filter((id) => device(id)));
  const there = $derived(known.filter((id) => reachable(id) && !unpowered(id)));
  const lit = $derived(there.filter((id) => shownOn(id)));
  const on = $derived(lit.length > 0);
  const busy = $derived(there.some((id) => pending(id)));
  const canDo = (key) => there.filter((id) => device(id).points.some((p) => p.key === key && p.access?.write));
  const dimmable = $derived(canDo('brightness'));
  const level = $derived.by(() => {
    const levels = lit.map((id) => percentOf(device(id), value(id, 'brightness'))).filter((n) => n != null);
    return levels.length ? Math.round(levels.reduce((a, b) => a + b, 0) / levels.length) : null;
  });

  // The bright white is an ambiance (every lamp at 4000 K, full on); the soft
  // one keeps the level the room is at.
  const SOFT = WHITES[0][1];
  const BRIGHT = WHITES[1][1];
  // Bulb by bulb: a fixture keeps the last white it was given, even in colour.
  const bulbs = $derived(
    lit.flatMap((id) => {
      const inside = (device(id).members ?? []).filter((m) => !device(m)?.members?.length && reachable(m) && device(m).points.some((p) => p.key === 'color_temp'));
      return inside.length ? inside : [id];
    }),
  );
  const gives = (kelvin) => on && bulbs.every((id) => Math.abs((kelvinOf(device(id)) ?? 0) - kelvin) < 400);
  // Six of them fit a phone's width as full buttons.
  const SHOWN = COLORS.filter(([key]) => !/jaune|cyan/.test(key));

  const state = $derived(!there.length ? t('maison.ecran.ne_repond_pas') : on ? (level == null ? t('maison.ecran.allume') : t('commun.pourcent', { n: level })) : t('maison.ecran.eteint'));

  function dim(percent) {
    for (const id of dimmable) if (shownOn(id)) act(`${id}/brightness`, levelFor(device(id), percent), name);
  }
</script>

<section class="card group" class:on class:busy>
  <button class="head" onclick={() => switchAll(there, !on, name)} disabled={!there.length} aria-pressed={on} aria-label={t('commun.action', { label: name, action: state })}>
    <span class="bulb"><Icon name={icon} size={28} /></span>
    <span class="text"><b>{name}</b><small>{state}</small></span>
    <span class="switch" aria-hidden="true"><i></i></span>
  </button>

  {#if on && dimmable.length}
    <Slider min={1} max={100} value={level ?? 100} label={t('commun.lampe.luminosite', { label: name })} oncommit={dim} />
  {/if}

  {#if canDo('color_temp').length}
    <div class="whites">
      <button class:now={gives(BRIGHT)} aria-pressed={gives(BRIGHT)} onclick={() => setLook(there, { ambiance: 'lecture' }, name)}>
        <i style:background={WHITES[1][2]}></i>{t('maison.ecran.blanc')}
      </button>
      <button class:now={gives(SOFT)} aria-pressed={gives(SOFT)} onclick={() => setLook(there, { white: SOFT }, name)}>
        <i style:background={WHITES[0][2]}></i>{t('maison.ecran.blanc_doux')}
      </button>
    </div>
  {/if}
  {#if colors && canDo('color').length}
    <div class="colors" role="group" aria-label={t('commun.lampe.couleurs', { label: name })}>
      {#each SHOWN as [key, c] (c)}
        <button style:--c={c} onclick={() => setLook(there, { color: c }, name)} title={t(key)} aria-label={t(key)}></button>
      {/each}
    </div>
  {/if}
</section>

<style>
  .group {
    display: grid;
    gap: 14px;
    padding: 16px;
  }

  .head {
    display: grid;
    grid-template-columns: auto 1fr auto;
    align-items: center;
    gap: 14px;
    padding: 0;
    border: 0;
    background: none;
    text-align: left;
    touch-action: manipulation;
  }

  .bulb {
    display: grid;
    place-items: center;
    width: 56px;
    height: 56px;
    border-radius: 50%;
    background: var(--surface-3);
    color: var(--ink-3);
    transition: background 0.25s var(--ease), color 0.25s var(--ease);
  }

  .on .bulb {
    background: var(--warm);
    color: var(--warm-deep);
    box-shadow: 0 6px 22px -4px var(--warm-glow);
  }

  .text {
    display: grid;
  }

  .text b {
    font-size: 20px;
    font-weight: 700;
    letter-spacing: -0.01em;
  }

  .text small {
    font-size: 15px;
    color: var(--ink-3);
  }

  .switch {
    width: 56px;
    height: 32px;
    padding: 3px;
    border-radius: 999px;
    background: var(--surface-3);
    transition: background 0.25s var(--ease);
  }

  .switch i {
    display: block;
    width: 26px;
    height: 26px;
    border-radius: 50%;
    background: #fff;
    box-shadow: 0 1px 4px rgb(0 0 0 / 25%);
    transition: transform 0.25s var(--ease);
  }

  .on .switch {
    background: var(--warm);
  }

  .on .switch i {
    transform: translateX(24px);
  }

  .busy .bulb {
    transition: opacity 0.2s 1.2s;
    opacity: 0.6;
  }

  .head:disabled {
    opacity: 0.5;
  }

  .whites {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 10px;
  }

  .whites button {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 10px;
    min-height: 56px;
    padding: 0 12px;
    border: 2px solid transparent;
    border-radius: var(--r-sm);
    background: var(--surface-2);
    font-size: 17px;
    font-weight: 650;
    touch-action: manipulation;
  }

  .whites button.now {
    border-color: var(--warm);
    background: var(--warm-soft);
    color: var(--warm-ink);
  }

  .whites i {
    flex: none;
    width: 24px;
    height: 24px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1px rgb(0 0 0 / 14%);
  }

  .colors {
    display: grid;
    grid-template-columns: repeat(6, 1fr);
    gap: 8px;
  }

  .colors button {
    height: 44px;
    border: 0;
    border-radius: var(--r-sm);
    background: var(--c);
    touch-action: manipulation;
  }

  .whites button:active,
  .colors button:active {
    transform: scale(0.96);
  }
</style>
