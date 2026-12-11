<script>
  import { onMount } from 'svelte';
  import { home, hub, value, isOn } from '../lib/home.svelte.js';
  import { energy, useEnergy, euros, kwh, power, watts, liveLook } from '../lib/energy-live.svelte.js';
  import { todayByHour } from '../lib/energy-advice.js';
  import { weatherOf } from '../lib/icons.js';
  import { SKINS } from '../plan/skins.js';
  import House3D from '../plan/House3D.svelte';
  import Icon from '../ui/Icon.svelte';
  import { t, locale } from '../../lib/i18n.svelte.js';

  // The house at a glance, for a screen nobody touches much (the wall, the
  // TV): the floors in 3D with their lights, the time and the weather, what
  // the house draws now and today, the temperatures, Moli's last word.

  let plan = $state(null);
  let series = $state(null);
  let clock = $state(new Date());

  onMount(() => {
    const stop = useEnergy();
    fetch('/api/plan')
      .then((r) => (r.ok ? r.json() : null))
      .then((p) => (plan = p))
      .catch(() => (plan = { floors: [] }));
    const hours = () =>
      fetch('/api/energy/series?step=hour&count=24')
        .then((r) => (r.ok ? r.json() : null))
        .then((s) => (series = s))
        .catch(() => {});
    hours();
    const slow = setInterval(hours, 5 * 60_000);
    const tick = setInterval(() => (clock = new Date()), 1000);
    return () => {
      stop();
      clearInterval(slow);
      clearInterval(tick);
    };
  });

  // Each lived-in floor on its own (no roof, no trees: the TV's choice), at most two.
  const floors = $derived(
    (plan?.floors ?? [])
      .filter((f) => f.size && !f.roof)
      .sort((a, b) => (a.elevation ?? 0) - (b.elevation ?? 0))
      .slice(0, 2)
      .map((f) => ({
        id: f.id,
        name: f.name,
        plan: { ...plan, floors: [{ ...f, elevation: 0, offset: [0, 0], items: (f.items ?? []).filter((i) => i.kind !== 'tree') }] },
      })),
  );
  const skin = $derived.by(() => {
    let mine = null;
    try {
      mine = localStorage.getItem('plan-skin');
    } catch {
      /* private mode */
    }
    return SKINS[mine] ?? SKINS[plan?.skin] ?? SKINS.plan;
  });

  const cfg = $derived(home.config ?? {});
  const point = (p) => {
    const i = String(p ?? '').indexOf('/');
    return i > 0 ? value(p.slice(0, i), p.slice(i + 1)) : null;
  };
  const num = (v, digits = 1) =>
    typeof v === 'number' && Number.isFinite(v) ? v.toLocaleString(locale(), { minimumFractionDigits: digits, maximumFractionDigits: digits }) : '—';

  // Outside: the weather device; inside: the first climate favourite with a sensor.
  const w = $derived(cfg.outdoor?.weather);
  const sky = $derived(weatherOf(value(w, 'weather_code'), value(w, 'daylight') !== false));
  const outside = $derived(value(w, 'temperature'));
  const room = $derived((cfg.favorites?.climate ?? []).find((c) => c.sensor));
  const inside = $derived(point(room?.sensor));
  const target = $derived(point(room?.setpoint));

  // What the house draws now, today and yesterday.
  const s = $derived(energy.summary);
  const cur = $derived(s?.currency ?? '€');
  const live = $derived(s?.live ? (point(s.live.point) ?? s.live.value) : null);
  const look = $derived(liveLook(live, s?.live?.warn));
  const ratio = $derived(s?.live?.max && typeof live === 'number' ? Math.min(1, Math.max(0, live / s.live.max)) : 0);
  // Who draws now: the measured circuits and appliances, the four biggest.
  const draws = $derived(
    (s?.meters ?? [])
      .filter((m) => (m.role === 'circuit' || m.role === 'appliance') && !m.estimated && m.power)
      .map((m) => {
        const v = point(m.power);
        return { id: m.id, name: m.name, w: typeof v === 'number' ? v : (m.power_w ?? 0) };
      })
      .filter((m) => m.w > 1)
      .sort((a, b) => b.w - a.w)
      .slice(0, 4),
  );
  const byHour = $derived(todayByHour(series, clock.getTime()) ?? []);
  const top = $derived(Math.max(0.1, ...byHour.filter((v) => v != null)));

  const lights = $derived(cfg.favorites?.lights ?? []);
  const lit = $derived(lights.filter((l) => [l.id, ...(l.also ?? [])].some((i) => isOn(i))).length);

  // Moli's last word to the whole house (not to one person), ten minutes long.
  let said = $state(null);
  $effect(() => {
    const n = hub.notices.find((x) => x.to == null && typeof x.message === 'string');
    if (n && n.ts !== said?.ts) said = n;
  });
  const fresh = $derived(said && clock.getTime() - said.ts < 10 * 60_000 ? said : null);

  const time = $derived(clock.toLocaleTimeString(locale(), { hour: '2-digit', minute: '2-digit' }));
  const date = $derived(clock.toLocaleDateString(locale(), { weekday: 'long', day: 'numeric', month: 'long' }));
</script>

<div class="tableau">
  <header>
    <div class="when">
      <strong class="num">{time}</strong>
      <span>{date}</span>
    </div>
    {#if w}
      <div class="sky">
        <Icon path={sky.icon} size={44} />
        <div>
          <strong class="num">{num(outside, 0)}°</strong>
          <span>{sky.label}</span>
        </div>
      </div>
    {/if}
    {#if room}
      <div class="inside">
        <span>{room.name}</span>
        <strong class="num">{num(inside)}°</strong>
        {#if typeof target === 'number'}<small>{t('maison.tableau.consigne', { value: num(target) })}</small>{/if}
      </div>
    {/if}
  </header>

  <section class="house" aria-label={t('maison.tableau.la_maison')}>
    {#each floors as f (f.id)}
      <div class="floor">
        <h2>{f.name}</h2>
        <House3D plan={f.plan} floorId={f.id} {skin} />
      </div>
    {:else}
      <p class="muted">{plan ? t('maison.tableau.pas_de_plan') : t('maison.plan3d.construction')}</p>
    {/each}
  </section>

  <aside class="power">
    <h2><Icon name="bolt" size={20} />{t('maison.tableau.electricite')}</h2>
    {#if s?.live}
      <strong class="big num" style:color={look.hue != null ? `hsl(${look.hue} 70% 45%)` : null}>{power(live, s.live.unit)}</strong>
      <div class="meter"><i style:width="{ratio * 100}%" style:background={look.hue != null ? `hsl(${look.hue} 70% 50%)` : null}></i></div>
      <span class="muted">{look.word}</span>
    {:else}
      <strong class="big num">—</strong>
    {/if}
    {#if draws.length}
      <ul class="draws">
        {#each draws as d (d.id)}
          <li>
            <span>{d.name}</span>
            <b class="num">{watts(d.w)}</b>
            <i style:width="{Math.min(100, (d.w / Math.max(draws[0].w, 1)) * 100)}%"></i>
          </li>
        {/each}
      </ul>
    {/if}
    <div class="today">
      <div>
        <span class="muted">{t('maison.tableau.aujourdhui')}</span>
        <strong class="num">{euros(s?.today?.total?.cost, cur)}</strong>
        <small class="muted num">{kwh(s?.today?.total?.kwh)} kWh</small>
      </div>
      <div>
        <span class="muted">{t('maison.tableau.hier')}</span>
        <b class="num">{euros(s?.yesterday?.total?.cost, cur)}</b>
      </div>
    </div>
    <div class="hours" aria-label={t('maison.tableau.par_heure')}>
      {#each Array.from({ length: 24 }, (_, h) => h) as h (h)}
        <i class:now={h === clock.getHours()} style:height="{byHour[h] != null ? Math.max(3, (byHour[h] / top) * 100) : 0}%"></i>
      {/each}
    </div>
    <div class="ticks muted"><span>0 h</span><span>6 h</span><span>12 h</span><span>18 h</span><span>24 h</span></div>
  </aside>

  <footer>
    <div class="notice" aria-live="polite">
      {#if fresh}
        <span class="dot"></span>
        <div>
          <b>{fresh.title || t('maison.tableau.moli_dit')}</b>
          <p>{fresh.message}</p>
        </div>
      {:else}
        <p class="muted">{t('maison.tableau.calme')}</p>
      {/if}
    </div>
    {#if lights.length}
      <div class="lit"><Icon name="light" size={22} />{lit ? t('maison.accueil.allumees', { count: lit }) : t('maison.accueil.tout_eteint')}</div>
    {/if}
  </footer>
</div>

<style>
  .tableau {
    display: grid;
    grid-template-columns: minmax(0, 1fr) clamp(260px, 24vw, 400px);
    grid-template-rows: auto minmax(0, 1fr) auto;
    gap: 16px 20px;
    height: calc(100dvh - 48px);
    min-height: 520px;
  }

  header {
    grid-column: 1 / -1;
    display: flex;
    align-items: center;
    gap: 40px;
  }
  .when {
    display: flex;
    align-items: baseline;
    gap: 18px;
    margin-right: auto;
  }
  .when strong {
    font-size: clamp(48px, 6vw, 92px);
    font-weight: 700;
    letter-spacing: -0.03em;
    line-height: 1;
  }
  .when span {
    font-size: clamp(18px, 1.6vw, 26px);
    color: var(--ink-2);
  }
  .when span::first-letter {
    text-transform: uppercase;
  }
  .sky,
  .inside {
    display: flex;
    align-items: center;
    gap: 12px;
    color: var(--ink-2);
  }
  .sky div,
  .inside {
    flex-direction: column;
    align-items: flex-start;
    gap: 0;
  }
  .sky strong,
  .inside strong {
    font-size: clamp(26px, 2.4vw, 40px);
    color: var(--ink);
    line-height: 1.1;
  }
  .inside small {
    color: var(--ink-3);
  }

  .house {
    display: grid;
    grid-auto-flow: column;
    grid-auto-columns: minmax(0, 1fr);
    gap: 16px;
    min-height: 0;
  }
  .floor {
    display: flex;
    flex-direction: column;
    min-height: 0;
    gap: 8px;
  }
  .floor h2 {
    margin: 0;
    font-size: 17px;
    font-weight: 600;
    color: var(--ink-2);
  }
  /* The 3D view fills its floor's cell here, not the plan page's height. */
  .floor :global(.house3d) {
    flex: 1;
    height: auto;
    min-height: 0;
  }

  .power {
    grid-row: 2;
    grid-column: 2;
    display: flex;
    flex-direction: column;
    gap: 12px;
    padding: 22px;
    border-radius: var(--r-lg);
    background: var(--surface);
    box-shadow: var(--shadow);
    min-height: 0;
  }
  .power h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0;
    font-size: 18px;
  }
  .big {
    font-size: clamp(40px, 4vw, 64px);
    font-weight: 700;
    line-height: 1;
    letter-spacing: -0.02em;
  }
  .meter {
    height: 10px;
    border-radius: 99px;
    background: var(--surface-2);
    overflow: hidden;
  }
  .meter i {
    display: block;
    height: 100%;
    border-radius: inherit;
    background: var(--warm);
    transition: width 600ms var(--ease);
  }
  .draws {
    display: flex;
    flex-direction: column;
    gap: 10px;
    margin: 8px 0 0;
    padding: 0;
    list-style: none;
  }
  .draws li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    gap: 4px 10px;
    font-size: 16px;
  }
  .draws span {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--ink-2);
  }
  .draws i {
    grid-column: 1 / -1;
    height: 5px;
    border-radius: 99px;
    background: var(--warm-soft);
  }
  .today {
    display: flex;
    justify-content: space-between;
    align-items: flex-end;
    gap: 12px;
    margin-top: auto;
    padding-top: 14px;
    border-top: 1px solid var(--line);
  }
  .today div {
    display: flex;
    flex-direction: column;
  }
  .today strong {
    font-size: clamp(28px, 2.4vw, 40px);
  }
  .today div:last-child {
    align-items: flex-end;
  }
  .hours {
    display: flex;
    align-items: flex-end;
    gap: 3px;
    height: clamp(70px, 14vh, 150px);
  }
  .hours i {
    flex: 1;
    border-radius: 3px 3px 0 0;
    background: var(--cool);
    opacity: 0.55;
  }
  .hours i.now {
    background: var(--warm);
    opacity: 1;
  }
  .ticks {
    display: flex;
    justify-content: space-between;
    font-size: 12px;
  }

  /* Under both, room left on the right for the « Ask Moli » button. */
  footer {
    grid-column: 1 / -1;
    padding-right: 220px;
    display: flex;
    align-items: center;
    gap: 20px;
    min-height: 64px;
  }
  .notice {
    flex: 1;
    display: flex;
    align-items: flex-start;
    gap: 12px;
    min-width: 0;
  }
  .notice b {
    font-size: 18px;
  }
  .notice p {
    margin: 2px 0 0;
    font-size: 18px;
    line-height: 1.35;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }
  .dot {
    flex: none;
    width: 10px;
    height: 10px;
    margin-top: 7px;
    border-radius: 50%;
    background: var(--warm);
  }
  .lit {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--ink-2);
    font-size: 17px;
  }

  /* A phone: one column, the house a fixed height. */
  @media (max-width: 760px) {
    .tableau {
      grid-template-columns: 1fr;
      grid-template-rows: none;
      height: auto;
    }
    header {
      flex-wrap: wrap;
      gap: 16px 28px;
    }
    .house {
      grid-auto-flow: row;
    }
    .floor :global(.house3d) {
      height: 300px;
      flex: none;
    }
    .power {
      grid-row: auto;
      grid-column: auto;
    }
    footer {
      padding-right: 0;
    }
  }
</style>
