<script>
  import { onMount } from 'svelte';
  import { hub } from '../lib/home.svelte.js';
  import { energy, useEnergy, euros, kwh, watts, power, volts, liveLook, billOf } from '../lib/energy-live.svelte.js';
  import { t, locale } from '../../lib/i18n.svelte.js';
  import { lateHouse, lastDay, vsUsual, usualFrac } from '../lib/energy-late.js';
  import { voltagePoint } from '../lib/capabilities.js';
  import Icon from './Icon.svelte';

  onMount(useEnergy);

  const s = $derived(energy.summary);
  const current = (point, fallback) => {
    if (!point) return fallback ?? null;
    const i = point.indexOf('/');
    const v = hub.devices[point.slice(0, i)]?.state?.[point.slice(i + 1)]?.value;
    return typeof v === 'number' ? v : (fallback ?? null);
  };
  const total = $derived(s?.meters.find((m) => m.role === 'total' && m.power));
  const totalNow = $derived(total ? current(total.power, total.power_w) : null);

  // The phase-1 voltage of the live meter's device (semantic `voltage`:
  // Linky's `voltage_1`, a teleinfo profile's `tension`): reads under the live
  // figure, in place of the plan reference; the tooltip spells it out. A meter
  // without a voltage point shows nothing.
  const voltage = $derived.by(() => {
    const point = s?.live?.point;
    if (!point) return null;
    const i = point.indexOf('/');
    if (i < 0) return null;
    const device = hub.devices[point.slice(0, i)];
    const key = voltagePoint(device)?.key;
    const v = key != null ? device?.state?.[key]?.value : null;
    return typeof v === 'number' ? v : null;
  });

  // Today against a whole yesterday: the arc fills as the day goes.
  const today = $derived(s?.today.total.kwh ?? null);
  const yesterday = $derived(s?.yesterday.total.kwh ?? null);
  const frac = $derived(today != null && yesterday ? Math.min(1, today / yesterday) : 0);

  // The supplier's meter right now, against the contract.
  const live = $derived(s?.live ? current(s.live.point, s.live.value) : null);
  const liveFrac = $derived(live != null && s?.live ? Math.min(1, Math.max(0, live / s.live.max)) : 0);
  // The colour says how much, not how close to the contract.
  const look = $derived(liveLook(live, s?.live?.warn));
  const liveHue = $derived(look.hue);
  const liveWord = $derived(look.word);

  // Who draws the most right now (circuits and appliances measured), as a
  // legend under the figures, when the meters say it.
  const DOTS = ['var(--warm)', 'var(--cool)', '#9b7bf0'];
  const top = $derived(
    (s?.meters ?? [])
      .filter((m) => (m.role === 'circuit' || m.role === 'appliance') && m.power)
      .map((m) => ({ id: m.id, name: m.estimated ? `${m.name} ≈` : m.name, w: current(m.power, m.power_w) }))
      .filter((m) => m.w != null && m.w >= 30)
      .sort((a, b) => b.w - a.w)
      .slice(0, 3),
  );

  // Meters a day late and nothing live (Linky through Enedis, Gazpar through
  // GRDF): the last day known against its usual day, not a « today » at 0.
  const late = $derived(lateHouse(s));
  const days = $derived(late ? [lastDay(s, 'electricity'), lastDay(s, 'gas')].filter(Boolean) : []);
  const elecDay = $derived(days.find((d) => d.energy === 'electricity'));
  const hasGas = $derived(!!s?.month?.gas || (s?.meters ?? []).some((m) => m.role === 'gas'));
  const shortDay = (ms) => new Date(ms).toLocaleDateString(locale(), { day: 'numeric', month: 'short', timeZone: s?.timezone });
  const signed = (n) => `${n > 0 ? '+' : ''}${n} %`;

  const R = 70;
  const C = Math.PI * R;
  const isHc = $derived(/hc/i.test(s?.period ?? ''));
</script>

<a class="card energy" href="#/energie" aria-label={t('energie.carte.detail')}>
  <div class="card-head">
    <h2><Icon name="bolt" size={18} />{t(hasGas ? 'energie.carte.titre_energie' : 'energie.carte.titre')}</h2>
    <span class="more" aria-hidden="true"><Icon name="arrow-top-right" size={18} /></span>
  </div>
  {#if s && days.length}
    <div class="gauges" class:pair={days.length > 1}>
      {#each days as d (d.energy)}
        <div class="gauge">
          <svg viewBox="0 0 180 104" aria-hidden="true">
            <path class="track" d="M 20 92 A {R} {R} 0 0 1 160 92" />
            <path class="fill" class:gas={d.energy === 'gas'} d="M 20 92 A {R} {R} 0 0 1 160 92" stroke-dasharray="{C * usualFrac(d)} {C}" />
          </svg>
          <div class="value">
            <strong class="num">{kwh(d.amount.kwh)}</strong>
            <span>{t(d.energy === 'gas' ? 'energie.carte.kwh_gaz_le' : 'energie.carte.kwh_le', { day: shortDay(d.day) })}</span>
          </div>
        </div>
      {/each}
    </div>
    <div class="facts">
      <div title={billOf(s) != null ? t('energie.carte.facture', { bill: euros(billOf(s), s.currency) }) : null}>
        <small>{t('energie.carte.elec_mois')}</small><b class="num">{euros(s.month.total.cost, s.currency)}</b>
        {#if billOf(s) != null}<em class="num">→ ~{Math.round(billOf(s))} {s.currency}</em>{/if}
      </div>
      {#if s.month.gas}
        <div>
          <small>{t('energie.carte.gaz_mois')}</small>
          <b class="num">{s.month.gas.cost != null ? euros(s.month.gas.cost, s.currency) : `${kwh(s.month.gas.kwh)} kWh`}</b>
          {#if s.gas_projection?.cost != null}<em class="num">→ ~{Math.round(s.gas_projection.cost)} {s.currency}</em>{/if}
        </div>
      {/if}
      {#if elecDay && vsUsual(elecDay) != null}
        <div title={t('energie.dernier.habituel_aide', { n: elecDay.usual_days, kwh: kwh(elecDay.usual.kwh) })}>
          <small>{t('energie.carte.vs_habituel')}</small><b class="num">{signed(vsUsual(elecDay))}</b>
        </div>
      {:else if elecDay?.amount.cost != null}
        <div><small>{t('energie.carte.cout_le', { day: shortDay(elecDay.day) })}</small><b class="num">{euros(elecDay.amount.cost, s.currency)}</b></div>
      {/if}
    </div>
  {:else if s}
    <div class="gauges" class:pair={s.live}>
      <div class="gauge">
        <svg viewBox="0 0 180 104" aria-hidden="true">
          <path class="track" d="M 20 92 A {R} {R} 0 0 1 160 92" />
          <path class="fill" d="M 20 92 A {R} {R} 0 0 1 160 92" stroke-dasharray="{C * frac} {C}" />
        </svg>
        <div class="value">
          <strong class="num">{kwh(today)}</strong>
          <span>{t('energie.carte.kwh_aujourdhui')}</span>
        </div>
      </div>
      {#if s.live}
        <div class="gauge">
          <svg viewBox="0 0 180 104" aria-hidden="true">
            <path class="track" d="M 20 92 A {R} {R} 0 0 1 160 92" />
            <path class="fill" class:hued={liveHue != null} style:--h={liveHue} d="M 20 92 A {R} {R} 0 0 1 160 92" stroke-dasharray="{C * liveFrac} {C}" />
          </svg>
          <div class="value">
            <strong class="num" class:hued={liveHue != null} style:--h={liveHue}>{power(live, s.live.unit)}</strong>
            <span>{t('energie.carte.en_direct', { level: liveWord })}</span>
            {#if voltage != null}
              <span class="volts num" title={t('energie.tension_actuelle', { value: volts(voltage) })}>{volts(voltage)}</span>
            {/if}
          </div>
        </div>
      {/if}
    </div>
    <div class="facts">
      <div><small>{t('energie.carte.cout_jour')}</small><b class="num">{euros(s.today.total.cost, s.currency)}</b></div>
      {#if s.live}
        <div title={billOf(s) != null ? t('energie.carte.facture', { bill: euros(billOf(s), s.currency) }) : null}>
          <small>{t('energie.span.month')}</small><b class="num">{euros(s.month.total.cost, s.currency)}</b>
          {#if billOf(s) != null}<em class="num">→ ~{Math.round(billOf(s))} {s.currency}</em>{/if}
        </div>
      {:else}
        <div><small>{t('energie.now.titre')}</small><b class="num">{watts(totalNow)}</b></div>
      {/if}
      <div><small>{t('energie.span.yesterday')}</small><b class="num">{kwh(yesterday)} kWh</b></div>
    </div>
    {#if top.length}
      <p class="top" aria-label={t('energie.carte.plus_gros')}>
        <span class="muted">{t('energie.now.titre')}</span>
        {#each top as who, i (who.id)}
          <span class="who"><i style:background={DOTS[i]}></i>{who.name}<b class="num">{watts(who.w)}</b></span>
        {/each}
      </p>
    {/if}
    {#if s.period}
      <span class="chip {isHc ? 'cool' : 'warm'}">{isHc ? t('energie.hc') : t('energie.hp')}</span>
    {/if}
  {:else}
    <p class="muted">{energy.missing ? t('energie.aucun_compteur') : t('energie.chargement')}</p>
  {/if}
</a>

<style>
  .energy {
    display: block;
    color: inherit;
    text-decoration: none;
    transition: transform 0.2s var(--ease);
  }

  .energy:hover {
    transform: translateY(-2px);
  }

  .gauges {
    display: grid;
    gap: 12px;
  }

  .gauges.pair {
    grid-template-columns: 1fr 1fr;
  }

  .gauge {
    position: relative;
    max-width: 240px;
    width: 100%;
    margin: 0 auto;
  }

  svg {
    width: 100%;
    display: block;
  }

  .track,
  .fill {
    fill: none;
    stroke-width: 14;
    stroke-linecap: round;
  }

  .track {
    stroke: var(--surface-3);
  }

  .fill.gas {
    stroke: #e0705a;
  }

  .fill {
    stroke: var(--warm);
    transition: stroke-dasharray 0.8s var(--ease), stroke 0.4s var(--ease);
  }

  /* The live gauge's colour (hue from the script), lighter at night. */
  .fill.hued {
    stroke: hsl(var(--h) 72% 46%);
  }

  strong.hued {
    color: hsl(var(--h) 70% 38%);
  }

  :global(.maison[data-theme='night']) strong.hued {
    color: hsl(var(--h) 70% 62%);
  }

  .value {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    display: grid;
    justify-items: center;
    text-align: center;
  }

  .value strong {
    font-size: 40px;
    font-weight: 300;
    letter-spacing: -0.03em;
    line-height: 1;
  }

  .pair .value strong {
    font-size: 28px;
  }

  .value span {
    font-size: 12px;
    color: var(--ink-3);
    font-weight: 600;
  }

  .pair .value span {
    font-size: 11px;
    line-height: 1.25;
  }

  /* The meter's own reading of the mains, under the live figure: what the grid
     actually delivers while the house pulls. Spelled out in its tooltip. */
  .value span.volts,
  .pair .value span.volts {
    font-size: 10px;
    font-weight: 600;
    color: var(--ink-3);
    letter-spacing: 0.02em;
  }

  .facts {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 8px;
    margin: 18px 0 14px;
    text-align: center;
  }

  .facts small {
    display: block;
    font-size: 11px;
    color: var(--ink-3);
    font-weight: 600;
  }

  .facts b {
    font-size: 15px;
    font-weight: 650;
  }

  .facts em {
    display: block;
    font-style: normal;
    font-size: 11px;
    font-weight: 600;
    color: var(--ink-3);
  }

  .top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 14px;
    margin-top: 16px;
    padding-top: 12px;
    border-top: 1px solid var(--line, color-mix(in srgb, var(--ink) 10%, transparent));
    font-size: 12.5px;
  }

  .who {
    display: inline-flex;
    align-items: center;
    gap: 6px;
  }

  .who i {
    width: 8px;
    height: 8px;
    border-radius: 50%;
  }

  .who b {
    font-weight: 650;
  }

  .chip {
    position: absolute;
    top: 20px;
    right: 64px;
  }
</style>
